//! The reads of the page of the upgrade on the `kd-io` thread ([`UpgradeTasks`]).
//!
//! - They run as tokio tasks over the session transport (`kd_core::upgrade`): the cluster, the
//!   counter of the deprecated APIs beside it, and the manifests of the Helm releases when the
//!   user asks. What each read goes to the engine thread as [`EngineInput::Upgrade`]. A newer
//!   reading, `Cancel` or the end of the session aborts them all. Outside a session nothing is
//!   read and nothing is answered: the engine thread asks again once connected.
//! - A 403 gets the `kubectl auth can-i` command of what was refused, and the user.
//! - The log has numbers only, never a name.

use crossbeam_channel::Sender;
use kd_api::upgrade::UpgradeRead;
use kd_core::upgrade::{Missing, gap, read, read_calls, read_manifests};
use tokio::task::AbortHandle;

use super::{ClusterSession, EngineInput};
use crate::upgrade::{UpgradeInput, UpgradePart, UpgradeTask};

/// The reads in flight.
pub(super) struct UpgradeTasks {
    inputs: Sender<EngineInput>,
    running: Vec<AbortHandle>,
}

impl UpgradeTasks {
    /// Nothing in flight.
    pub(super) fn new(inputs: Sender<EngineInput>) -> Self {
        UpgradeTasks {
            inputs,
            running: Vec::new(),
        }
    }

    /// Runs one task. `session` is the connected session, if any.
    pub(super) fn execute(&mut self, task: UpgradeTask, session: Option<&ClusterSession>) {
        // The manifests are read beside the counter, which may still be running.
        if !matches!(task, UpgradeTask::Manifests { .. }) {
            self.cancel();
        }
        let Some(session) = session.cloned() else {
            return;
        };
        match task {
            UpgradeTask::Cancel => {}
            UpgradeTask::Read { id } => {
                let of_session = session.clone();
                self.spawn(id, async move {
                    let reading = read(&*session.transport).await;
                    tracing::debug!(missing = reading.missing.len(), "read for an upgrade");
                    let gaps = reading
                        .missing
                        .iter()
                        .map(|missing| gap(missing, &session.context, session.user.as_deref()))
                        .collect();
                    UpgradePart::Cluster(Box::new(reading), gaps)
                });
                let session = of_session;
                self.spawn(id, async move {
                    let calls = read_calls(&*session.transport).await;
                    UpgradePart::Calls(calls.map_err(|why| {
                        let missing = Missing {
                            read: UpgradeRead::Calls,
                            why,
                        };
                        gap(&missing, &session.context, session.user.as_deref())
                    }))
                });
            }
            UpgradeTask::Manifests { id, releases } => self.spawn(id, async move {
                let manifests = read_manifests(&*session.transport, releases).await;
                tracing::debug!(count = manifests.len(), "manifests read for an upgrade");
                UpgradePart::Manifests(manifests)
            }),
        }
    }

    /// Reads one part and sends it.
    fn spawn(&mut self, id: u64, read: impl Future<Output = UpgradePart> + Send + 'static) {
        let inputs = self.inputs.clone();
        let running = tokio::spawn(async move {
            let part = read.await;
            let _ = inputs.send(EngineInput::Upgrade(UpgradeInput { id, part }));
        });
        self.running.retain(|own| !own.is_finished());
        self.running.push(running.abort_handle());
    }

    /// Aborts what is in flight (its connections close; its answers never come).
    pub(super) fn cancel(&mut self) {
        for running in self.running.drain(..) {
            running.abort();
        }
    }
}

impl Drop for UpgradeTasks {
    fn drop(&mut self) {
        self.cancel();
    }
}
