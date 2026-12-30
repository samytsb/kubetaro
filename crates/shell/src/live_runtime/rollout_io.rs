//! The versions of a Deployment on the `kd-io` thread: the read of the detail
//! ([`RolloutTasks`]), and what the popup and the confirmed rollback of
//! `super::protected_io` need ([`rollback_read`], [`rollback_answer`]).
//!
//! - A read of the detail runs as a tokio task over the session transport
//!   (`kd_core::rollout::read_history`); its answer goes to the engine thread as
//!   [`EngineInput::Rollout`]. One read at a time: a newer read, `Cancel` or the end of the
//!   session aborts it. Outside a session nothing is read and nothing is answered: the
//!   engine thread reads again once connected.
//! - A 403 gets the `kubectl auth can-i` command of the request refused (`get` or `patch`
//!   of the Deployment, `list` of the ReplicaSets) and the user.
//! - The log has the outcome of a read of the detail, never an image or a value of the
//!   template.

use crossbeam_channel::Sender;
use kd_api::rollout::RollbackFacts;
use kd_api::{Code, Params};
use kd_core::confirmed::{Refused, WriteStep};
use kd_core::rollout::{read_history, read_rollback};
use tokio::task::AbortHandle;

use super::cut::Line;
use super::protected_io::add_can_i;
use super::write_target::WriteTarget;
use super::{ClusterSession, EngineInput};
use crate::protected::EditResult;
use crate::rollout::{RolloutInput, RolloutTask};

/// The read of the detail in flight.
pub(super) struct RolloutTasks {
    inputs: Sender<EngineInput>,
    read: Option<AbortHandle>,
}

impl RolloutTasks {
    /// Nothing in flight.
    pub(super) fn new(inputs: Sender<EngineInput>) -> Self {
        RolloutTasks { inputs, read: None }
    }

    /// Runs one task. `session` is the connected session, if any.
    pub(super) fn execute(&mut self, task: RolloutTask, session: Option<&ClusterSession>) {
        self.cancel();
        let (RolloutTask::Read { id, deployment }, Some(session)) = (task, session.cloned()) else {
            return;
        };
        let inputs = self.inputs.clone();
        let task = tokio::spawn(async move {
            let line = Line::of(&session);
            let result = read_history(&line, &deployment).await.map_err(|refused| {
                let namespace = deployment.namespace.as_deref();
                let (_, code, params) = refusal(refused, namespace, &session);
                (code, params)
            });
            tracing::debug!(
                versions = ?result.as_ref().ok().map(|history| history.revisions.len()),
                code = %result.as_ref().map_or_else(|(code, _)| code.as_str(), |_| "ok"),
                "rollout history read"
            );
            let _ = inputs.send(line.tells(EngineInput::Rollout(RolloutInput { id, result })));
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

impl Drop for RolloutTasks {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Reads what a rollback of `target` to `revision` does, for its popup.
pub(super) async fn rollback_read(
    target: &WriteTarget,
    revision: Option<u64>,
    session: &ClusterSession,
) -> (Option<u16>, Result<RollbackFacts, (Code, Params)>) {
    match read_rollback(&*session.transport, &target.object(), revision).await {
        Ok(facts) => (None, Ok(facts)),
        Err(refused) => {
            let (status, code, params) = refusal(refused, target.namespace.as_deref(), session);
            (status, Err((code, params)))
        }
    }
}

/// The answer of a confirmed rollback of `target`.
pub(super) fn rollback_answer(
    outcome: Result<u16, Refused>,
    target: &WriteTarget,
    session: &ClusterSession,
) -> (Option<u16>, EditResult) {
    match outcome {
        Ok(status) => (Some(status), EditResult::Accepted),
        Err(mut refused) => {
            let causes = std::mem::take(&mut refused.causes);
            let (status, code, params) = refusal(refused, target.namespace.as_deref(), session);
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
    refused: Refused,
    namespace: Option<&str>,
    session: &ClusterSession,
) -> (Option<u16>, Code, Params) {
    let mut params = refused.params;
    if matches!(refused.code, Code::ReadForbidden | Code::WriteForbidden) {
        let (verb, plural) = match refused.step {
            WriteStep::Read => ("get", "deployments"),
            WriteStep::List => ("list", "replicasets"),
            WriteStep::Write => ("patch", "deployments"),
        };
        add_can_i(&mut params, verb, "apps", plural, namespace, session);
    }
    (refused.status, refused.code, params)
}
