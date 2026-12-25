//! The files of a container, for the "Files" tab of a Pod: what a UI needs to list a folder,
//! copy from it and prepare a file to send.
//!
//! Reading asks for nothing but a click. Sending changes the container: [`PodFiles::prepare`]
//! only notes what would be sent, the popup of [`kd_api::protected`] shows it
//! ([`PodFiles::prepared`]), and the host sends it once it is confirmed. Nothing in this
//! module can send a file.
//!
//! A container can hold the files of a mounted Secret. Names, paths and contents are in no
//! command, event, log, file of the app or report, and the assistant has no way to read
//! them: they go from the connection to this handle, or to the file the user asked for. A
//! folder is forgotten when its tab is left.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use kd_api::ObjectKey;
use kd_api::pod_files::{CopyId, CopyKind, FileCopy, FolderView, SendFacts, SendProblem};

use crate::file_copies::Copies;

/// How long the app waits before it quits for an unfinished copy to be removed.
const QUIT_WAIT: Duration = Duration::from_secs(2);

/// The files of the containers of one host. Cloned, it is the same handle.
#[derive(Clone, Default)]
pub struct PodFiles(pub(crate) Arc<Copies>);

impl PartialEq for PodFiles {
    /// Whether it is the handle of the same host.
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl std::fmt::Debug for PodFiles {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("PodFiles")
    }
}

impl PodFiles {
    /// Reads the folder `path` of `container`; it takes the place of the one on screen. The
    /// path is one of [`kd_api::pod_files::clean_path`].
    pub fn open(&self, pod: &ObjectKey, container: &str, path: &str) {
        self.0.open(pod, container, path);
    }

    /// The folder on screen.
    pub fn folder(&self) -> Option<FolderView> {
        self.0.folder()
    }

    /// Forgets the folder on screen, and stops its reading.
    pub fn forget(&self) {
        self.0.forget();
    }

    /// Copies `name` of the folder on screen in the folder `into` of this computer, or the
    /// folder on screen itself without a name. Nothing while another copy runs.
    pub fn download(&self, name: Option<&str>, kind: CopyKind, into: PathBuf) {
        self.0.download(name, kind, into);
    }

    /// Notes that the file `source` of this computer would be sent in the folder on screen;
    /// returns the number that [`kd_api::ProtectedAction::SendFile`] carries. Nothing is sent.
    pub fn prepare(&self, source: &Path) -> Result<CopyId, SendProblem> {
        self.0.prepare(source)
    }

    /// The file noted under `number`, for the popup.
    pub fn prepared(&self, number: CopyId) -> Option<SendFacts> {
        self.0.prepared(number)
    }

    /// The copy that runs, or the last one until it is closed.
    pub fn copy(&self) -> Option<FileCopy> {
        self.0.copy()
    }

    /// Stops the copy that runs: nothing of it is kept.
    pub fn stop(&self) {
        self.0.stop();
    }

    /// Whether a copy runs: quitting stops it.
    pub fn copies(&self) -> bool {
        self.copy().is_some_and(|copy| copy.runs())
    }

    /// Stops the copy that runs because the app quits, and waits a moment for what it wrote
    /// to be removed.
    pub fn stop_to_quit(&self) {
        self.0.stop_and_wait(QUIT_WAIT);
    }

    /// Forgets the last copy, once it ended.
    pub fn close(&self) {
        self.0.close();
    }
}

#[cfg(any(test, feature = "testkit"))]
impl PodFiles {
    /// Shows `folder` as if a container had answered it.
    pub fn draw_folder(&self, folder: FolderView) {
        self.0.draw(|state| state.folder = Some((0, folder)));
    }

    /// Shows `copy` as if it ran.
    pub fn draw_copy(&self, copy: FileCopy) {
        self.0.draw(|state| state.copy = Some(copy));
    }
}
