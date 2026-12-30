//! A Rollout of Argo Rollouts on the `kd-io` thread: the analyses of the detail
//! ([`ArgoRunsTasks`]), and what the popup and the confirmed order of `super::protected_io`
//! need ([`order_read`], [`order_answer`]).
//!
//! - A read of the detail runs as a tokio task over the session transport
//!   (`kd_core::argo_rollout::read_runs`); its answer goes to the engine thread as
//!   [`EngineInput::ArgoRuns`]. One read at a time: a newer read, `Cancel` or the end of the
//!   session aborts it. Outside a session nothing is read and nothing is answered.
//! - A 403 gets the `kubectl auth can-i` command of the request refused and the user, with
//!   `--subresource=status` for a change of the status.
//! - The log has how many analyses were read and the order sent, never a message, an argument
//!   or a value of an analysis.

use crossbeam_channel::Sender;
use kd_api::argo_rollout::{ANALYSIS_RUNS, RolloutFacts, RolloutOrder, RolloutRuns, RunsRefused};
use kd_api::codes::param;
use kd_api::{Code, Params};
use kd_core::argo_rollout::{OrderRefused, read_order, read_runs};
use kd_core::confirmed::WriteStep;
use tokio::task::AbortHandle;

use super::protected_io::add_can_i;
use super::write_target::WriteTarget;
use super::{ClusterSession, EngineInput};
use crate::argo_runs::{ArgoRunsInput, ArgoRunsTask};
use crate::protected::EditResult;

/// The read of the detail in flight.
pub(super) struct ArgoRunsTasks {
    inputs: Sender<EngineInput>,
    read: Option<AbortHandle>,
}

impl ArgoRunsTasks {
    /// Nothing in flight.
    pub(super) fn new(inputs: Sender<EngineInput>) -> Self {
        ArgoRunsTasks { inputs, read: None }
    }

    /// Runs one task. `session` is the connected session, if any.
    pub(super) fn execute(&mut self, task: ArgoRunsTask, session: Option<&ClusterSession>) {
        self.cancel();
        let (
            ArgoRunsTask::Read {
                id,
                rollout,
                served,
            },
            Some(session),
        ) = (task, session.cloned())
        else {
            return;
        };
        let inputs = self.inputs.clone();
        let task = tokio::spawn(async move {
            let namespace = rollout.namespace.as_deref();
            let command = |code: Code, params: &mut Params, verb: &str, plural: &str| {
                if code == Code::ReadForbidden {
                    add_can_i(params, verb, &rollout.group, plural, namespace, &session);
                }
            };
            let runs = match read_runs(&*session.transport, &rollout, served).await {
                Ok(mut runs) => {
                    if let Some(refused) = &mut runs.refused {
                        command(refused.code, &mut refused.params, "list", ANALYSIS_RUNS);
                    }
                    runs
                }
                Err(refused) => {
                    let mut params = refused.params;
                    command(refused.code, &mut params, "get", &rollout.plural);
                    RolloutRuns {
                        refused: Some(RunsRefused {
                            code: refused.code,
                            params,
                        }),
                        ..RolloutRuns::default()
                    }
                }
            };
            tracing::debug!(
                versions = runs.versions.len(),
                analyses = runs.runs.len(),
                code = runs
                    .refused
                    .as_ref()
                    .map_or("ok", |refused| refused.code.as_str()),
                "analyses of a rollout read"
            );
            let _ = inputs.send(EngineInput::ArgoRuns(ArgoRunsInput { id, runs }));
        });
        self.read = Some(task.abort_handle());
    }

    /// Aborts the read in flight (its connection closes; its answer never comes).
    pub(super) fn cancel(&mut self) {
        if let Some(task) = self.read.take() {
            task.abort();
        }
    }
}

impl Drop for ArgoRunsTasks {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// The word of the log for `order`.
pub(super) fn verb(order: RolloutOrder) -> &'static str {
    match order {
        RolloutOrder::Promote => "rollout promotion",
        RolloutOrder::PromoteFull => "rollout full promotion",
        RolloutOrder::Abort => "rollout abort",
        RolloutOrder::Retry => "rollout retry",
        RolloutOrder::Restart => "rollout restart",
    }
}

/// Reads what `order` does to the Rollout of `target`, for its popup.
pub(super) async fn order_read(
    target: &WriteTarget,
    order: RolloutOrder,
    session: &ClusterSession,
) -> (Option<u16>, Result<RolloutFacts, (Code, Params)>) {
    match read_order(&*session.transport, &target.object(), order).await {
        Ok(facts) => (None, Ok(facts)),
        Err(refused) => {
            let (status, code, params) = refusal(refused.into(), target, session);
            (status, Err((code, params)))
        }
    }
}

/// The answer of a confirmed order on the Rollout of `target`.
pub(super) fn order_answer(
    outcome: Result<u16, OrderRefused>,
    target: &WriteTarget,
    session: &ClusterSession,
) -> (Option<u16>, EditResult) {
    match outcome {
        Ok(status) => (Some(status), EditResult::Accepted),
        Err(mut refused) => {
            let causes = std::mem::take(&mut refused.refused.causes);
            let (status, code, params) = refusal(refused, target, session);
            (
                status,
                EditResult::Failed {
                    code,
                    params,
                    causes,
                },
            )
        }
    }
}

/// The status, the code and the parameters of `refused`, with the command and the user of
/// a 403.
fn refusal(
    refused: OrderRefused,
    target: &WriteTarget,
    session: &ClusterSession,
) -> (Option<u16>, Code, Params) {
    let OrderRefused { refused, on_status } = refused;
    let mut params = refused.params;
    if matches!(refused.code, Code::ReadForbidden | Code::WriteForbidden) {
        let verb = match refused.step {
            WriteStep::Read | WriteStep::List => "get",
            WriteStep::Write => "patch",
        };
        add_can_i(
            &mut params,
            verb,
            &target.group,
            &target.plural,
            target.namespace.as_deref(),
            session,
        );
        // `kubectl auth can-i` takes `rollouts/status` for an object named "status".
        if on_status && let Some(command) = params.get_mut(param::COMMAND) {
            command.push_str(" --subresource=status");
        }
    }
    (refused.status, refused.code, params)
}
