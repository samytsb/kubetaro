//! The port-forwards on the `kd-io` thread.
//!
//! - A request reads its object once over the session transport
//!   (`kd_core::resources::fetch_object`, at most [`RESOLVE_DEADLINE`]) and answers its
//!   declared TCP ports. Outside a session it fails at once with `protected.offline`.
//! - A confirmed forward runs `kubectl port-forward` as a tokio task
//!   ([`kd_core::port_forward::run_forward`]) with the resolved environment, as an exec
//!   would find kubectl. It does not need the session: forwards outlive a reconnection,
//!   and never reconnect by themselves.
//! - Stop cancels its task (the whole process group is killed). When the host stops,
//!   every running forward is cancelled, then the runtime drops their tasks (each drop
//!   kills its group too).
//! - One log line per start, stop and failure: the context, id, kind, namespace, name
//!   and ports, the code of a failure; never the argument list, the environment or the
//!   stderr of kubectl.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::Sender;
use kd_api::codes::param;
use kd_api::text::display_safe;
use kd_api::{Code, Params};
use kd_core::live::params_of;
use kd_core::port_forward::{
    CancellationToken, ForwardEnd, ForwardTarget, START_TIMEOUT, declared_ports, forward_args,
    run_forward,
};
use kd_core::resources::{ObjectOutcome, fetch_object};
use tokio::task::JoinHandle;

use super::EngineInput;
use super::protected_io::RevealSession;
use crate::exec_run::{ExecEnvironment, forward_command};
use crate::port_forward::{ForwardInput, ForwardTask};

/// The longest the read of the object of a request may take.
const RESOLVE_DEADLINE: Duration = Duration::from_secs(30);

/// One forward that runs.
struct Running {
    stop: CancellationToken,
    task: JoinHandle<()>,
    target: ForwardTarget,
}

/// The forwards of the host, across sessions.
pub(super) struct ForwardTasks {
    inputs: Sender<EngineInput>,
    running: BTreeMap<u64, Running>,
}

impl ForwardTasks {
    /// No forward.
    pub(super) fn new(inputs: Sender<EngineInput>) -> Self {
        ForwardTasks {
            inputs,
            running: BTreeMap::new(),
        }
    }

    /// Runs one task. `session` is the connected session, if any; `environment` what
    /// kubectl needs, once the environment is read.
    pub(super) fn execute(
        &mut self,
        task: ForwardTask,
        session: Option<&RevealSession>,
        environment: Option<ExecEnvironment>,
    ) {
        self.running
            .retain(|_, running| !running.task.is_finished());
        match task {
            ForwardTask::Resolve {
                request,
                object,
                kind,
                forward,
            } => {
                let inputs = self.inputs.clone();
                let Some(session) = session else {
                    let outcome = Err((Code::ProtectedOffline, Params::new()));
                    let _ = inputs.send(EngineInput::PortForward(ForwardInput::Resolved {
                        request,
                        outcome,
                    }));
                    return;
                };
                let transport = Arc::clone(&session.transport);
                tokio::spawn(async move {
                    let fetched = tokio::time::timeout(
                        RESOLVE_DEADLINE,
                        fetch_object(&*transport, &kind, &object),
                    )
                    .await;
                    let outcome = match fetched {
                        Err(_) => Err((Code::WatchUnreachable, Params::new())),
                        Ok(ObjectOutcome::Found(value)) => Ok(declared_ports(forward, &value)),
                        Ok(ObjectOutcome::Absent) => Err((
                            Code::DetailNotFound,
                            params_of([
                                (param::KIND, Some(forward.name().to_string())),
                                (param::NAMESPACE, object.namespace.clone()),
                                (param::NAME, Some(object.name.clone())),
                            ]),
                        )),
                        Ok(ObjectOutcome::Forbidden(params)) => Err((Code::RbacForbidden, params)),
                        Ok(ObjectOutcome::Failed(code)) => Err((code, Params::new())),
                    };
                    let _ = inputs.send(EngineInput::PortForward(ForwardInput::Resolved {
                        request,
                        outcome,
                    }));
                });
            }
            ForwardTask::Start { id, target } => self.start(id, target, session, environment),
            ForwardTask::Stop { id } => {
                if let Some(running) = self.running.remove(&id) {
                    log_stopped(id, &running.target, "asked");
                    running.stop.cancel();
                }
            }
        }
    }

    /// Starts kubectl for a confirmed forward (or answers why it cannot start).
    fn start(
        &mut self,
        id: u64,
        target: ForwardTarget,
        session: Option<&RevealSession>,
        environment: Option<ExecEnvironment>,
    ) {
        let failed = |code: Code, params: Params| ForwardEnd::Failed {
            code,
            params,
            exit_code: None,
            signal: None,
            stderr: Vec::new(),
        };
        let command = match (session, environment, forward_args(&target)) {
            (None, _, _) => Err(failed(
                Code::ProtectedOffline,
                Params::from([(param::CONTEXT.to_string(), target.context.clone())]),
            )),
            (Some(_), _, Err(_)) => Err(failed(Code::ProtectedInvalidTarget, Params::new())),
            (Some(_), None, Ok(_)) => Err(failed(Code::PortForwardKubectlNotFound, Params::new())),
            (Some(_), Some(environment), Ok(args)) => forward_command(&environment, args)
                .ok_or_else(|| {
                    let params = environment
                        .path_source
                        .map(|source| Params::from([(param::PATH.to_string(), source)]))
                        .unwrap_or_default();
                    failed(Code::PortForwardKubectlNotFound, params)
                }),
        };
        let command = match command {
            Ok(command) => command,
            Err(end) => {
                log_failed(id, &target, &end);
                let _ = self
                    .inputs
                    .send(EngineInput::PortForward(ForwardInput::Ended { id, end }));
                return;
            }
        };
        let stop = CancellationToken::new();
        let inputs = self.inputs.clone();
        let logged = target.clone();
        let local = target.local;
        let task = tokio::spawn({
            let stop = stop.clone();
            async move {
                log_started(id, &logged);
                let active = inputs.clone();
                let end = run_forward(
                    command,
                    local,
                    START_TIMEOUT,
                    move || {
                        let _ = active.send(EngineInput::PortForward(ForwardInput::Active { id }));
                    },
                    stop,
                )
                .await;
                log_failed(id, &logged, &end);
                let _ = inputs.send(EngineInput::PortForward(ForwardInput::Ended { id, end }));
            }
        });
        self.running.insert(id, Running { stop, task, target });
    }

    /// The host stops: every running forward is cancelled (one log line each). The
    /// runtime then drops their tasks, which kills their groups.
    pub(super) fn shutdown(&mut self) {
        for (id, running) in std::mem::take(&mut self.running) {
            if running.task.is_finished() {
                continue;
            }
            log_stopped(id, &running.target, "host_stopped");
            running.stop.cancel();
        }
    }
}

/// The start line of a forward.
fn log_started(id: u64, target: &ForwardTarget) {
    tracing::info!(
        context = %display_safe(&target.context),
        id,
        kind = target.kind.name(),
        namespace = %display_safe(&target.namespace),
        name = %display_safe(&target.name),
        local_port = target.local,
        remote_port = target.remote,
        "port-forward started"
    );
}

/// The stop line of a forward; `reason` is `asked` or `host_stopped`.
fn log_stopped(id: u64, target: &ForwardTarget, reason: &'static str) {
    tracing::info!(
        context = %display_safe(&target.context),
        id,
        kind = target.kind.name(),
        namespace = %display_safe(&target.namespace),
        name = %display_safe(&target.name),
        local_port = target.local,
        remote_port = target.remote,
        reason,
        "port-forward stopped"
    );
}

/// The failure line of a forward (nothing for a stop: its line was written when it was
/// asked).
fn log_failed(id: u64, target: &ForwardTarget, end: &ForwardEnd) {
    if let ForwardEnd::Failed {
        code,
        exit_code,
        signal,
        ..
    } = end
    {
        tracing::info!(
            context = %display_safe(&target.context),
            id,
            kind = target.kind.name(),
            namespace = %display_safe(&target.namespace),
            name = %display_safe(&target.name),
            local_port = target.local,
            remote_port = target.remote,
            code = code.as_str(),
            exit_code = ?exit_code,
            signal = ?signal,
            "port-forward failed"
        );
    }
}
