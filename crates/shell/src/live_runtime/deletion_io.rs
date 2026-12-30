//! What keeps the object of the detail that is being deleted, on the `kd-io` thread: its read
//! ([`DeletionTasks`]), then the read and the change of one finalizer taken away
//! ([`finalizer_read`], [`removal_answer`]), which `protected_io` runs like the other writes.
//!
//! - A read runs as a tokio task over the session transport (`kd_core::deletion`); its answer
//!   goes to the engine thread as [`EngineInput::Deletion`]. One read at a time: a newer read,
//!   `Cancel` or the end of the session aborts it. Outside a session nothing is read and
//!   nothing is answered: the engine thread reads again once connected.
//! - The log has the outcome of a read, never the name of an object.

use crossbeam_channel::Sender;
use kd_api::deletion::FinalizerFacts;
use kd_api::{Code, Params};
use kd_core::confirmed::{Refused, WriteStep};
use kd_core::deletion::{ReadOutcome, read, read_finalizer};
use tokio::task::AbortHandle;

use super::protected_io::add_can_i;
use super::write_target::WriteTarget;
use super::{ClusterSession, EngineInput};
use crate::deletion::{DeletionInput, DeletionTask};
use crate::protected::EditResult;

/// The read of the detail in flight.
pub(super) struct DeletionTasks {
    inputs: Sender<EngineInput>,
    read: Option<AbortHandle>,
}

impl DeletionTasks {
    /// Nothing in flight.
    pub(super) fn new(inputs: Sender<EngineInput>) -> Self {
        DeletionTasks { inputs, read: None }
    }

    /// Runs one task. `session` is the connected session, if any.
    pub(super) fn execute(&mut self, task: DeletionTask, session: Option<&ClusterSession>) {
        self.cancel();
        let (
            Some(session),
            DeletionTask::Read {
                id,
                object,
                kind,
                kinds,
                refused,
            },
        ) = (session.cloned(), task)
        else {
            return;
        };
        let inputs = self.inputs.clone();
        let task = tokio::spawn(async move {
            let outcome = read(&*session.transport, &object, &kind, &kinds, &refused).await;
            let said = match &outcome {
                ReadOutcome::Read(_) => "read",
                ReadOutcome::Gone => "gone",
                ReadOutcome::Unread(_) => "unread",
            };
            tracing::debug!(outcome = said, "deletion read");
            let _ = inputs.send(EngineInput::Deletion(DeletionInput { id, outcome }));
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

impl Drop for DeletionTasks {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Reads what taking `finalizer` away from the object of `target` does, for its popup.
pub(super) async fn finalizer_read(
    target: &WriteTarget,
    finalizer: &str,
    session: &ClusterSession,
) -> (Option<u16>, Result<FinalizerFacts, (Code, Params)>) {
    match read_finalizer(&*session.transport, &target.object(), finalizer).await {
        Ok(facts) => (None, Ok(facts)),
        Err(refused) => {
            let (status, code, params) = refusal(refused, target, session);
            (status, Err((code, params)))
        }
    }
}

/// The answer of a confirmed removal.
pub(super) fn removal_answer(
    outcome: Result<u16, Refused>,
    target: &WriteTarget,
    session: &ClusterSession,
) -> (Option<u16>, EditResult) {
    match outcome {
        Ok(status) => (Some(status), EditResult::Accepted),
        Err(mut refused) => {
            let causes = std::mem::take(&mut refused.causes);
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

/// The status, the code and the parameters of `refused`, with the command and the user of a
/// 403.
fn refusal(
    refused: Refused,
    target: &WriteTarget,
    session: &ClusterSession,
) -> (Option<u16>, Code, Params) {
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
    }
    (refused.status, refused.code, params)
}
