//! What the page "Who can talk to whom" needs, read on the `kd-io` thread ([`TalkTasks`]).
//!
//! - A read runs as a tokio task over the session transport (`kd_core::talk`); what it found
//!   goes to the engine thread as [`EngineInput::Talk`]. One at a time: a newer one, `Cancel`
//!   or the end of the session aborts it. Outside a session nothing is read and nothing is
//!   answered: the engine thread asks again once connected.
//! - Only the API server is asked: nothing goes to a Pod, and nothing between two of them.
//! - The log says that it was read, never a name.

use crossbeam_channel::Sender;
use kd_core::talk::{read, read_pods};
use tokio::task::AbortHandle;

use super::cut::Line;
use super::{ClusterSession, EngineInput};
use crate::talk::{TalkInput, TalkTask};

/// The reading in flight.
pub(super) struct TalkTasks {
    inputs: Sender<EngineInput>,
    read: Option<AbortHandle>,
}

impl TalkTasks {
    /// Nothing in flight.
    pub(super) fn new(inputs: Sender<EngineInput>) -> Self {
        TalkTasks { inputs, read: None }
    }

    /// Runs one task. `session` is the connected session, if any.
    pub(super) fn execute(&mut self, task: TalkTask, session: Option<&ClusterSession>) {
        self.cancel();
        let Some(session) = session.cloned() else {
            return;
        };
        let inputs = self.inputs.clone();
        let line = Line::of(&session);
        let running = match task {
            TalkTask::Cancel => return,
            TalkTask::Read { id, wanted, others } => tokio::spawn(async move {
                let facts = read(&line, &wanted, &others).await;
                tracing::debug!("network policies read");
                let _ = inputs.send(line.tells(EngineInput::Talk(TalkInput { id, facts })));
            }),
            TalkTask::ReadPods { id, pods } => tokio::spawn(async move {
                let facts = read_pods(&line, &pods).await;
                let _ = inputs.send(line.tells(EngineInput::Talk(TalkInput { id, facts })));
            }),
        };
        self.read = Some(running.abort_handle());
    }

    /// Aborts what is in flight (its connections close; its answer never comes).
    pub(super) fn cancel(&mut self) {
        if let Some(read) = self.read.take() {
            read.abort();
        }
    }
}

impl Drop for TalkTasks {
    fn drop(&mut self) {
        self.cancel();
    }
}
