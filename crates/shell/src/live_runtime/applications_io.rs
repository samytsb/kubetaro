//! The reads of the Argo CD Applications that moved, on the `kd-io` thread, for the page
//! "What changed" ([`kd_core::changes`]).
//!
//! After a reading of all the Applications, the engine thread names those whose sync or
//! revision is not the one of the reading before, ten at most. Each is read once, one after
//! the other, with the pace of the periodic readings ([`read_application`]), and goes back
//! as [`EngineInput::Application`]. While a batch is read another one is not started: what
//! still has to be read is named again after the next reading. The end of the session stops
//! the batch.

use std::sync::Arc;

use crossbeam_channel::Sender;
use kd_api::ObjectKey;
use kd_core::changes::read_application;
use kd_core::watch::ListScheduler;
use tokio::task::JoinHandle;

use super::{ClusterSession, EngineInput};

/// The batch in flight.
pub(super) struct ApplicationReads {
    inputs: Sender<EngineInput>,
    batch: Option<JoinHandle<()>>,
}

impl ApplicationReads {
    /// Nothing in flight.
    pub(super) fn new(inputs: Sender<EngineInput>) -> Self {
        ApplicationReads {
            inputs,
            batch: None,
        }
    }

    /// Reads `keys` in the connected session, if any.
    pub(super) fn read(
        &mut self,
        keys: Vec<ObjectKey>,
        session: Option<&ClusterSession>,
        scheduler: Arc<ListScheduler>,
    ) {
        let busy = self
            .batch
            .as_ref()
            .is_some_and(|batch| !batch.is_finished());
        let Some(session) = session.filter(|_| !busy).cloned() else {
            return;
        };
        let inputs = self.inputs.clone();
        self.batch = Some(tokio::spawn(async move {
            for key in keys {
                let result = read_application(&*session.transport, &scheduler, &key).await;
                if let Err(code) = &result {
                    tracing::debug!(code = code.as_str(), "Application not read");
                }
                let _ = inputs.send(EngineInput::Application { key, result });
            }
        }));
    }

    /// Stops the batch in flight.
    pub(super) fn cancel(&mut self) {
        if let Some(batch) = self.batch.take() {
            batch.abort();
        }
    }
}

impl Drop for ApplicationReads {
    fn drop(&mut self) {
        self.cancel();
    }
}
