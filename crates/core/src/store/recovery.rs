//! Opening a store whatever happens:
//! - a file with a newer schema is never modified: the app runs in memory only;
//! - a corrupt file is renamed `<file>.corrupt-<timestamp>` and rebuilt empty;
//! - a full disk, a permission problem, a lock held elsewhere or a hot rollback journal
//!   (which only a write could roll back) also leave the app in memory only.
//!
//! Each case gives a [`StoreNotice`] (a `store.*` code and its parameters) for the UI.

use std::path::{Path, PathBuf};

use kd_api::codes::param;
use kd_api::{Code, Params, UnixMillis};

use super::error::StoreError;
use super::snapshot::SnapshotStore;
use super::sqlite::{sidecar_paths, with_suffix};

/// A notice for the UI: a `store.*` code and its parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreNotice {
    /// The code.
    pub code: Code,
    /// Its parameters (`kd_api::codes::param` names).
    pub params: Params,
}

impl StoreNotice {
    fn new(code: Code) -> Self {
        StoreNotice {
            code,
            params: Params::new(),
        }
    }

    fn with(mut self, name: &str, value: String) -> Self {
        self.params.insert(name.to_string(), value);
        self
    }

    /// The notice for a store that could not be opened, so the app runs in memory only.
    /// Parameters: `from_version` (the file) and `to_version` (this build) for a newer
    /// schema, `path` for the other failures.
    fn memory_only(error: &StoreError, path: &Path) -> Self {
        let notice = StoreNotice::new(error.code());
        match error {
            StoreError::SchemaNewer { found, supported } => notice
                .with(param::FROM_VERSION, found.to_string())
                .with(param::TO_VERSION, supported.to_string()),
            _ => notice.with(param::PATH, path.display().to_string()),
        }
    }

    /// The notice for a corrupt file that was renamed and rebuilt. Parameters: `path`
    /// (where the corrupt copy is) and `at`.
    fn rebuilt(corrupt_copy: &Path, at: UnixMillis) -> Self {
        StoreNotice::new(Code::StoreCorruptRebuilt)
            .with(param::PATH, corrupt_copy.display().to_string())
            .with(param::AT, at.to_string())
    }
}

/// A store ready to use, and the notice to show, if any.
#[derive(Debug)]
pub struct OpenedStore {
    /// The store, on disk or in memory (see [`SnapshotStore::is_in_memory`]).
    pub store: SnapshotStore,
    /// What happened while opening it, `None` when all went well.
    pub notice: Option<StoreNotice>,
}

/// Opens the store at `path`, falling back as the module documentation says when it
/// cannot be used. `now` names the corrupt copy.
///
/// Fails only if not even a memory store can be opened.
pub fn open_or_recover(path: &Path, now: UnixMillis) -> Result<OpenedStore, StoreError> {
    match SnapshotStore::open(path) {
        Ok(store) => Ok(OpenedStore {
            store,
            notice: None,
        }),
        Err(StoreError::Corrupt) => rebuild_at(path, now),
        Err(error) => memory_only(&error, path),
    }
}

impl SnapshotStore {
    /// Closes a store found corrupt later (by [`SnapshotStore::quick_check`] or a read),
    /// renames its file and opens a new empty one at the same path.
    /// A memory store is replaced by a new memory store.
    pub fn rebuild_after_corruption(self, now: UnixMillis) -> Result<OpenedStore, StoreError> {
        let Some(path) = self.path().map(Path::to_path_buf) else {
            return Ok(OpenedStore {
                store: SnapshotStore::open_in_memory()?,
                notice: Some(StoreNotice::new(Code::StoreCorruptRebuilt)),
            });
        };
        // The connection must be closed before the file is renamed.
        drop(self);
        rebuild_at(&path, now)
    }
}

/// Renames the corrupt file and opens a new one, or falls back to memory.
fn rebuild_at(path: &Path, now: UnixMillis) -> Result<OpenedStore, StoreError> {
    let corrupt_copy = match quarantine_corrupt_file(path, now) {
        Ok(copy) => copy,
        Err(error) => return memory_only(&error, path),
    };
    match SnapshotStore::open(path) {
        Ok(store) => Ok(OpenedStore {
            store,
            notice: Some(StoreNotice::rebuilt(&corrupt_copy, now)),
        }),
        Err(error) => memory_only(&error, path),
    }
}

/// Opens a memory store with the notice for `error`.
fn memory_only(error: &StoreError, path: &Path) -> Result<OpenedStore, StoreError> {
    Ok(OpenedStore {
        store: SnapshotStore::open_in_memory()?,
        notice: Some(StoreNotice::memory_only(error, path)),
    })
}

/// The name of the corrupt copy of `path` made at `now`: `<file>.corrupt-<now>`.
pub fn corrupt_copy_path(path: &Path, now: UnixMillis) -> PathBuf {
    with_suffix(path, &format!(".corrupt-{now}"))
}

/// Renames a corrupt store file to `<file>.corrupt-<now>`, and its WAL and shared-memory
/// files to `<file>.corrupt-<now>-wal` and `-shm`. Returns the new path of the file.
///
/// The WAL and shared-memory files are moved first and the file last: if a rename fails
/// or the process stops halfway, the old WAL is never left next to the new empty file
/// that the next open creates.
///
/// The copies are kept for the diagnostic report; they expire after 7 days (done by the
/// shell).
pub fn quarantine_corrupt_file(path: &Path, now: UnixMillis) -> Result<PathBuf, StoreError> {
    let copy = corrupt_copy_path(path, now);
    for (sidecar, suffix) in sidecar_paths(path).into_iter().zip(["-wal", "-shm"]) {
        if sidecar.exists() {
            std::fs::rename(&sidecar, with_suffix(&copy, suffix))?;
        }
    }
    std::fs::rename(path, &copy)?;
    Ok(copy)
}
