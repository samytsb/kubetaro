//! The port-forwards of one live host, on the engine thread. Private: it uses kd-core
//! (`port_forward`) and the generic browser.
//!
//! - [`Command::RequestPortForward`] is checked in this order: a kind that cannot be
//!   forwarded, is not discovered, has no namespace or a name kubectl could misread
//!   (`protected.invalid_target`); the identity not confirmed or the environment not
//!   read (`protected.identity_unconfirmed`); no context or no connection
//!   (`protected.offline`); kubectl missing (`port_forward.kubectl_not_found`); the
//!   limit (`port_forward.limit`). Then the I/O side reads the object once
//!   ([`ForwardTask::Resolve`]) and the dialog gets its declared ports. A request alone
//!   never starts kubectl.
//! - [`Command::ConfirmPortForward`] ("Démarrer" of the dialog) is checked again:
//!   the request is still the pending one and the context, identity and connection are
//!   still what the dialog showed (else `protected.request_stale`, the dialog closes);
//!   then the ports, a Service port it does not declare, a busy local port and the limit
//!   (the dialog stays open). Only then does [`ForwardTask::Start`] run kubectl.
//! - Each forward is one row of the host status, newest first, at most
//!   [`MAX_FORWARDS`] (the oldest ended row goes first). Stop and remove are always
//!   handled, whatever their generation. A new host (context switch) starts empty: the
//!   I/O side of the old one killed its forwards.

use std::collections::VecDeque;

use kd_api::codes::param;
use kd_api::port_forward::{
    DeclaredPort, ForwardKind, ForwardRequest, ForwardState, MAX_FORWARDS, MIN_LOCAL_PORT,
    PortForward, valid_local, valid_remote,
};
use kd_api::resources::ResourceKind;
use kd_api::{Code, Command, Event, EventMessage, Generation, ObjectKey, Params};
use kd_core::port_forward::{ForwardEnd, ForwardTarget, forward_args, free_port, port_free};

use crate::detail::EventSink;
use crate::kinds::KindHost;
use crate::protected::Gate;

/// What the I/O side must do for a forward.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ForwardTask {
    /// Read `object` once for its declared ports; answer [`ForwardInput::Resolved`].
    Resolve {
        request: u64,
        object: ObjectKey,
        kind: ResourceKind,
        forward: ForwardKind,
    },
    /// Run kubectl; answer [`ForwardInput::Active`], then [`ForwardInput::Ended`].
    Start { id: u64, target: ForwardTarget },
    /// Stop a running forward (its whole process group).
    Stop { id: u64 },
}

/// The declared ports of the object of a request (port, name), or why it could not be
/// read (a code and its parameters).
pub(crate) type Resolution = Result<Vec<(u16, Option<String>)>, (Code, Params)>;

/// What the I/O side answers.
#[derive(Debug)]
pub(crate) enum ForwardInput {
    /// The declared ports of the object of a request, or why it could not be read.
    Resolved { request: u64, outcome: Resolution },
    /// kubectl listens on the local port.
    Active { id: u64 },
    /// kubectl ended.
    Ended { id: u64, end: ForwardEnd },
}

/// Whether a command is one of the port-forward commands.
pub(crate) fn is_port_forward_command(command: &Command) -> bool {
    matches!(
        command,
        Command::RequestPortForward { .. }
            | Command::ConfirmPortForward { .. }
            | Command::CancelPortForward
            | Command::StopPortForward { .. }
            | Command::RemovePortForward { .. }
    )
}

/// Whether a port-forward command only closes or stops something: handled whatever its
/// generation.
pub(crate) fn is_port_forward_stop_command(command: &Command) -> bool {
    matches!(
        command,
        Command::CancelPortForward
            | Command::StopPortForward { .. }
            | Command::RemovePortForward { .. }
    )
}

/// Kills every forward of this process (quit, relaunch); one log line when there were
/// any.
pub(crate) fn stop_all() -> usize {
    let count = kd_core::port_forward::kill_all();
    if count > 0 {
        tracing::info!(count, "port-forwards stopped at quit");
    }
    count
}

/// A request whose dialog is shown (or about to be).
#[derive(Debug, Clone)]
struct Pending {
    object: ObjectKey,
    kind: ForwardKind,
    /// The context and the identity the dialog shows.
    context: String,
    identity: String,
    remote_port: Option<u16>,
    local_port: Option<u16>,
    /// The declared ports, once read.
    ports: Option<Vec<DeclaredPort>>,
}

/// What an allowed request is made of.
struct Allowed {
    forward: ForwardKind,
    kind: ResourceKind,
    context: String,
    identity: String,
}

/// The port-forwards of one host.
#[derive(Debug, Default)]
pub(crate) struct PortForwardHost {
    pending: Option<(u64, Pending)>,
    last_id: u64,
    /// Newest first.
    rows: Vec<PortForward>,
    outbox: VecDeque<Event>,
}

impl PortForwardHost {
    /// No forward.
    pub(crate) fn new() -> Self {
        PortForwardHost::default()
    }

    /// The rows of the host status, newest first.
    pub(crate) fn forwards(&self) -> &[PortForward] {
        &self.rows
    }

    fn next_id(&mut self) -> u64 {
        self.last_id += 1;
        self.last_id
    }

    fn running(&self) -> usize {
        self.rows
            .iter()
            .filter(|row| row.state.is_running())
            .count()
    }

    /// Whether a running forward listens on `port`.
    fn used(&self, port: u16) -> bool {
        self.rows
            .iter()
            .any(|row| row.state.is_running() && row.local_port == port)
    }

    /// Handles a port-forward command (its generation already checked, except for the
    /// stop commands); returns what the I/O side must do.
    pub(crate) fn handle(
        &mut self,
        command: &Command,
        gate: &Gate<'_>,
        kinds: &KindHost,
    ) -> Vec<ForwardTask> {
        match command {
            Command::RequestPortForward {
                object,
                remote_port,
                local_port,
            } => self.request(object, *remote_port, *local_port, gate, kinds),
            Command::ConfirmPortForward {
                request,
                remote_port,
                local_port,
            } => self.confirm(*request, *remote_port, *local_port, gate),
            Command::CancelPortForward => {
                self.pending = None;
                Vec::new()
            }
            Command::StopPortForward { id } => {
                match self
                    .rows
                    .iter_mut()
                    .find(|row| row.id == *id && row.state.is_running())
                {
                    Some(row) => {
                        row.state = ForwardState::Stopped;
                        vec![ForwardTask::Stop { id: *id }]
                    }
                    None => Vec::new(),
                }
            }
            Command::RemovePortForward { id } => {
                self.rows
                    .retain(|row| row.id != *id || row.state.is_running());
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    fn request(
        &mut self,
        object: &ObjectKey,
        remote_port: Option<u16>,
        local_port: Option<u16>,
        gate: &Gate<'_>,
        kinds: &KindHost,
    ) -> Vec<ForwardTask> {
        match self.refusal(object, gate, kinds) {
            Err((code, params)) => {
                self.outbox.push_back(Event::PortForwardUnavailable {
                    object: object.clone(),
                    code,
                    params,
                });
                Vec::new()
            }
            Ok(allowed) => {
                let request = self.next_id();
                self.pending = Some((
                    request,
                    Pending {
                        object: object.clone(),
                        kind: allowed.forward,
                        context: allowed.context,
                        identity: allowed.identity,
                        remote_port,
                        local_port,
                        ports: None,
                    },
                ));
                vec![ForwardTask::Resolve {
                    request,
                    object: object.clone(),
                    kind: allowed.kind,
                    forward: allowed.forward,
                }]
            }
        }
    }

    /// Why a forward of `object` cannot be asked now, or what its request is made of.
    fn refusal(
        &self,
        object: &ObjectKey,
        gate: &Gate<'_>,
        kinds: &KindHost,
    ) -> Result<Allowed, (Code, Params)> {
        let invalid = || (Code::ProtectedInvalidTarget, object_params(object, None));
        let forward = ForwardKind::of(object.kind).ok_or_else(invalid)?;
        let kind = kinds
            .kind_of_key(object)
            .filter(|kind| kind.namespaced)
            .ok_or_else(invalid)?;
        let namespace = object.namespace.clone().ok_or_else(invalid)?;
        let probe = ForwardTarget {
            context: gate
                .confirmation
                .map_or_else(|| "context".to_string(), |name| name.context.clone()),
            namespace,
            kind: forward,
            name: object.name.clone(),
            local: MIN_LOCAL_PORT,
            remote: 1,
        };
        if forward_args(&probe).is_err() {
            return Err((
                Code::ProtectedInvalidTarget,
                object_params(object, Some(forward)),
            ));
        }
        let identity = match gate.identity.user() {
            Some(user) if gate.exec.kubectl_found.is_some() => user.to_string(),
            _ => return Err((Code::ProtectedIdentityUnconfirmed, Params::new())),
        };
        let Some(confirmation) = gate.confirmation else {
            return Err((Code::ProtectedOffline, Params::new()));
        };
        if !gate.connected {
            return Err((
                Code::ProtectedOffline,
                Params::from([(param::CONTEXT.to_string(), confirmation.context.clone())]),
            ));
        }
        if gate.exec.kubectl_found == Some(false) {
            let params = gate
                .exec
                .path_source
                .map(|source| Params::from([(param::PATH.to_string(), source.to_string())]))
                .unwrap_or_default();
            return Err((Code::PortForwardKubectlNotFound, params));
        }
        let running = self.running();
        if running >= MAX_FORWARDS {
            return Err((Code::PortForwardLimit, count_params(running)));
        }
        Ok(Allowed {
            forward,
            kind,
            context: confirmation.context.clone(),
            identity,
        })
    }

    fn confirm(
        &mut self,
        request: u64,
        remote: u16,
        local: u16,
        gate: &Gate<'_>,
    ) -> Vec<ForwardTask> {
        let shown = match &self.pending {
            Some((pending_request, pending)) if *pending_request == request => {
                pending.ports.clone().map(|ports| (pending.clone(), ports))
            }
            _ => None,
        };
        let Some((pending, ports)) = shown else {
            self.reject(request, Code::ProtectedRequestStale, Params::new());
            return Vec::new();
        };
        let same = gate.connected
            && gate
                .confirmation
                .is_some_and(|confirmation| confirmation.context == pending.context)
            && gate.identity.user() == Some(pending.identity.as_str());
        if !same {
            self.pending = None;
            self.reject(request, Code::ProtectedRequestStale, Params::new());
            return Vec::new();
        }
        let port_params = |port: u16| Params::from([(param::PORT.to_string(), port.to_string())]);
        if !valid_remote(remote) {
            self.reject(request, Code::PortForwardInvalidPort, port_params(remote));
            return Vec::new();
        }
        if !valid_local(local) {
            self.reject(request, Code::PortForwardInvalidPort, port_params(local));
            return Vec::new();
        }
        if pending.kind.ports_must_be_declared() && !ports.iter().any(|port| port.port == remote) {
            let mut params = object_params(&pending.object, Some(pending.kind));
            params.remove(param::NAMESPACE);
            params.insert(param::PORT.to_string(), remote.to_string());
            self.reject(request, Code::PortForwardPortNotDeclared, params);
            return Vec::new();
        }
        if self.used(local) || !port_free(local) {
            self.reject(request, Code::PortForwardLocalPortBusy, port_params(local));
            return Vec::new();
        }
        let running = self.running();
        if running >= MAX_FORWARDS {
            self.reject(request, Code::PortForwardLimit, count_params(running));
            return Vec::new();
        }
        let target = ForwardTarget {
            context: pending.context.clone(),
            namespace: pending.object.namespace.clone().unwrap_or_default(),
            kind: pending.kind,
            name: pending.object.name.clone(),
            local,
            remote,
        };
        if forward_args(&target).is_err() {
            self.pending = None;
            self.reject(
                request,
                Code::ProtectedInvalidTarget,
                object_params(&pending.object, Some(pending.kind)),
            );
            return Vec::new();
        }
        self.pending = None;
        if self.rows.len() >= MAX_FORWARDS
            && let Some(oldest) = self.rows.iter().rposition(|row| !row.state.is_running())
        {
            self.rows.remove(oldest);
        }
        let id = self.next_id();
        self.rows.insert(
            0,
            PortForward {
                id,
                object: pending.object,
                kind: pending.kind,
                local_port: local,
                remote_port: remote,
                state: ForwardState::Starting,
            },
        );
        self.outbox
            .push_back(Event::PortForwardStarted { request, id });
        vec![ForwardTask::Start { id, target }]
    }

    fn reject(&mut self, request: u64, code: Code, params: Params) {
        self.outbox.push_back(Event::PortForwardRejected {
            request,
            code,
            params,
        });
    }

    /// Applies what the I/O side answered.
    pub(crate) fn apply(&mut self, input: ForwardInput) {
        match input {
            ForwardInput::Resolved { request, outcome } => self.resolved(request, outcome),
            ForwardInput::Active { id } => {
                if let Some(row) = self
                    .rows
                    .iter_mut()
                    .find(|row| row.id == id && row.state == ForwardState::Starting)
                {
                    row.state = ForwardState::Active;
                }
            }
            ForwardInput::Ended { id, end } => {
                if let Some(row) = self
                    .rows
                    .iter_mut()
                    .find(|row| row.id == id && row.state.is_running())
                {
                    row.state = match end {
                        ForwardEnd::Stopped => ForwardState::Stopped,
                        ForwardEnd::Failed {
                            code,
                            params,
                            stderr,
                            ..
                        } => ForwardState::Failed {
                            code,
                            params,
                            stderr,
                        },
                    };
                }
            }
        }
    }

    fn resolved(&mut self, request: u64, outcome: Resolution) {
        let Some((pending_request, pending)) = &self.pending else {
            return;
        };
        if *pending_request != request || pending.ports.is_some() {
            return;
        }
        let pending = pending.clone();
        let declared = match outcome {
            Err((code, params)) => {
                self.pending = None;
                self.outbox.push_back(Event::PortForwardUnavailable {
                    object: pending.object,
                    code,
                    params,
                });
                return;
            }
            Ok(declared) => declared,
        };
        if pending.kind.ports_must_be_declared() && declared.is_empty() {
            self.pending = None;
            let mut params = object_params(&pending.object, Some(pending.kind));
            params.remove(param::NAMESPACE);
            self.outbox.push_back(Event::PortForwardUnavailable {
                object: pending.object,
                code: Code::PortForwardNoPorts,
                params,
            });
            return;
        }
        let ports: Vec<DeclaredPort> = declared
            .into_iter()
            .map(|(port, name)| DeclaredPort {
                port,
                name,
                local: self.local_for(port),
            })
            .collect();
        let shown = ForwardRequest {
            request,
            context: pending.context.clone(),
            identity: pending.identity.clone(),
            object: pending.object.clone(),
            kind: pending.kind,
            ports: ports.clone(),
            remote_port: pending.remote_port,
            local_port: pending.local_port,
            free_local: free_port().unwrap_or(0),
        };
        self.pending = Some((
            request,
            Pending {
                ports: Some(ports),
                ..pending
            },
        ));
        self.outbox.push_back(Event::PortForwardConfirmation {
            request: Box::new(shown),
        });
    }

    /// The local port proposed for `port`: the same number when it is 1024 or more and
    /// free, else a free one.
    fn local_for(&self, port: u16) -> u16 {
        if valid_local(port) && !self.used(port) && port_free(port) {
            port
        } else {
            free_port().unwrap_or(0)
        }
    }

    /// Sends the waiting events; a full channel keeps the rest for the next tick.
    pub(crate) fn flush(&mut self, generation: Generation, sink: &dyn EventSink) -> bool {
        let mut sent = false;
        while let Some(event) = self.outbox.pop_front() {
            let message = EventMessage {
                generation,
                body: event,
            };
            if let Some(kept) = sink.try_send(message) {
                self.outbox.push_front(kept.body);
                break;
            }
            sent = true;
        }
        sent
    }
}

/// `kind`, `namespace` and `name` of `object` (`kind` is the Kubernetes kind name).
fn object_params(object: &ObjectKey, kind: Option<ForwardKind>) -> Params {
    let kind = kind.or_else(|| ForwardKind::of(object.kind)).map_or_else(
        || object.kind.as_str().to_string(),
        |kind| kind.name().to_string(),
    );
    let mut params = Params::from([
        (param::KIND.to_string(), kind),
        (param::NAME.to_string(), object.name.clone()),
    ]);
    if let Some(namespace) = &object.namespace {
        params.insert(param::NAMESPACE.to_string(), namespace.clone());
    }
    params
}

/// The `count` parameter.
fn count_params(count: usize) -> Params {
    Params::from([(param::COUNT.to_string(), count.to_string())])
}
