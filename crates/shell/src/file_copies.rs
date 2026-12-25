//! The files of the containers, between three threads: the UI asks for a folder or a copy
//! and draws them, the engine thread lets a confirmed file go (`crate::protected`), the I/O
//! thread runs the commands (`crate::live_runtime`). Private; the UI has
//! [`crate::pod_files::PodFiles`].
//!
//! Like the bytes of the shells, names and paths never pass through the commands, the events
//! or the views of the host. The log says that a copy started and how it ended, with the
//! context, the Pod and the container: never a path, nor a size. A folder that is read is
//! not logged at all.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use kd_api::ObjectKey;
use kd_api::pod_files::{
    CopyDone, CopyId, CopyKind, CopyState, FileCopy, FilesEnd, Folder, FolderState, FolderView,
    MAX_COPY_BYTES, MAX_PATH_BYTES, SendFacts, SendProblem, child_path, parent_path,
};
use kd_api::text::log_safe;
use kd_core::pod_files::Progress;
use tokio::sync::mpsc;
use tokio::task::AbortHandle;

use crate::host::Waker;

/// The next number of a folder, a copy or a file to send: never given twice.
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// The least time between two redraws for the progress of a copy.
const REDRAW: Duration = Duration::from_millis(120);

fn next_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

/// What a copy says its progress to ([`kd_core::pod_files::Told`]).
pub(crate) type ToldFn = dyn Fn(Progress) + Send + Sync;

/// What the I/O thread is asked.
pub(crate) enum FilesTask {
    /// Read the folder on screen.
    List(FolderView),
    /// Copy to this computer.
    Download { copy: FileCopy, into: PathBuf },
    /// Send a confirmed file.
    Send { copy: FileCopy, facts: SendFacts },
}

/// A file that would be sent.
struct Prepared {
    number: CopyId,
    pod: ObjectKey,
    container: String,
    facts: SendFacts,
}

/// What a UI sees, and how to stop it.
#[derive(Default)]
pub(crate) struct State {
    /// The folder on screen, with the number of its reading.
    pub(crate) folder: Option<(u64, FolderView)>,
    /// The copy that runs, or the last one.
    pub(crate) copy: Option<FileCopy>,
    prepared: Option<Prepared>,
    reading: Option<AbortHandle>,
    copying: Option<Copying>,
    redrawn: Option<Instant>,
}

/// The task of a copy.
struct Copying {
    task: AbortHandle,
    /// Held by whoever still writes or removes something of it.
    told: Weak<ToldFn>,
}

/// The files of one host.
#[derive(Default)]
pub(crate) struct Copies {
    state: Mutex<State>,
    /// Told when a UI has something to draw.
    waker: Option<Waker>,
    /// The I/O thread; none in the tests of a UI.
    tasks: Option<mpsc::UnboundedSender<(u64, FilesTask)>>,
}

impl Copies {
    pub(crate) fn new(
        waker: Option<Waker>,
        tasks: mpsc::UnboundedSender<(u64, FilesTask)>,
    ) -> Copies {
        Copies {
            state: Mutex::default(),
            waker,
            tasks: Some(tasks),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wake(&self) {
        if let Some(waker) = &self.waker {
            waker();
        }
    }

    fn ask(&self, number: u64, task: FilesTask) {
        if let Some(tasks) = &self.tasks {
            let _ = tasks.send((number, task));
        }
    }

    // ------------------------------------------------------------ the folder on screen

    pub(crate) fn open(&self, pod: &ObjectKey, container: &str, path: &str) {
        let number = next_id();
        let view = FolderView {
            pod: pod.clone(),
            container: container.to_string(),
            path: path.to_string(),
            state: FolderState::Reading,
        };
        {
            let mut state = self.lock();
            if let Some(reading) = state.reading.take() {
                reading.abort();
            }
            state.folder = Some((number, view.clone()));
        }
        self.ask(number, FilesTask::List(view));
        self.wake();
    }

    pub(crate) fn folder(&self) -> Option<FolderView> {
        self.lock().folder.as_ref().map(|(_, view)| view.clone())
    }

    pub(crate) fn forget(&self) {
        let mut state = self.lock();
        state.folder = None;
        if let Some(reading) = state.reading.take() {
            reading.abort();
        }
    }

    /// The folder number `number` was read.
    pub(crate) fn listed(&self, number: u64, result: Result<Folder, FilesEnd>) {
        {
            let mut state = self.lock();
            let Some((shown, view)) = state.folder.as_mut() else {
                return;
            };
            if *shown != number {
                return;
            }
            view.state = match result {
                Ok(folder) => FolderState::Read(folder.into()),
                Err(end) => FolderState::Failed(end),
            };
        }
        self.wake();
    }

    // ------------------------------------------------------------ the copy that runs

    pub(crate) fn download(&self, name: Option<&str>, kind: CopyKind, into: PathBuf) {
        let copy = {
            let mut state = self.lock();
            let Some((_, view)) = &state.folder else {
                return;
            };
            let path = match name {
                Some(name) => child_path(&view.path, name),
                None => view.path.clone(),
            };
            let copy = started(&view.pod, &view.container, path, kind, None);
            if !state.start(&copy) {
                return;
            }
            copy
        };
        self.ask(copy.id, FilesTask::Download { copy, into });
        self.wake();
    }

    pub(crate) fn prepare(&self, source: &Path) -> Result<CopyId, SendProblem> {
        let found = std::fs::metadata(source).map_err(|_| SendProblem::NotAFile)?;
        if !found.is_file() {
            return Err(SendProblem::NotAFile);
        }
        if found.len() > MAX_COPY_BYTES {
            return Err(SendProblem::TooLarge);
        }
        let name = source
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or(SendProblem::Name)?;
        let mut state = self.lock();
        let Some((_, view)) = &state.folder else {
            return Err(SendProblem::Moved);
        };
        let FolderState::Read(folder) = &view.state else {
            return Err(SendProblem::Moved);
        };
        let there = folder.entries.iter().find(|entry| entry.name == name);
        if there.is_some_and(kd_api::pod_files::FileEntry::opens) {
            return Err(SendProblem::FolderThere);
        }
        let path = child_path(&view.path, name);
        if path.len() > MAX_PATH_BYTES {
            return Err(SendProblem::Name);
        }
        let prepared = Prepared {
            number: next_id(),
            pod: view.pod.clone(),
            container: view.container.clone(),
            facts: SendFacts {
                source: source.to_path_buf(),
                path,
                size: found.len(),
                replaces: there.is_some(),
            },
        };
        let number = prepared.number;
        state.prepared = Some(prepared);
        Ok(number)
    }

    pub(crate) fn prepared(&self, number: CopyId) -> Option<SendFacts> {
        let state = self.lock();
        let prepared = state.prepared.as_ref()?;
        (prepared.number == number).then(|| prepared.facts.clone())
    }

    /// The popup of the file `number` was confirmed for `container` of `pod`: it goes.
    /// `false`: it is no longer the one prepared, or another copy runs, and nothing is sent.
    pub(crate) fn send(&self, number: CopyId, pod: &ObjectKey, container: &str) -> bool {
        let (copy, facts) = {
            let mut state = self.lock();
            let same = |prepared: &mut Prepared| {
                prepared.number == number && prepared.pod == *pod && prepared.container == container
            };
            let Some(Prepared { facts, .. }) = state.prepared.take_if(same) else {
                return false;
            };
            let path = facts.path.clone();
            let copy = started(pod, container, path, CopyKind::Send, Some(facts.size));
            if !state.start(&copy) {
                return false;
            }
            (copy, facts)
        };
        self.ask(copy.id, FilesTask::Send { copy, facts });
        self.wake();
        true
    }

    pub(crate) fn copy(&self) -> Option<FileCopy> {
        self.lock().copy.clone()
    }

    pub(crate) fn stop(&self) {
        {
            let mut state = self.lock();
            if let Some(copying) = state.copying.take() {
                copying.task.abort();
            }
            match state.copy.as_mut().filter(|copy| copy.runs()) {
                Some(copy) => {
                    copy.state = CopyState::Stopped;
                    log_end(copy);
                }
                None => return,
            }
        }
        self.wake();
    }

    /// Stops the copy that runs because the app quits, and waits until what it wrote is
    /// removed: at most `most`, a disk that does not answer keeps no app open.
    pub(crate) fn stop_and_wait(&self, most: Duration) {
        let told = self.lock().copying.as_ref().map(|copy| copy.told.clone());
        self.stop();
        let until = Instant::now() + most;
        while told.as_ref().is_some_and(|told| told.strong_count() > 0) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub(crate) fn close(&self) {
        self.lock().copy.take_if(|copy| !copy.runs());
        self.wake();
    }

    /// Whether the I/O thread still has something to do for `number`: a folder left or a copy
    /// stopped before it started is not asked to the cluster.
    pub(crate) fn wants(&self, number: u64) -> bool {
        let state = self.lock();
        state
            .folder
            .as_ref()
            .is_some_and(|(shown, _)| *shown == number)
            || state
                .copy
                .as_ref()
                .is_some_and(|copy| copy.id == number && copy.runs())
    }

    /// The task that reads the folder, or runs the copy, `number`: dropped if it was left
    /// meanwhile. `told` is what the copy says its progress to.
    pub(crate) fn runs_as(&self, number: u64, task: AbortHandle, told: &Weak<ToldFn>) {
        let mut state = self.lock();
        if state
            .folder
            .as_ref()
            .is_some_and(|(shown, _)| *shown == number)
        {
            state.reading = Some(task);
        } else if state
            .copy
            .as_ref()
            .is_some_and(|copy| copy.id == number && copy.runs())
        {
            state.copying = Some(Copying {
                task,
                told: told.clone(),
            });
        } else {
            task.abort();
        }
    }

    /// How far the copy `number` is.
    pub(crate) fn moved(&self, number: CopyId, progress: Progress) {
        {
            let mut state = self.lock();
            let Some(copy) = state
                .copy
                .as_mut()
                .filter(|copy| copy.id == number && copy.runs())
            else {
                return;
            };
            copy.moved = progress.moved;
            copy.total = progress.total;
            if state.redrawn.is_some_and(|last| last.elapsed() < REDRAW) {
                return;
            }
            state.redrawn = Some(Instant::now());
        }
        self.wake();
    }

    /// The copy `number` ended.
    pub(crate) fn ended(&self, number: CopyId, result: Result<CopyDone, FilesEnd>) {
        let reread = {
            let mut state = self.lock();
            let Some(copy) = state
                .copy
                .as_mut()
                .filter(|copy| copy.id == number && copy.runs())
            else {
                return;
            };
            copy.state = match result {
                Ok(done) => CopyState::Done(done),
                Err(end) => CopyState::Failed(end),
            };
            log_end(copy);
            let copy = copy.clone();
            state.copying = None;
            // The folder on screen got a file.
            state
                .folder
                .as_ref()
                .map(|(_, view)| view.clone())
                .filter(|view| {
                    copy.kind == CopyKind::Send
                        && matches!(copy.state, CopyState::Done(_))
                        && copy.pod == view.pod
                        && copy.container == view.container
                        && parent_path(&copy.path) == Some(&view.path)
                })
        };
        match reread {
            Some(view) => self.open(&view.pod, &view.container, &view.path),
            None => self.wake(),
        }
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn draw(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.lock());
        self.wake();
    }
}

impl State {
    /// Shows `copy` as the one that runs; `false` while another does.
    fn start(&mut self, copy: &FileCopy) -> bool {
        if self.copy.as_ref().is_some_and(FileCopy::runs) {
            return false;
        }
        self.copy = Some(copy.clone());
        self.copying = None;
        self.redrawn = None;
        true
    }
}

fn started(
    pod: &ObjectKey,
    container: &str,
    path: String,
    kind: CopyKind,
    total: Option<u64>,
) -> FileCopy {
    FileCopy {
        id: next_id(),
        pod: pod.clone(),
        container: container.to_string(),
        path,
        kind,
        moved: 0,
        total,
        state: CopyState::Running,
    }
}

/// The name of what a copy moves, for the log.
fn kind_name(kind: CopyKind) -> &'static str {
    match kind {
        CopyKind::File => "file",
        CopyKind::Folder => "folder",
        CopyKind::Send => "send",
    }
}

/// The log line of a copy that starts in `context`.
pub(crate) fn log_start(context: &str, copy: &FileCopy) {
    tracing::info!(
        id = copy.id,
        context = %log_safe(context),
        namespace = %log_safe(copy.pod.namespace.as_deref().unwrap_or_default()),
        pod = %log_safe(&copy.pod.name),
        container = %log_safe(&copy.container),
        kind = kind_name(copy.kind),
        "file copy started"
    );
}

/// The log line of a copy that ended.
fn log_end(copy: &FileCopy) {
    let end = match &copy.state {
        CopyState::Running => "running",
        CopyState::Done(_) => "done",
        CopyState::Stopped => "stopped",
        CopyState::Failed(end) => end.name(),
    };
    tracing::info!(
        id = copy.id,
        kind = kind_name(copy.kind),
        end,
        "file copy ended"
    );
}
