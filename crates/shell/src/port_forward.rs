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
//! - A forward that was active and is lost runs again ([`PortForwardHost::tick`], with
//!   the pauses of [`retry`]): the same [`ForwardTarget`], never another one, and only
//!   while the host is connected to the same context as the same identity. Each run has a
//!   number: what an older run still says is dropped. A forward is lost when its kubectl
//!   ends, when every Pod it could have picked is gone from the watched ones
//!   ([`ForwardPods`]), and when the computer wakes up ([`PortForwardHost::woke`]).
//! - A forward enters the list of those used before in the context ([`saved`]) the first
//!   time it listens. That list starts nothing: one of its lines is asked for as any
//!   forward ([`Command::RequestPortForward`]).

mod retry;
mod saved;

use std::collections::{BTreeMap, VecDeque};

use kd_api::codes::param;
use kd_api::port_forward::{
    DeclaredPort, ForwardKind, ForwardRequest, ForwardState, MAX_FORWARDS, MIN_LOCAL_PORT,
    PortForward, SavedForward, valid_local, valid_remote,
};
use kd_api::resources::ResourceKind;
use kd_api::text::display_safe;
use kd_api::time::has_come;
use kd_api::{Code, Command, Event, EventMessage, Generation, ObjectKey, Params, UnixMillis};
use kd_core::model::{State, Uid};
use kd_core::port_forward::{
    ForwardEnd, ForwardPods, ForwardTarget, forward_args, free_port, port_free,
};

use self::retry::{Outage, SETTLED_MS};
pub(crate) use self::saved::SavedForwards;
use crate::detail::EventSink;
use crate::kinds::KindHost;
use crate::protected::Gate;

/// How often the watched Pods behind a forward are looked at.
const LOOK_EVERY_MS: i64 = 1_000;

/// How long after kubectl listens the Pods it may have picked are still taken in: the
/// watch may be a little behind what kubectl read.
const PICK_WINDOW_MS: i64 = 3_000;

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
    /// Run kubectl; answer [`ForwardInput::Active`], then [`ForwardInput::Ended`]. A
    /// `run` above 1 is a reconnection.
    Start {
        id: u64,
        run: u32,
        target: ForwardTarget,
    },
    /// Stop a forward the user stopped (its whole process group, if one runs).
    Stop { id: u64, target: ForwardTarget },
    /// Kill the run of a forward that is lost for `code`; another run may follow.
    Drop {
        id: u64,
        target: ForwardTarget,
        code: Code,
    },
}

/// What the object of a request says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Resolved {
    /// Its declared TCP ports (port, name).
    pub(crate) ports: Vec<(u16, Option<String>)>,
    /// How to find its Pods.
    pub(crate) pods: Option<ForwardPods>,
}

/// What the object of a request says, or why it could not be read (a code and its
/// parameters).
pub(crate) type Resolution = Result<Resolved, (Code, Params)>;

/// What the I/O side answers.
#[derive(Debug)]
pub(crate) enum ForwardInput {
    /// The declared ports of the object of a request, or why it could not be read.
    Resolved { request: u64, outcome: Resolution },
    /// kubectl listens on the local port.
    Active { id: u64, run: u32 },
    /// kubectl ended.
    Ended { id: u64, run: u32, end: ForwardEnd },
    /// Who a new session of the host is signed in as (`None`: not told).
    SignedIn { user: Option<String> },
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
            | Command::PinSavedForward { .. }
            | Command::ForgetSavedForward { .. }
    )
}

/// Whether a port-forward command only closes or stops something, or changes the list of
/// those used before: handled whatever its generation.
pub(crate) fn is_port_forward_stop_command(command: &Command) -> bool {
    matches!(
        command,
        Command::CancelPortForward
            | Command::StopPortForward { .. }
            | Command::RemovePortForward { .. }
            | Command::PinSavedForward { .. }
            | Command::ForgetSavedForward { .. }
    )
}

/// Kills every forward of this process for good (quit, relaunch): none starts any more;
/// one log line when there were any.
pub(crate) fn stop_all() -> usize {
    let count = kd_core::port_forward::close();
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
    /// How to find its Pods, once read.
    pods: Option<ForwardPods>,
}

/// What the host keeps of a forward that goes on, beside its row: what "Démarrer"
/// confirmed, its run of kubectl and its outage.
#[derive(Debug)]
struct Held {
    /// The number of its row.
    id: u64,
    target: ForwardTarget,
    identity: String,
    pods: Option<ForwardPods>,
    /// The number of its last run, and whether that run goes on.
    run: u32,
    runs: bool,
    /// Since when this run listens.
    active_at: Option<UnixMillis>,
    /// The Pods this run may have picked.
    seen: BTreeMap<ObjectKey, Uid>,
    /// When the watched Pods are looked at next.
    look_at: UnixMillis,
    outage: Option<Outage>,
}

/// Why a forward was lost, or a run of its outage failed.
struct Reason {
    code: Code,
    params: Params,
    stderr: Vec<String>,
}

impl Reason {
    fn of(code: Code, params: Params) -> Self {
        Reason {
            code,
            params,
            stderr: Vec::new(),
        }
    }
}

impl Held {
    /// The state of a forward that was active, lost `now` for `reason`: it runs again
    /// after a pause, or it failed when that cannot help.
    fn lost(&mut self, reason: Reason, now: UnixMillis) -> ForwardState {
        self.runs = false;
        self.active_at = None;
        self.seen.clear();
        let outage = self.outage.get_or_insert_with(|| Outage::new(now));
        if outage.failed(reason.code, now) {
            ForwardState::Reconnecting {
                since: outage.since,
                code: reason.code,
                params: reason.params,
                stderr: reason.stderr,
            }
        } else {
            self.given_up(reason, now)
        }
    }

    /// The state of a forward no run follows any more.
    fn given_up(&self, reason: Reason, now: UnixMillis) -> ForwardState {
        log_given_up(self.id, &self.target, reason.code);
        ForwardState::Failed {
            code: reason.code,
            params: reason.params,
            stderr: reason.stderr,
            // Lost and given up at once: nothing was tried.
            retried_for: self
                .outage
                .as_ref()
                .map(|outage| outage.tried(now))
                .filter(|tried| *tried >= 1_000),
        }
    }

    /// Whether the Pods this run may have picked are all gone, from the Pods the app
    /// watches (at most once every [`LOOK_EVERY_MS`]).
    fn pods_gone(&mut self, state: &State, now: UnixMillis) -> bool {
        let (Some(pods), Some(active_at)) = (&self.pods, self.active_at) else {
            return false;
        };
        if !has_come(self.look_at, now, LOOK_EVERY_MS) {
            return false;
        }
        self.look_at = now + LOOK_EVERY_MS;
        if self.seen.is_empty() || now - active_at < PICK_WINDOW_MS {
            self.seen.extend(pods.pickable(state).unwrap_or_default());
        }
        pods.all_gone(state, &self.seen)
    }
}

/// The line of a forward that was lost and does not run again.
fn log_given_up(id: u64, target: &ForwardTarget, code: Code) {
    tracing::info!(
        context = %display_safe(&target.context),
        id,
        kind = target.kind.name(),
        namespace = %display_safe(&target.namespace),
        name = %display_safe(&target.name),
        local_port = target.local,
        remote_port = target.remote,
        code = code.as_str(),
        "port-forward given up"
    );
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
    /// Beside each row that goes on, by id.
    held: BTreeMap<u64, Held>,
    /// Who the last session of the host is signed in as, when it was told.
    signed_in: Option<String>,
    /// When [`PortForwardHost::tick`] ran last.
    ticked_at: Option<UnixMillis>,
    /// Those used before in the context.
    saved: SavedForwards,
    outbox: VecDeque<Event>,
}

impl PortForwardHost {
    /// No forward; `saved` are those used before in the context.
    pub(crate) fn new(saved: SavedForwards) -> Self {
        PortForwardHost {
            saved,
            ..PortForwardHost::default()
        }
    }

    /// Those used before in the context, as the host status shows them.
    pub(crate) fn saved(&self) -> Vec<SavedForward> {
        self.saved.rows()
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
            Command::StopPortForward { id } => self.stop(*id),
            Command::RemovePortForward { id } => {
                self.rows
                    .retain(|row| row.id != *id || row.state.is_running());
                Vec::new()
            }
            Command::PinSavedForward { target, pinned } => {
                self.saved.pin(target, *pinned);
                Vec::new()
            }
            Command::ForgetSavedForward { target } => {
                self.saved.forget(target);
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    /// "Arrêter": ends its run, if one goes on, and its retries.
    fn stop(&mut self, id: u64) -> Vec<ForwardTask> {
        let Some(held) = self.held.remove(&id) else {
            return Vec::new();
        };
        if let Some(row) = self.rows.iter_mut().find(|row| row.id == id) {
            row.state = ForwardState::Stopped;
        }
        vec![ForwardTask::Stop {
            id,
            target: held.target,
        }]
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
                        pods: None,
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
            context: gate.context.unwrap_or("context").to_string(),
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
        let Some(context) = gate.context else {
            return Err((Code::ProtectedOffline, Params::new()));
        };
        if !gate.connected {
            return Err((Code::ProtectedOffline, context_params(context)));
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
            context: context.to_string(),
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
            && gate.context == Some(pending.context.as_str())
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
        self.held.insert(
            id,
            Held {
                id,
                target: target.clone(),
                identity: pending.identity,
                pods: pending.pods,
                run: 1,
                runs: true,
                active_at: None,
                seen: BTreeMap::new(),
                look_at: 0,
                outage: None,
            },
        );
        self.outbox
            .push_back(Event::PortForwardStarted { request, id });
        vec![ForwardTask::Start { id, run: 1, target }]
    }

    fn reject(&mut self, request: u64, code: Code, params: Params) {
        self.outbox.push_back(Event::PortForwardRejected {
            request,
            code,
            params,
        });
    }

    /// Applies what the I/O side answered.
    pub(crate) fn apply(&mut self, input: ForwardInput, now: UnixMillis) {
        match input {
            ForwardInput::Resolved { request, outcome } => self.resolved(request, outcome),
            ForwardInput::SignedIn { user } => self.signed_in = user,
            ForwardInput::Active { id, run } => {
                let Some((row, held)) = self.current(id, run) else {
                    return;
                };
                held.active_at = Some(now);
                held.look_at = now;
                row.state = ForwardState::Active;
                // A reconnection is not another use.
                let used = (run == 1).then(|| row.clone());
                if let Some(forward) = used {
                    self.saved.used(&forward);
                }
            }
            ForwardInput::Ended { id, run, end } => {
                let Some((row, held)) = self.current(id, run) else {
                    return;
                };
                row.state = match end {
                    ForwardEnd::Stopped => ForwardState::Stopped,
                    ForwardEnd::Failed {
                        code,
                        params,
                        stderr,
                        ..
                    } => {
                        let reason = Reason {
                            code,
                            params,
                            stderr,
                        };
                        // Never active yet: the user is there and reads why.
                        if held.active_at.is_none() && held.outage.is_none() {
                            ForwardState::Failed {
                                code: reason.code,
                                params: reason.params,
                                stderr: reason.stderr,
                                retried_for: None,
                            }
                        } else {
                            held.lost(reason, now)
                        }
                    }
                };
                if !row.state.is_running() {
                    self.held.remove(&id);
                }
            }
        }
    }

    /// The row of a forward and what is held of it, when `run` is the run that goes on.
    fn current(&mut self, id: u64, run: u32) -> Option<(&mut PortForward, &mut Held)> {
        let held = self
            .held
            .get_mut(&id)
            .filter(|held| held.runs && held.run == run)?;
        let row = self.rows.iter_mut().find(|row| row.id == id)?;
        Some((row, held))
    }

    /// Follows every forward: ends an outage that is over, sees the Pods of an active one
    /// go, and starts the next run of a lost one when its pause is over. Nothing starts
    /// while the host is not connected, nor ever for another context or identity than
    /// the confirmed ones.
    pub(crate) fn tick(
        &mut self,
        now: UnixMillis,
        gate: &Gate<'_>,
        state: &State,
    ) -> Vec<ForwardTask> {
        let elapsed = now - self.ticked_at.replace(now).unwrap_or(now);
        let mut tasks = Vec::new();
        for row in &mut self.rows {
            let Some(held) = self.held.get_mut(&row.id) else {
                continue;
            };
            // The clock was set back: what is counted from it goes back too.
            if elapsed < 0 {
                held.active_at = held.active_at.map(|at| at + elapsed);
                if let Some(outage) = &mut held.outage {
                    outage.hold(elapsed);
                }
            }
            if let ForwardState::Reconnecting {
                code,
                params,
                stderr,
                ..
            } = &mut row.state
            {
                let Some(outage) = held.outage.as_mut().filter(|_| !held.runs) else {
                    continue;
                };
                let other = |user: Option<&str>| user.is_some_and(|user| user != held.identity);
                if gate.context != Some(held.target.context.as_str())
                    || other(gate.identity.user())
                    || other(self.signed_in.as_deref())
                {
                    let reason = Reason::of(
                        Code::PortForwardChanged,
                        context_params(&held.target.context),
                    );
                    row.state = held.given_up(reason, now);
                } else if !gate.connected || gate.identity.user().is_none() {
                    outage.hold(elapsed.max(0));
                } else if outage.is_over(now) {
                    let reason = Reason {
                        code: *code,
                        params: std::mem::take(params),
                        stderr: std::mem::take(stderr),
                    };
                    row.state = held.given_up(reason, now);
                } else if now >= outage.next_at {
                    let ready = held.pods.as_ref().and_then(|pods| pods.any_ready(state));
                    if ready == Some(false) {
                        // Looked at again soon: the run follows the first ready Pod.
                        outage.next_at = now + LOOK_EVERY_MS;
                        *code = Code::PortForwardPodNotReady;
                        *params = object_params(&row.object, Some(row.kind));
                        params.remove(param::NAMESPACE);
                    } else {
                        outage.run();
                        held.run += 1;
                        held.runs = true;
                        tasks.push(ForwardTask::Start {
                            id: row.id,
                            run: held.run,
                            target: held.target.clone(),
                        });
                    }
                }
            } else if let Some(active_at) = held.active_at {
                if now - active_at >= SETTLED_MS {
                    held.outage = None;
                }
                if held.pods_gone(state, now) {
                    let code = Code::PortForwardPodGone;
                    tasks.push(ForwardTask::Drop {
                        id: row.id,
                        target: held.target.clone(),
                        code,
                    });
                    row.state = held.lost(Reason::of(code, Params::new()), now);
                }
            }
        }
        self.forget_ended();
        self.saved.look(state, now);
        tasks
    }

    /// The computer slept: a connection from before looks alive and often is not. Every
    /// forward that was active runs again, and the pauses start again.
    pub(crate) fn woke(&mut self, now: UnixMillis) -> Vec<ForwardTask> {
        // The sleep itself is over: the next tick must not hold the new pauses for it.
        self.ticked_at = Some(now);
        let mut tasks = Vec::new();
        for row in &mut self.rows {
            let Some(held) = self.held.get_mut(&row.id) else {
                continue;
            };
            if held.active_at.is_none() && held.outage.is_none() {
                continue;
            }
            let code = Code::PortForwardWokeUp;
            if held.runs {
                tasks.push(ForwardTask::Drop {
                    id: row.id,
                    target: held.target.clone(),
                    code,
                });
            }
            held.outage = match &held.outage {
                Some(outage) if held.active_at.is_none() => Some(outage.woken(now)),
                _ => None,
            };
            row.state = held.lost(Reason::of(code, Params::new()), now);
        }
        tasks
    }

    /// Drops what is held of the forwards that ended.
    fn forget_ended(&mut self) {
        let rows = &self.rows;
        self.held.retain(|id, _| {
            rows.iter()
                .any(|row| row.id == *id && row.state.is_running())
        });
    }

    fn resolved(&mut self, request: u64, outcome: Resolution) {
        let Some((pending_request, pending)) = &self.pending else {
            return;
        };
        if *pending_request != request || pending.ports.is_some() {
            return;
        }
        let pending = pending.clone();
        match &outcome {
            Ok(_) => self.saved.found(&pending.object, true),
            Err((Code::DetailNotFound, _)) => self.saved.found(&pending.object, false),
            Err(_) => {}
        }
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
            Ok(resolved) => resolved,
        };
        let Resolved {
            ports: declared,
            pods,
        } = declared;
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
                pods,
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

/// The `context` parameter.
fn context_params(context: &str) -> Params {
    Params::from([(param::CONTEXT.to_string(), context.to_string())])
}

/// The `count` parameter.
fn count_params(count: usize) -> Params {
    Params::from([(param::COUNT.to_string(), count.to_string())])
}

#[cfg(test)]
mod tests;
