//! The road of a scale-up on the `kd-io` thread: the reads of the detail ([`ScalingTasks`]).
//!
//! - A read runs as a tokio task over the session transport (`kd_core::scaling`); its answer
//!   goes to the engine thread as [`EngineInput::Scaling`]. One read at a time: a newer read,
//!   `Cancel` or the end of the session aborts it. Outside a session nothing is read and
//!   nothing is answered: the engine thread reads again once connected.
//! - The log has the outcome of a read, never the name of an object nor what one says.

use crossbeam_channel::Sender;
use kd_core::scaling::{ReadOutcome, read, read_room};
use tokio::task::AbortHandle;

use super::{ClusterSession, EngineInput};
use crate::scaling::{ScalingInput, ScalingTask};

/// The read of the detail in flight.
pub(super) struct ScalingTasks {
    inputs: Sender<EngineInput>,
    read: Option<AbortHandle>,
}

impl ScalingTasks {
    /// Nothing in flight.
    pub(super) fn new(inputs: Sender<EngineInput>) -> Self {
        ScalingTasks { inputs, read: None }
    }

    /// Runs one task. `session` is the connected session, if any.
    pub(super) fn execute(&mut self, task: ScalingTask, session: Option<&ClusterSession>) {
        self.cancel();
        let Some(session) = session.cloned() else {
            return;
        };
        let inputs = self.inputs.clone();
        let task = match task {
            ScalingTask::Cancel => return,
            ScalingTask::Read {
                id,
                start,
                kinds,
                refused,
            } => tokio::spawn(async move {
                let outcome = read(&*session.transport, &start, &kinds, &refused).await;
                let said = match &outcome {
                    ReadOutcome::Read(_) => "read",
                    ReadOutcome::Gone => "gone",
                    ReadOutcome::Unread(_) => "unread",
                };
                tracing::debug!(outcome = said, "road of a scale-up read");
                let _ = inputs.send(EngineInput::Scaling(ScalingInput::Read { id, outcome }));
            }),
            ScalingTask::Room {
                id,
                pod,
                kinds,
                refused,
            } => tokio::spawn(async move {
                let transport = &*session.transport;
                let room = read_room(transport, &pod.key, &pod.uid, &kinds, &refused).await;
                let room = Box::new(room);
                let _ = inputs.send(EngineInput::Scaling(ScalingInput::Room { id, room }));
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

impl Drop for ScalingTasks {
    fn drop(&mut self) {
        self.cancel();
    }
}
