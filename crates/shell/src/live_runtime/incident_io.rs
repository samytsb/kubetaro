//! The log of the incident report, read on the `kd-io` thread ([`IncidentTasks`]).
//!
//! - A read runs as a tokio task over the session transport (`kd_core::incident`), within
//!   [`DEADLINE`]; its lines, without what looks like a secret, go to the engine thread as
//!   [`EngineInput::Incident`]. One at a time: a newer one, `Cancel` or the end of the session
//!   aborts it. Outside a session it answers that there is none.
//! - The log of the app says that it was read, never a name nor a line.

use std::time::Duration;

use crossbeam_channel::Sender;
use kd_core::incident::read_log;
use tokio::task::AbortHandle;

use super::{ClusterSession, EngineInput};
use crate::incident_host::{IncidentInput, IncidentTask, unreachable};

/// How long the read may take: the dialog waits for it, and says so after it.
const DEADLINE: Duration = Duration::from_secs(20);

/// The read in flight.
pub(super) struct IncidentTasks {
    inputs: Sender<EngineInput>,
    read: Option<AbortHandle>,
}

impl IncidentTasks {
    /// Nothing in flight.
    pub(super) fn new(inputs: Sender<EngineInput>) -> Self {
        IncidentTasks { inputs, read: None }
    }

    /// Runs one task. `session` is the connected session, if any.
    pub(super) fn execute(&mut self, task: IncidentTask, session: Option<&ClusterSession>) {
        self.cancel();
        let IncidentTask::Read { id, request } = task else {
            return;
        };
        let inputs = self.inputs.clone();
        let Some(session) = session.cloned() else {
            let log = unreachable();
            let _ = inputs.send(EngineInput::Incident(IncidentInput { id, log }));
            return;
        };
        let running = tokio::spawn(async move {
            let read = read_log(&*session.transport, &request);
            let log = match tokio::time::timeout(DEADLINE, read).await {
                Ok(log) => log,
                Err(_) => unreachable(),
            };
            tracing::debug!("log read for an incident report");
            let _ = inputs.send(EngineInput::Incident(IncidentInput { id, log }));
        });
        self.read = Some(running.abort_handle());
    }

    /// Aborts what is in flight (its connection closes; its answer never comes).
    pub(super) fn cancel(&mut self) {
        if let Some(read) = self.read.take() {
            read.abort();
        }
    }
}

impl Drop for IncidentTasks {
    fn drop(&mut self) {
        self.cancel();
    }
}
