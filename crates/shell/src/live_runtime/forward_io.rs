//! The port-forwards on the `kd-io` thread.
//!
//! - A request reads its object once over the session transport
//!   (`kd_core::resources::fetch_object`, at most [`RESOLVE_DEADLINE`]) and answers its
//!   declared TCP ports and how to find its Pods. Outside a session it fails at once with
//!   `protected.offline`.
//! - A confirmed forward runs `kubectl port-forward` as a tokio task
//!   ([`kd_core::port_forward::run_forward`]) with the resolved environment, as an exec
//!   would find kubectl. It does not need the session: forwards outlive a reconnection.
//!   The engine side decides when a lost forward runs again; its new run waits for the end
//!   of the old one, which may still hold the local port.
//! - Stop cancels its task (the whole process group is killed). When the host stops,
//!   every running forward is cancelled, then the runtime drops their tasks (each drop
//!   kills its group too).
//! - One log line per start (with the number of the run), stop, loss and failure: the
//!   context, id, kind, namespace, name and ports, the code of a loss or a failure; never
//!   the argument list, the environment or the stderr of kubectl.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::Sender;
use kd_api::codes::param;
use kd_api::text::display_safe;
use kd_api::{Code, Params};
use kd_core::live::params_of;
use kd_core::port_forward::{
    CancellationToken, ForwardEnd, ForwardPods, ForwardTarget, START_TIMEOUT, declared_ports,
    forward_args, run_forward,
};
use kd_core::resources::{ObjectOutcome, fetch_object};
use tokio::task::JoinHandle;

use super::{ClusterSession, EngineInput};
use crate::exec_run::{ExecEnvironment, forward_command};
use crate::port_forward::{ForwardInput, ForwardTask, Resolved};

/// The longest the read of the object of a request may take.
const RESOLVE_DEADLINE: Duration = Duration::from_secs(30);

/// One forward that runs.
struct Running {
    stop: CancellationToken,
    task: JoinHandle<()>,
    target: ForwardTarget,
}

/// A failure of the host itself: kubectl did not run.
fn failed(code: Code, params: Params) -> ForwardEnd {
    ForwardEnd::Failed {
        code,
        params,
        exit_code: None,
        signal: None,
        stderr: Vec::new(),
    }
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
        session: Option<&ClusterSession>,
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
                        Ok(ObjectOutcome::Found(value)) => Ok(Resolved {
                            ports: declared_ports(forward, &value),
                            pods: ForwardPods::of(
                                forward,
                                object.namespace.as_deref().unwrap_or_default(),
                                &object.name,
                                &value,
                            ),
                        }),
                        Ok(ObjectOutcome::Absent) => Err((
                            Code::DetailNotFound,
                            params_of([
                                (param::KIND, Some(forward.name().to_string())),
                                (param::NAMESPACE, object.namespace.clone()),
                                (param::NAME, Some(object.name.clone())),
                            ]),
                        )),
                        Ok(ObjectOutcome::Forbidden(params)) => Err((Code::RbacForbidden, params)),
                        Ok(ObjectOutcome::Failed(code, params)) => Err((code, params)),
                    };
                    let _ = inputs.send(EngineInput::PortForward(ForwardInput::Resolved {
                        request,
                        outcome,
                    }));
                });
            }
            ForwardTask::Start { id, run, target } => {
                self.start(id, run, target, session, environment);
            }
            ForwardTask::Stop { id, target } => {
                log_stopped(id, &target, "asked");
                if let Some(running) = self.running.remove(&id) {
                    running.stop.cancel();
                }
            }
            ForwardTask::Drop { id, target, code } => {
                log_lost(id, &target, code);
                // Kept until its task ends: the next run waits for it.
                if let Some(running) = self.running.get(&id) {
                    running.stop.cancel();
                }
            }
        }
    }

    /// Answers that the reconnection `run` of a forward cannot run any more: its context
    /// leads to another cluster or user than the one confirmed.
    pub(super) fn refuse_changed(&self, id: u64, run: u32, target: &ForwardTarget) {
        let end = failed(
            Code::PortForwardChanged,
            Params::from([(param::CONTEXT.to_string(), target.context.clone())]),
        );
        log_failed(id, target, &end);
        let _ = self
            .inputs
            .send(EngineInput::PortForward(ForwardInput::Ended {
                id,
                run,
                end,
            }));
    }

    /// Starts kubectl for a confirmed forward (or answers why it cannot start).
    fn start(
        &mut self,
        id: u64,
        run: u32,
        target: ForwardTarget,
        session: Option<&ClusterSession>,
        environment: Option<ExecEnvironment>,
    ) {
        let command = match (session, environment, forward_args(&target)) {
            (None, _, _) => Err(failed(
                Code::ProtectedOffline,
                Params::from([(param::CONTEXT.to_string(), target.context.clone())]),
            )),
            (Some(_), _, Err(_)) => Err(failed(Code::ProtectedInvalidTarget, Params::new())),
            (Some(_), None, Ok(_)) => Err(failed(Code::PortForwardKubectlNotFound, Params::new())),
            (Some(_), Some(environment), Ok(args)) => match forward_command(&environment, args) {
                Ok(Some(command)) => Ok(command),
                Ok(None) => {
                    let params = environment
                        .path_source
                        .map(|source| Params::from([(param::PATH.to_string(), source)]))
                        .unwrap_or_default();
                    Err(failed(Code::PortForwardKubectlNotFound, params))
                }
                Err(error) => Err(failed(error.code(), Params::new())),
            },
        };
        let command = match command {
            Ok(command) => command,
            Err(end) => {
                log_failed(id, &target, &end);
                let _ = self
                    .inputs
                    .send(EngineInput::PortForward(ForwardInput::Ended {
                        id,
                        run,
                        end,
                    }));
                return;
            }
        };
        let stop = CancellationToken::new();
        let inputs = self.inputs.clone();
        let logged = target.clone();
        let previous = self.running.remove(&id);
        let task = tokio::spawn({
            let stop = stop.clone();
            async move {
                if let Some(previous) = previous {
                    previous.stop.cancel();
                    let _ = previous.task.await;
                }
                // Stopped while it waited: nothing starts.
                if stop.is_cancelled() {
                    return;
                }
                log_started(id, run, &logged);
                let active = inputs.clone();
                let end = run_forward(
                    command,
                    logged.clone(),
                    START_TIMEOUT,
                    move || {
                        let _ =
                            active.send(EngineInput::PortForward(ForwardInput::Active { id, run }));
                    },
                    stop,
                )
                .await;
                log_failed(id, &logged, &end);
                let _ = inputs.send(EngineInput::PortForward(ForwardInput::Ended {
                    id,
                    run,
                    end,
                }));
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

/// The start line of a forward; `run` counts its runs (1: "Démarrer").
fn log_started(id: u64, run: u32, target: &ForwardTarget) {
    tracing::info!(
        context = %display_safe(&target.context),
        id,
        run,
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

/// The line of a forward the host found lost while its kubectl was still there.
fn log_lost(id: u64, target: &ForwardTarget, code: Code) {
    tracing::info!(
        context = %display_safe(&target.context),
        id,
        kind = target.kind.name(),
        namespace = %display_safe(&target.namespace),
        name = %display_safe(&target.name),
        local_port = target.local,
        remote_port = target.remote,
        code = code.as_str(),
        "port-forward lost"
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
