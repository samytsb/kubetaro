//! The files of the containers on the `kd-io` thread: one connection and one task for each
//! folder read and each copy.
//!
//! They need a connected session to start, and none to go on. Everything goes through
//! [`Copies`]; nothing is sent to the engine thread.

use std::sync::Arc;

use kd_api::ObjectKey;
use kd_api::pod_files::FilesEnd;
use kd_core::pod_files::{self, Place, Progress, Told};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;

use super::ClusterSession;
use crate::file_copies::{Copies, FilesTask, log_start};

/// What the service needs.
pub(crate) struct FilesService {
    pub(crate) copies: Arc<Copies>,
    pub(crate) tasks: mpsc::UnboundedReceiver<(u64, FilesTask)>,
}

/// Answers the tasks until the host stops. `session`: the connected one, while it runs.
pub(super) async fn serve(
    mut service: FilesService,
    session: watch::Receiver<Option<ClusterSession>>,
) {
    let mut running = JoinSet::new();
    while let Some((number, task)) = service.tasks.recv().await {
        while running.try_join_next().is_some() {}
        if !service.copies.wants(number) {
            continue;
        }
        let copies = Arc::clone(&service.copies);
        let Some(session) = session.borrow().clone() else {
            match task {
                FilesTask::List(_) => copies.listed(number, Err(FilesEnd::Offline)),
                _ => copies.ended(number, Err(FilesEnd::Offline)),
            }
            continue;
        };
        let told: Told = {
            let copies = Arc::clone(&copies);
            Arc::new(move |progress: Progress| copies.moved(number, progress))
        };
        let heard = Arc::downgrade(&told);
        let handle = running.spawn(run(copies, session, number, task, told));
        service.copies.runs_as(number, handle, &heard);
    }
}

async fn run(
    copies: Arc<Copies>,
    session: ClusterSession,
    number: u64,
    task: FilesTask,
    told: Told,
) {
    let transport = &*session.transport;
    match task {
        FilesTask::List(view) => {
            let place = place(&view.pod, &view.container);
            let folder = pod_files::list(transport, &place, &view.path).await;
            copies.listed(number, folder);
        }
        FilesTask::Download { copy, into } => {
            log_start(&session.context, &copy);
            let place = place(&copy.pod, &copy.container);
            let done =
                pod_files::download(transport, &place, &copy.path, copy.kind, into, told).await;
            copies.ended(number, done);
        }
        FilesTask::Send { copy, facts } => {
            log_start(&session.context, &copy);
            let place = place(&copy.pod, &copy.container);
            let done = pod_files::send(transport, &place, &facts, told).await;
            copies.ended(number, done);
        }
    }
}

fn place(pod: &ObjectKey, container: &str) -> Place {
    Place {
        namespace: pod.namespace.clone().unwrap_or_default(),
        pod: pod.name.clone(),
        container: container.to_string(),
    }
}
