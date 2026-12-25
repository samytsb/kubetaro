//! The shells of the panel on the `kd-io` thread: one connection and one task each.
//!
//! A shell needs a connected session to open, and none to go on: it has its own connection,
//! so the watches may reconnect meanwhile. The keys, the output and the end go through
//! [`Sessions`]; nothing is sent to the engine thread.

use std::sync::Arc;
use std::time::Duration;

use kd_api::ObjectKey;
use kd_core::exec_stream::{ExecRequest, ExecStream, Input};
use tokio::sync::mpsc;
use tokio::task::JoinSet;

use super::ClusterSession;
use super::debug_io::Lifelines;
use crate::shell_sessions::Sessions;

/// How long the shells have to say goodbye to the cluster when the host stops.
const GOODBYE: Duration = Duration::from_millis(400);

/// The tasks of the shells.
pub(super) struct ShellTasks {
    pub(super) sessions: Arc<Sessions>,
    pub(super) tasks: JoinSet<()>,
    /// What keeps the debug containers alive.
    pub(super) lifelines: Lifelines,
}

impl ShellTasks {
    /// No shell.
    pub(super) fn new(sessions: Arc<Sessions>) -> ShellTasks {
        ShellTasks {
            sessions,
            tasks: JoinSet::new(),
            lifelines: Lifelines::default(),
        }
    }

    /// Opens a confirmed shell. Its tab is there at once, whatever comes next.
    pub(super) fn open(
        &mut self,
        session: &ClusterSession,
        pod: ObjectKey,
        container: String,
        program: String,
    ) {
        while self.tasks.try_join_next().is_some() {}
        let request = ExecRequest {
            namespace: pod.namespace.clone().unwrap_or_default(),
            pod: pod.name.clone(),
            container: container.clone(),
            program: program.clone(),
        };
        let mut opened = self
            .sessions
            .add(&session.context, pod, container, program, None);
        let sessions = Arc::clone(&self.sessions);
        let transport = Arc::clone(&session.transport);
        self.tasks.spawn(async move {
            let id = opened.id;
            // Its tab closed before the cluster answered: `None`.
            let stream = tokio::select! {
                stream = ExecStream::open(&*transport, &request) => stream,
                () = closed(&mut opened.input) => return,
            };
            let stream = match stream {
                Ok(stream) => stream,
                Err(end) => {
                    sessions.ended(id, end);
                    return;
                }
            };
            sessions.opened(id);
            let output = |bytes: &[u8]| sessions.wrote(id, bytes);
            if let Some(end) = stream.run(opened.size, &mut opened.input, output).await {
                sessions.ended(id, end);
            }
        });
    }

    /// The host stops: every shell is closed, and has a moment to say so to the cluster.
    pub(super) async fn shutdown(&mut self) {
        self.sessions.close_all();
        let goodbye = async { while self.tasks.join_next().await.is_some() {} };
        let _ = tokio::time::timeout(GOODBYE, goodbye).await;
    }
}

/// Waits until the tab of a shell that is still opening is closed. What is typed meanwhile
/// is dropped: nothing runs yet to read it, and a program that starts later must not get
/// keys meant for nothing.
pub(super) async fn closed(input: &mut mpsc::UnboundedReceiver<Input>) {
    while input.recv().await.is_some() {}
}
