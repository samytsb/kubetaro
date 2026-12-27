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

use super::cut::Line;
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
        let line = Line::of(&session);
        match task {
            UpgradeTask::Cancel => {}
            UpgradeTask::Read { id } => {
                let (of_session, reads) = (session.clone(), line.clone());
                self.spawn(id, &line, async move {
                    let reading = read(&reads).await;
                    tracing::debug!(missing = reading.missing.len(), "read for an upgrade");
                    let gaps = reading
                        .missing
                        .iter()
                        .map(|missing| gap(missing, &session.context, session.user.as_deref()))
                        .collect();
                    UpgradePart::Cluster(Box::new(reading), gaps)
                });
                let line = line.part();
                let (session, reads) = (of_session, line.clone());
                self.spawn(id, &line, async move {
                    let calls = read_calls(&reads).await;
                    UpgradePart::Calls(calls.map_err(|why| {
                        let missing = Missing::of(UpgradeRead::Calls, why);
                        gap(&missing, &session.context, session.user.as_deref())
                    }))
                });
            }
            UpgradeTask::Manifests { id, releases } => {
                let reads = line.clone();
                self.spawn(id, &line, async move {
                    let manifests = read_manifests(&reads, releases).await;
                    tracing::debug!(count = manifests.len(), "manifests read for an upgrade");
                    UpgradePart::Manifests(manifests)
                });
            }
        }
    }

    /// Reads one part over `line` and sends it.
    fn spawn(
        &mut self,
        id: u64,
        line: &Line,
        read: impl Future<Output = UpgradePart> + Send + 'static,
    ) {
        let (inputs, line) = (self.inputs.clone(), line.clone());
        let running = tokio::spawn(async move {
            let part = read.await;
            let _ = inputs.send(line.tells(EngineInput::Upgrade(UpgradeInput { id, part })));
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use kd_core::live::TransportError;
    use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};

    use super::*;

    /// Whether the network cut the cluster, then the counter, of a reading of `server`.
    async fn cut_parts(server: &FakeApiServer) -> (bool, bool) {
        let (inputs, told) = crossbeam_channel::unbounded();
        let mut tasks = UpgradeTasks::new(inputs);
        let session = ClusterSession {
            transport: Arc::new(server.clone()),
            context: "dev".to_string(),
            user: None,
        };
        tasks.execute(UpgradeTask::Read { id: 1 }, Some(&session));
        while tasks.running.iter().any(|own| !own.is_finished()) {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        let (mut cluster, mut calls) = (None, None);
        for input in told.try_iter() {
            let (input, cut) = match input {
                EngineInput::Cut(input) => (*input, true),
                input => (input, false),
            };
            match input {
                EngineInput::Upgrade(UpgradeInput {
                    part: UpgradePart::Cluster(..),
                    ..
                }) => cluster = Some(cut),
                EngineInput::Upgrade(UpgradeInput {
                    part: UpgradePart::Calls(_),
                    ..
                }) => calls = Some(cut),
                _ => panic!("another input"),
            }
        }
        (
            cluster.expect("the cluster answers"),
            calls.expect("the counter answers"),
        )
    }

    #[tokio::test]
    async fn the_network_cuts_the_counter_and_the_cluster_one_by_one() {
        // The other part ends after the one that is cut.
        for (lost, slow, cut) in [
            ("/version", "/metrics", (true, false)),
            ("/metrics", "/version", (false, true)),
        ] {
            let server = FakeApiServer::new();
            let error = TransportError::Unreachable {
                server: "https://cluster.test".to_string(),
                reason: "no route".to_string(),
            };
            server.always(RouteMatch::get(lost), FakeResponse::fail(error));
            let later = FakeResponse::status(403).delay(Duration::from_millis(20));
            server.always(RouteMatch::get(slow), later);
            assert_eq!(cut_parts(&server).await, cut, "{lost}");
        }
    }
}
