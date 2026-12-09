//! The move from the old name. The app was called `k8s-desktop` before Kubetaro: its
//! settings and data folders move to the new name at startup, before anything reads or
//! creates them ([`app_dirs_moved`], called by
//! [`crate::live::LiveConfig::from_process`] for the app and for `kd`).
//!
//! For each folder that holds settings or data ([`AppDirs::config`] and
//! [`AppDirs::data`]: one folder on macOS and Windows, two with the XDG layout):
//!
//! 1. The new folder exists: it is used, and the old one is never touched.
//! 2. The new folder is absent and the old one present: the old folder is renamed to the
//!    new one with one `rename`, so `settings.toml`, `preferences.toml`,
//!    `exec-approvals.toml`, `install.key` and the rest move together and keep their
//!    modes. While an older build holds the old instance lock, nothing moves and the old
//!    folders are chosen for this run: the app then stops at the instance lock
//!    (`store.locked`), and `kd` uses the old folders. The move happens at a later
//!    launch. A rename that fails leaves the old folders in use for this run.
//! 3. Neither exists: the first launch. The new folders are created later, as always.
//!
//! Another new build that moves the folders holds the old lock for a moment too: the
//! old lock counts as held by an older build only when it stays held for
//! [`OLD_LOCK_WAIT`].
//!
//! The cache and the logs never move: the new cache starts empty (it is rebuilt from the
//! cluster), and the old cache and logs folders stay until the user deletes them. Nothing
//! here creates or deletes a folder.
//!
//! No logger runs yet when the folders are chosen (the logs folder is one of them), so
//! the outcome ([`Migration`]) is logged by the caller once the file logs run
//! ([`Migration::log`]). The line never holds a file content.
//!
//! The assistant key moves on its own, at its first read
//! ([`crate::assistant::MovedKeyStore`]).

use std::fs::{File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::lock::RETRY_PAUSE;
use crate::settings::{APP_DIR_NAME, AppDirs, Platform, app_dirs_named};

/// The name of the app folders before Kubetaro.
pub const OLD_APP_DIR_NAME: &str = "k8s-desktop";

/// How long the old instance lock must stay held before [`migrate`] takes it for an
/// older build. A new build that moves the folders holds it only during the rename.
pub const OLD_LOCK_WAIT: Duration = Duration::from_millis(500);

/// What [`migrate`] did with the old folders.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Migration {
    /// Nothing to move: the new folders are used (they exist, or this is a first launch).
    Nothing,
    /// The old folders were renamed to the new ones.
    Moved,
    /// An older build holds the old instance lock: the old folders are used for this run.
    OldInUse,
    /// A rename failed, or the old lock could not be checked (the error kind): the old
    /// folders are used for this run.
    Failed(io::ErrorKind),
}

impl Migration {
    /// The line that says what happened, `None` when there was nothing to move. It names
    /// the folders and the error kind only.
    pub fn line(&self) -> Option<String> {
        match self {
            Migration::Nothing => None,
            Migration::Moved => Some(format!(
                "app folders renamed from {OLD_APP_DIR_NAME} to {APP_DIR_NAME}"
            )),
            Migration::OldInUse => Some(format!(
                "an older build holds the {OLD_APP_DIR_NAME} folders: they are used for this \
                 run and move at a later launch"
            )),
            Migration::Failed(kind) => Some(format!(
                "the {OLD_APP_DIR_NAME} folders cannot be renamed ({kind}): they are used for \
                 this run"
            )),
        }
    }

    /// Logs [`Migration::line`]: `info` for a move, `warn` when the old folders are used.
    /// Call it once the file logs run.
    pub fn log(&self) {
        let Some(line) = self.line() else {
            return;
        };
        if *self == Migration::Moved {
            tracing::info!("{line}");
        } else {
            tracing::warn!("{line}");
        }
    }
}

/// The app folders for `home` on this platform (as [`crate::settings::app_dirs`] gives
/// them), after moving the folders of the old name ([`migrate`]). Call it once per
/// process, before the logs start and before the instance lock is taken.
pub fn app_dirs_moved(home: &Path, env: impl Fn(&str) -> Option<String>) -> (AppDirs, Migration) {
    let platform = Platform::current();
    let new = app_dirs_named(APP_DIR_NAME, platform, home, &env);
    let old = app_dirs_named(OLD_APP_DIR_NAME, platform, home, &env);
    migrate(&new, &old)
}

/// Moves the settings and data folders of `old` to those of `new` (the rules of the
/// module) and returns the folders to use for this run, with what was done.
pub fn migrate(new: &AppDirs, old: &AppDirs) -> (AppDirs, Migration) {
    let deadline = Instant::now() + OLD_LOCK_WAIT;
    let lock = loop {
        if pending(new, old).is_empty() {
            return (new.clone(), Migration::Nothing);
        }
        match old_lock(&old.lock_file()) {
            OldLock::Free(lock) => break lock,
            // Another new build may be moving the folders: look again for a moment.
            OldLock::Held if Instant::now() < deadline => std::thread::sleep(RETRY_PAUSE),
            OldLock::Held => return (for_this_run(new, old), Migration::OldInUse),
            OldLock::Unknown(kind) => return (for_this_run(new, old), Migration::Failed(kind)),
        }
    };
    // Checked again under the lock: another new build may have moved the folders since.
    let pairs = pending(new, old);
    if pairs.is_empty() {
        return (new.clone(), Migration::Nothing);
    }
    // Windows cannot rename a folder that holds an open file: the lock goes first there.
    // Elsewhere it is held during the rename, so an older build that starts meanwhile
    // finds it taken.
    #[cfg(not(unix))]
    drop(lock);
    let mut failed = None;
    for (from, to) in pairs {
        if let Err(error) = std::fs::rename(from, to) {
            failed = Some(error.kind());
            break;
        }
    }
    #[cfg(unix)]
    drop(lock);
    match failed {
        None => (new.clone(), Migration::Moved),
        Some(kind) => (for_this_run(new, old), Migration::Failed(kind)),
    }
}

/// The pairs (old, new) still to move: the settings folder, and the data folder when it
/// is another one (XDG layout), each when nothing is at the new path and the old one is a
/// folder.
fn pending<'a>(new: &'a AppDirs, old: &'a AppDirs) -> Vec<(&'a PathBuf, &'a PathBuf)> {
    let mut pairs = vec![(&old.config, &new.config)];
    if new.data != new.config {
        pairs.push((&old.data, &new.data));
    }
    pairs
        .into_iter()
        .filter(|(from, to)| is_absent(to) && from.is_dir())
        .collect()
}

/// Whether nothing is at `path`, not even a link. A path that cannot be checked counts
/// as present: nothing moves onto it.
fn is_absent(path: &Path) -> bool {
    matches!(std::fs::symlink_metadata(path), Err(error) if error.kind() == io::ErrorKind::NotFound)
}

/// The folders of a run that does not move everything: each settings or data folder
/// where its files are (the new one when it exists, else the old one), and the old cache
/// and logs.
fn for_this_run(new: &AppDirs, old: &AppDirs) -> AppDirs {
    let pick = |to: &PathBuf, from: &PathBuf| {
        if is_absent(to) {
            from.clone()
        } else {
            to.clone()
        }
    };
    AppDirs {
        config: pick(&new.config, &old.config),
        data: pick(&new.data, &old.data),
        cache: old.cache.clone(),
        logs: old.logs.clone(),
    }
}

/// The instance lock of the old folders.
enum OldLock {
    /// Nobody holds it; the file, when there is one, holds it now until it drops.
    Free(Option<File>),
    /// An older build holds it.
    Held,
    /// It could not be checked.
    Unknown(io::ErrorKind),
}

/// Checks the old instance lock at `path` without creating or changing anything (the
/// file is opened read-only; a missing file means no older build runs).
fn old_lock(path: &Path) -> OldLock {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return OldLock::Free(None),
        Err(error) => return OldLock::Unknown(error.kind()),
    };
    match file.try_lock() {
        Ok(()) => OldLock::Free(Some(file)),
        Err(TryLockError::WouldBlock) => OldLock::Held,
        Err(TryLockError::Error(error)) => OldLock::Unknown(error.kind()),
    }
}
