//! The reads of the page that compares two sides, on the `kd-io` thread ([`CompareTasks`]).
//!
//! - One task at a time, as a tokio task: `Cancel`, a newer task or the end of the session
//!   aborts it. Outside a session nothing is done and nothing is answered: the engine thread
//!   asks again once connected.
//! - Two namespaces of the open cluster are read over the session transport.
//! - **Another cluster gets a connection of its own** ([`second_cluster`](super::second_cluster)),
//!   which nothing else uses. It is dropped, and so closed, before the answer goes to the engine
//!   thread. The session of the open cluster is never touched.
//! - A 403 gets the `kubectl auth can-i` command of what was refused, and the user of its side.
//! - The log has numbers only, never a name.

use std::sync::Arc;

use crossbeam_channel::Sender;
use kd_api::compare::{ComparedPlace, GapWhy};
use kd_core::compare::{Marks, Place, SideRead, absent, compare, read_side};
use kd_core::live::ApiTransport;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use tokio::task::AbortHandle;

use super::second_cluster::{SecondCluster, connect, look_up};
use super::watches::{EsoApi, discover_eso};
use super::{ClusterSession, EngineInput};
use crate::compare::{CompareInput, ComparePart, CompareTask};

/// The task in flight.
pub(super) struct CompareTasks {
    inputs: Sender<EngineInput>,
    running: Option<AbortHandle>,
    /// The approvals of the user, for the task that waits for one.
    approved: Option<UnboundedSender<String>>,
}

impl CompareTasks {
    /// Nothing in flight.
    pub(super) fn new(inputs: Sender<EngineInput>) -> Self {
        CompareTasks {
            inputs,
            running: None,
            approved: None,
        }
    }

    /// Runs one task. `session` is the connected session, if any, and `second` makes what
    /// another cluster needs.
    pub(super) fn execute(
        &mut self,
        task: CompareTask,
        session: Option<&ClusterSession>,
        second: impl FnOnce() -> Option<SecondCluster>,
    ) {
        if let CompareTask::Approve { fingerprint } = task {
            if let Some(approved) = &self.approved {
                let _ = approved.send(fingerprint);
            }
            return;
        }
        self.cancel();
        let Some(session) = session.cloned() else {
            return;
        };
        match task {
            CompareTask::Approve { .. } | CompareTask::Cancel => {}
            CompareTask::LookUp { id, context } => {
                let Some(second) = second() else { return };
                self.spawn(id, move |_| async move {
                    match look_up(&second, &context) {
                        Ok(access) => ComparePart::Access(access),
                        Err(failure) => ComparePart::Failed(failure),
                    }
                });
            }
            CompareTask::Read { id, left, right } => match right.context.clone() {
                None => self.spawn(id, move |_| read_one_cluster(session, left, right)),
                Some(context) => {
                    let Some(second) = second() else { return };
                    let (approved, answers) = unbounded_channel();
                    self.approved = Some(approved);
                    self.spawn(id, move |tell| async move {
                        let other = match connect(&second, &context, answers, &tell).await {
                            Ok(other) => other,
                            Err(failure) => return ComparePart::Failed(failure),
                        };
                        tell(ComparePart::Reading);
                        read_two_clusters(session, left, other, right).await
                    });
                }
            },
        }
    }

    /// Runs `work`, which can tell its steps, and sends what it gives.
    fn spawn<F>(&mut self, id: u64, work: impl FnOnce(Tell) -> F)
    where
        F: Future<Output = ComparePart> + Send + 'static,
    {
        let inputs = self.inputs.clone();
        let tell: Tell = Arc::new(move |part| {
            let _ = inputs.send(EngineInput::Compare(CompareInput { id, part }));
        });
        let work = work(Arc::clone(&tell));
        let running = tokio::spawn(async move { tell(work.await) });
        self.running = Some(running.abort_handle());
    }

    /// Aborts what is in flight: its plugin is killed, its connections close, its answer never
    /// comes.
    pub(super) fn cancel(&mut self) {
        self.approved = None;
        if let Some(running) = self.running.take() {
            running.abort();
        }
    }
}

impl Drop for CompareTasks {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Says a step of a task to the engine thread.
pub(super) type Tell = Arc<dyn Fn(ComparePart) + Send + Sync>;

/// The version of the ExternalSecrets of a cluster, if it has them. One that could not be asked
/// is tried; one the app does not read is not an absence.
pub(super) async fn store_version(transport: &dyn ApiTransport) -> Result<Option<String>, GapWhy> {
    match discover_eso(transport).await {
        EsoApi::Served { version } => Ok(Some(version)),
        EsoApi::Unknown => Ok(Some("v1".to_string())),
        EsoApi::Absent => Ok(None),
        EsoApi::Unsupported { .. } => Err(GapWhy::Failed),
    }
}

/// `version`, for [`read_side`].
pub(super) fn of(version: &Result<Option<String>, GapWhy>) -> Result<Option<&str>, GapWhy> {
    version.as_ref().map(Option::as_deref).map_err(|why| *why)
}

async fn read_one_cluster(
    session: ClusterSession,
    left: String,
    right: ComparedPlace,
) -> ComparePart {
    let marks = Marks::default();
    let transport = &*session.transport;
    let version = store_version(transport).await;
    let (a, b) = tokio::join!(
        read_side(transport, &left, of(&version), &marks),
        read_side(transport, &right.namespace, of(&version), &marks),
    );
    done(
        (place(&session, left), a),
        (place(&session, right.namespace), b),
    )
}

/// Reads the open cluster and `other`, whose connection ends with this function.
async fn read_two_clusters(
    session: ClusterSession,
    left: String,
    other: ClusterSession,
    right: ComparedPlace,
) -> ComparePart {
    let marks = Marks::default();
    let (a, b) = tokio::join!(
        read_cluster(&session, &left, &marks),
        read_cluster(&other, &right.namespace, &marks),
    );
    let there = place(&other, right.namespace);
    // Closed before anybody is told that it is.
    drop(other);
    done((place(&session, left), a), (there, b))
}

async fn read_cluster(session: &ClusterSession, namespace: &str, marks: &Marks) -> SideRead {
    let transport = &*session.transport;
    let version = store_version(transport).await;
    read_side(transport, namespace, of(&version), marks).await
}

fn place(session: &ClusterSession, namespace: String) -> Place {
    Place {
        context: session.context.clone(),
        namespace,
        user: session.user.clone(),
    }
}

fn done(left: (Place, SideRead), right: (Place, SideRead)) -> ComparePart {
    let absent = absent(&left.1, &right.1);
    let answer = compare(left, right);
    tracing::debug!(
        differ = answer.differ_total,
        lone = answer.lone_total,
        gaps = answer.gaps.len(),
        "two sides compared"
    );
    ComparePart::Done {
        absent,
        answer: Box::new(answer),
    }
}
