//! The readings of the volumes on the `kd-io` thread ([`VolumeUsageTasks`]): those of the claims
//! that show, and those nearly full, for the issue list.
//!
//! - Each runs as a tokio task over the session transport (`kd_core::usage_history`); its answer
//!   goes to the engine thread as [`EngineInput::VolumeUsage`] or [`EngineInput::VolumeWatch`]. One
//!   of each at a time: a newer one, `Cancel` or the end of the session aborts it. Outside a session
//!   nothing is read and nothing is answered: the engine thread asks again once connected.
//! - A 403 gets the `kubectl auth can-i` command of the request refused, and the user.
//! - The log has the outcome, never a query, a name or a number that was used.

use crossbeam_channel::Sender;
use kd_core::usage_history::{read_full_volumes, read_volumes};
use tokio::task::AbortHandle;

use super::usage_history_io::refusal;
use super::{ClusterSession, EngineInput};
use crate::clock::system_now;
use crate::volume_usage::{VolumeUsageInput, VolumeUsageTask};
use crate::volume_watch::{VolumeWatchInput, VolumeWatchTask};

/// The readings in flight.
pub(super) struct VolumeUsageTasks {
    inputs: Sender<EngineInput>,
    read: Option<AbortHandle>,
    watch: Option<AbortHandle>,
}

impl VolumeUsageTasks {
    /// Nothing in flight.
    pub(super) fn new(inputs: Sender<EngineInput>) -> Self {
        VolumeUsageTasks {
            inputs,
            read: None,
            watch: None,
        }
    }

    /// Reads the volumes of the claims that show. `session` is the connected session, if any.
    pub(super) fn execute(&mut self, task: VolumeUsageTask, session: Option<&ClusterSession>) {
        abort(&mut self.read);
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

    /// Reads the volumes nearly full.
    pub(super) fn watch(&mut self, task: VolumeWatchTask, session: Option<&ClusterSession>) {
        abort(&mut self.watch);
        let VolumeWatchTask::Read { id, target } = task else {
            return;
        };
        let Some(session) = session.cloned() else {
            return;
        };
        let inputs = self.inputs.clone();
        let running = tokio::spawn(async move {
            let read = read_full_volumes(&*session.transport, &target, system_now());
            let result = read
                .await
                .map_err(|refused| refusal(refused, Some(&target), &session));
            match &result {
                Ok(volumes) => tracing::debug!(count = volumes.len(), "full volumes read"),
                Err((code, _)) => tracing::debug!(code = code.as_str(), "full volumes read"),
            }
            let _ = inputs.send(EngineInput::VolumeWatch(VolumeWatchInput { id, result }));
        });
        self.watch = Some(running.abort_handle());
    }

    /// Aborts what is in flight (its connection closes; its answer never comes).
    pub(super) fn end_session(&mut self) {
        abort(&mut self.read);
        abort(&mut self.watch);
    }
}

fn abort(task: &mut Option<AbortHandle>) {
    if let Some(task) = task.take() {
        task.abort();
    }
}

impl Drop for VolumeUsageTasks {
    fn drop(&mut self) {
        self.end_session();
    }
}
