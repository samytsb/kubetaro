//! The reading of the volumes on the `kd-io` thread ([`VolumeUsageTasks`]).
//!
//! - It runs as a tokio task over the session transport (`kd_core::usage_history::read_volumes`);
//!   its answer goes to the engine thread as [`EngineInput::VolumeUsage`]. One at a time: a newer
//!   one, `Cancel` or the end of the session aborts it. Outside a session nothing is read and
//!   nothing is answered: the engine thread asks again once connected.
//! - A 403 gets the `kubectl auth can-i` command of the request refused, and the user.
//! - The log has the outcome, never a query, a name or a number that was used.

use crossbeam_channel::Sender;
use kd_core::usage_history::read_volumes;
use tokio::task::AbortHandle;

use super::usage_history_io::refusal;
use super::{ClusterSession, EngineInput};
use crate::clock::system_now;
use crate::volume_usage::{VolumeUsageInput, VolumeUsageTask};

/// The reading in flight.
pub(super) struct VolumeUsageTasks {
    inputs: Sender<EngineInput>,
    read: Option<AbortHandle>,
}

impl VolumeUsageTasks {
    /// Nothing in flight.
    pub(super) fn new(inputs: Sender<EngineInput>) -> Self {
        VolumeUsageTasks { inputs, read: None }
    }

    /// Runs one task. `session` is the connected session, if any.
    pub(super) fn execute(&mut self, task: VolumeUsageTask, session: Option<&ClusterSession>) {
        self.cancel();
        let VolumeUsageTask::Read {
            id,
            target,
            namespaces,
        } = task
        else {
            return;
        };
        let Some(session) = session.cloned() else {
            return;
        };
        let inputs = self.inputs.clone();
        let running = tokio::spawn(async move {
            let read = read_volumes(&*session.transport, &target, &namespaces, system_now());
            let result = read
                .await
                .map_err(|refused| refusal(refused, Some(&target), &session));
            match &result {
                Ok(volumes) => tracing::debug!(count = volumes.measured.len(), "volumes read"),
                Err((code, _)) => tracing::debug!(code = code.as_str(), "volumes read"),
            }
            let _ = inputs.send(EngineInput::VolumeUsage(VolumeUsageInput { id, result }));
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

impl Drop for VolumeUsageTasks {
    fn drop(&mut self) {
        self.cancel();
    }
}
