//! The shells of the panel, between three threads: the UI draws them and types in them,
//! the engine thread lets them open (`crate::protected`), the I/O thread carries their
//! bytes (`crate::live_runtime`). Private: it holds the terminals of kd-core. The UI has
//! [`crate::pod_shell::PodShells`].
//!
//! The bytes never pass through the commands, the events or the views of the host: those
//! are counted, and some are written somewhere. Here they go from the connection to the
//! terminal, and from the keys to the connection, and nowhere else.
//!
//! One log line when a shell opens and one when it ends: the context, the Pod, the
//! container, the program and why it ended. Never a byte of it, nor its size.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use kd_api::ObjectKey;
use kd_api::debug_shell::{DebugShell, DebugStep};
use kd_api::pod_shell::{
    ShellEnd, ShellId, ShellState, ShellSummary, TerminalPoint, TerminalSize, TerminalView,
};
use kd_api::text::log_safe;
use kd_core::exec_stream::Input;
use kd_core::terminal::Terminal;
use tokio::sync::mpsc;

use crate::host::Waker;

/// The next number of a shell: never given twice, whatever the context.
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// One shell.
struct Session {
    summary: ShellSummary,
    /// The context, for the log.
    context: String,
    terminal: Terminal,
    /// Where the keys go, while the shell runs. Dropped, it closes the shell.
    input: Option<mpsc::UnboundedSender<Input>>,
}

#[derive(Default)]
struct State {
    /// In the order they were opened: the order of the tabs.
    sessions: Vec<Session>,
    /// The size of the panel: every shell has it, on screen or not.
    size: TerminalSize,
    /// Told when a terminal changed.
    screen: Option<Waker>,
}

/// The shells of one host.
#[derive(Default)]
pub(crate) struct Sessions {
    state: Mutex<State>,
    /// Told when a shell opens, ends or goes.
    list: Option<Waker>,
}

/// What the I/O thread needs to run a shell that was just added.
pub(crate) struct Opened {
    /// Its number.
    pub(crate) id: ShellId,
    /// The size of its terminal.
    pub(crate) size: TerminalSize,
    /// The keys.
    pub(crate) input: mpsc::UnboundedReceiver<Input>,
}

#[cfg(any(test, feature = "testkit"))]
impl Opened {
    /// What was typed since the last call.
    pub(crate) fn typed(&mut self) -> Vec<u8> {
        let mut typed = Vec::new();
        while let Ok(input) = self.input.try_recv() {
            if let Input::Bytes(bytes) = input {
                typed.extend(bytes);
            }
        }
        typed
    }
}

impl Sessions {
    /// No shell yet; `list` is called when one opens, ends or goes.
    pub(crate) fn new(list: Option<Waker>) -> Sessions {
        Sessions {
            state: Mutex::default(),
            list,
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn tell_list(&self) {
        if let Some(waker) = &self.list {
            waker();
        }
    }

    /// Runs `change` on the shell `id`, then tells who draws it.
    fn with_session<R>(&self, id: ShellId, change: impl FnOnce(&mut Session) -> R) -> Option<R> {
        let (changed, waker) = {
            let mut state = self.lock();
            let session = state
                .sessions
                .iter_mut()
                .find(|session| session.summary.id == id)?;
            (change(session), state.screen.clone())
        };
        if let Some(waker) = waker {
            waker();
        }
        Some(changed)
    }

    /// Calls `waker` each time a terminal changes.
    pub(crate) fn watch_screen(&self, waker: Waker) {
        self.lock().screen = Some(waker);
    }

    /// Adds a shell, its connection still to be made.
    pub(crate) fn add(
        &self,
        context: &str,
        pod: ObjectKey,
        container: String,
        program: String,
        debug: Option<DebugShell>,
    ) -> Opened {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let (sender, input) = mpsc::unbounded_channel();
        let beside = debug
            .as_ref()
            .map(|debug| log_safe(&debug.target).to_string());
        tracing::info!(
            id,
            context = %log_safe(context),
            namespace = %log_safe(pod.namespace.as_deref().unwrap_or_default()),
            pod = %log_safe(&pod.name),
            container = %log_safe(&container),
            program = %log_safe(&program),
            beside = beside.as_deref(),
            "shell opening in the app"
        );
        let size = {
            let mut state = self.lock();
            let size = state.size;
            state.sessions.push(Session {
                summary: ShellSummary {
                    id,
                    pod,
                    container,
                    program,
                    debug,
                    state: ShellState::Connecting,
                },
                context: context.to_string(),
                terminal: Terminal::new(size),
                input: Some(sender),
            });
            size
        };
        self.tell_list();
        Opened { id, size, input }
    }

    /// The debug container of the shell `id` is at `step`; `None`: it runs, and the app
    /// connects.
    pub(crate) fn starting(&self, id: ShellId, step: Option<DebugStep>) {
        self.with_session(id, |session| {
            session.summary.state = step.map_or(ShellState::Connecting, ShellState::Starting);
        });
        self.tell_list();
    }

    /// The program of the shell `id` runs.
    pub(crate) fn opened(&self, id: ShellId) {
        self.with_session(id, |session| session.summary.state = ShellState::Open);
        self.tell_list();
    }

    /// The program of the shell `id` wrote `bytes`.
    pub(crate) fn wrote(&self, id: ShellId, bytes: &[u8]) {
        self.with_session(id, |session| {
            let answer = session.terminal.write(bytes);
            if !answer.is_empty() {
                session.type_bytes(answer);
            }
        });
    }

    /// The shell `id` ended.
    pub(crate) fn ended(&self, id: ShellId, end: ShellEnd) {
        self.with_session(id, |session| {
            session.log_end(end_name(&end));
            session.input = None;
            session.summary.state = ShellState::Ended(end);
        });
        self.tell_list();
    }

    /// Every shell, in the order they were opened.
    pub(crate) fn list(&self) -> Vec<ShellSummary> {
        self.lock()
            .sessions
            .iter()
            .map(|session| session.summary.clone())
            .collect()
    }

    /// The part of the terminal `id` on screen, from the line `top` (`None`: the end).
    pub(crate) fn view(&self, id: ShellId, top: Option<u64>) -> Option<TerminalView> {
        self.read(id, |session| session.terminal.view(top))
    }

    /// The text between two places of the terminal `id`.
    pub(crate) fn text(&self, id: ShellId, from: TerminalPoint, to: TerminalPoint) -> String {
        self.read(id, |session| session.terminal.text(from, to))
            .unwrap_or_default()
    }

    fn read<R>(&self, id: ShellId, read: impl FnOnce(&Session) -> R) -> Option<R> {
        self.lock()
            .sessions
            .iter()
            .find(|session| session.summary.id == id)
            .map(read)
    }

    /// Sends `bytes` to the program of the shell `id`; nothing once it ended.
    pub(crate) fn send(&self, id: ShellId, bytes: Vec<u8>) {
        if let Some(session) = self
            .lock()
            .sessions
            .iter_mut()
            .find(|session| session.summary.id == id)
        {
            session.type_bytes(bytes);
        }
    }

    /// Gives every terminal the size of the panel.
    pub(crate) fn resize(&self, size: TerminalSize) {
        let size = TerminalSize::new(size.cols, size.rows);
        let waker = {
            let mut state = self.lock();
            if state.size == size {
                return;
            }
            state.size = size;
            for session in &mut state.sessions {
                // The last screen of a shell that ended keeps its lines.
                if session.summary.runs() && session.terminal.resize(size) {
                    session.send(Input::Resize(size));
                }
            }
            state.screen.clone()
        };
        if let Some(waker) = waker {
            waker();
        }
    }

    /// Closes the shell `id` and forgets all it showed.
    pub(crate) fn close(&self, id: ShellId) {
        self.lock().sessions.retain(|session| {
            let closed = session.summary.id == id;
            if closed && session.summary.runs() {
                session.log_end("closed");
            }
            !closed
        });
        self.tell_list();
    }

    /// Closes every shell (another context, quit); returns how many ran.
    pub(crate) fn close_all(&self) -> usize {
        let sessions = std::mem::take(&mut self.lock().sessions);
        let running = sessions.iter().filter(|session| session.summary.runs());
        let mut count = 0;
        for session in running {
            session.log_end("closed");
            count += 1;
        }
        count
    }

    /// How many shells run.
    pub(crate) fn running(&self) -> usize {
        self.lock()
            .sessions
            .iter()
            .filter(|session| session.summary.runs())
            .count()
    }
}

impl Session {
    fn type_bytes(&self, bytes: Vec<u8>) {
        self.send(Input::Bytes(bytes));
    }

    fn send(&self, input: Input) {
        if let Some(sender) = &self.input {
            // The task ended just now: its last word is on its way.
            let _ = sender.send(input);
        }
    }

    fn log_end(&self, end: &str) {
        tracing::info!(
            id = self.summary.id,
            context = %log_safe(&self.context),
            namespace = %log_safe(self.summary.pod.namespace.as_deref().unwrap_or_default()),
            pod = %log_safe(&self.summary.pod.name),
            container = %log_safe(&self.summary.container),
            end,
            "shell of the app ended"
        );
    }
}

impl std::fmt::Debug for Sessions {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Sessions")
            .field("shells", &self.list())
            .finish()
    }
}

/// The name of an end, for the log: never the text of the cluster.
fn end_name(end: &ShellEnd) -> &'static str {
    match end {
        ShellEnd::Exited { .. } => "exited",
        ShellEnd::Killed => "killed",
        ShellEnd::ConnectionLost => "connection_lost",
        ShellEnd::NoProgram => "no_program",
        ShellEnd::Forbidden { .. } => "forbidden",
        ShellEnd::NotRunning => "not_running",
        ShellEnd::Unreachable => "unreachable",
        ShellEnd::Refused { .. } => "refused",
        ShellEnd::Failed { .. } => "failed",
        ShellEnd::Debug(end) => end.name(),
    }
}
