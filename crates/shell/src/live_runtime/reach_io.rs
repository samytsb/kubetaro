//! The way of a request to a Service, through an Ingress or an HTTPRoute, on the `kd-io` thread:
//! the read of the detail ([`ReachTasks`]).
//!
//! - A read runs as a tokio task over the session transport (`kd_core::reach`); its answer
//!   goes to the engine thread as [`EngineInput::Reach`]. One read at a time: a newer read,
//!   `Cancel` or the end of the session aborts it. Outside a session nothing is read and
//!   nothing is answered: the engine thread reads again once connected.
//! - The log has the outcome of a read, never the name of an object.

use crossbeam_channel::Sender;
use kd_core::reach::{ReadOutcome, read, read_workloads};
use tokio::task::AbortHandle;

use super::{ClusterSession, EngineInput};
use crate::reach::{ReachInput, ReachTask};

/// The read of the detail in flight.
pub(super) struct ReachTasks {
    inputs: Sender<EngineInput>,
    read: Option<AbortHandle>,
}

impl ReachTasks {
    /// Nothing in flight.
    pub(super) fn new(inputs: Sender<EngineInput>) -> Self {
        ReachTasks { inputs, read: None }
    }

    /// Runs one task. `session` is the connected session, if any.
    pub(super) fn execute(&mut self, task: ReachTask, session: Option<&ClusterSession>) {
        self.cancel();
        let Some(session) = session.cloned() else {
            return;
        };
        let inputs = self.inputs.clone();
        let task = match task {
            ReachTask::Cancel => return,
            ReachTask::Read {
                id,
                start,
                versions,
                refused,
            } => tokio::spawn(async move {
                let outcome = read(&*session.transport, &start, &versions, &refused).await;
                let said = match &outcome {
                    ReadOutcome::Read(_) => "read",
                    ReadOutcome::Gone => "gone",
                    ReadOutcome::Unread(_) => "unread",
                };
                tracing::debug!(outcome = said, "way of a request read");
                let _ = inputs.send(EngineInput::Reach(ReachInput::Read { id, outcome }));
            }),
            ReachTask::Workloads {
                id,
                namespaces,
                refused,
            } => tokio::spawn(async move {
                let workloads = read_workloads(&*session.transport, &namespaces, &refused).await;
                let _ = inputs.send(EngineInput::Reach(ReachInput::Workloads { id, workloads }));
            }),
        };
        self.read = Some(task.abort_handle());
    }

    /// Aborts the read in flight (its connection closes; its answer never comes).
    pub(super) fn cancel(&mut self) {
        if let Some(task) = self.read.take() {
            task.abort();
        }
    }
}

impl Drop for ReachTasks {
    fn drop(&mut self) {
        self.cancel();
    }
}
