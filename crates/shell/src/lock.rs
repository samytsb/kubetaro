//! Single instance per user.
//!
//! Uses `std::fs::File::try_lock` (an advisory `flock` on Unix, `LockFileEx` on
//! Windows): no new dependency, no `unsafe`. The lock file lives in the app data folder
//! ([`crate::settings::AppDirs::lock_file`]); it is held for the life of the process
//! and released by the OS on exit or crash, so a stale file never blocks a start.
//! `--print-env` never takes it.
//!
//! After a core panic the shell relaunches the process while the old one may
//! still hold the lock for a moment. The relaunched process (`--restart-count` above 0)
//! therefore uses [`InstanceLock::acquire_waiting`] with [`RELAUNCH_LOCK_WAIT`], and the
//! panicking process should drop its [`InstanceLock`] before it spawns the new one when
//! it can.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use kd_api::{Code, Params, codes::param};
use thiserror::Error;

/// How long a relaunched process waits for the lock of the process it replaces.
pub const RELAUNCH_LOCK_WAIT: Duration = Duration::from_secs(5);

/// The pause between two attempts of [`InstanceLock::acquire_waiting`] (and of the check
/// of the old lock in [`crate::migration::migrate`]).
pub(crate) const RETRY_PAUSE: Duration = Duration::from_millis(50);

/// The held lock; dropping it releases the lock.
#[derive(Debug)]
pub struct InstanceLock {
    _file: File,
    path: PathBuf,
}

impl InstanceLock {
    /// Takes the lock at `path` (creating the file and its folder), without waiting.
    ///
    /// A missing folder is created with mode 0700 on Unix, like the other app folders
    /// (it also holds the install key and the plugin approvals). Once the lock is held,
    /// the file is rewritten with the process id, for the diagnostic report; the content
    /// is never used to decide anything.
    pub fn acquire(path: &Path) -> Result<InstanceLock, LockError> {
        let result = Self::try_acquire(path);
        if let Err(LockError::AlreadyHeld { .. }) = &result {
            tracing::warn!(path = %path.display(), "another instance holds the lock");
        }
        result
    }

    /// Like [`InstanceLock::acquire`], but while another process holds the lock, tries
    /// again until `timeout` has passed (for a relaunched process, with
    /// [`RELAUNCH_LOCK_WAIT`]). Blocks the calling thread: call it before the UI
    /// starts, or from a blocking task.
    pub fn acquire_waiting(path: &Path, timeout: Duration) -> Result<InstanceLock, LockError> {
        let deadline = Instant::now() + timeout;
        loop {
            match Self::try_acquire(path) {
                Err(LockError::AlreadyHeld { .. }) if Instant::now() < deadline => {
                    std::thread::sleep(RETRY_PAUSE);
                }
                result => {
                    if let Err(LockError::AlreadyHeld { .. }) = &result {
                        tracing::warn!(
                            path = %path.display(),
                            waited_ms = timeout.as_millis(),
                            "another instance still holds the lock"
                        );
                    }
                    return result;
                }
            }
        }
    }

    /// One attempt to take the lock, without logging a held lock.
    fn try_acquire(path: &Path) -> Result<InstanceLock, LockError> {
        let io_error = |error: io::Error| LockError::Io {
            path: path.to_path_buf(),
            permission_denied: error.kind() == io::ErrorKind::PermissionDenied,
        };
        if let Some(folder) = path.parent() {
            crate::settings::create_private_dir(folder).map_err(io_error)?;
        }
        // No `truncate` here: the file of the running instance must not be emptied by
        // the instance that fails to take the lock.
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .map_err(io_error)?;
        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                return Err(LockError::AlreadyHeld {
                    path: path.to_path_buf(),
                });
            }
            Err(TryLockError::Error(error)) => return Err(io_error(error)),
        }
        // Best effort: a failure to write the pid does not matter, the lock is held.
        let _ = file
            .set_len(0)
            .and_then(|()| writeln!(file, "{}", std::process::id()));
        tracing::info!(path = %path.display(), "instance lock taken");
        Ok(InstanceLock {
            _file: file,
            path: path.to_path_buf(),
        })
    }

    /// The lock file.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Why the lock was not taken.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LockError {
    /// Another instance holds it (`store.locked`).
    #[error("another instance holds {path}")]
    AlreadyHeld {
        /// The lock file.
        path: PathBuf,
    },
    /// The file cannot be created or locked (`store.permission_denied` or `store.io`).
    #[error("lock file {path} cannot be used")]
    Io {
        /// The lock file.
        path: PathBuf,
        /// Permission denied (rather than another I/O error).
        permission_denied: bool,
    },
}

impl LockError {
    /// The code the UI renders.
    pub fn code(&self) -> Code {
        match self {
            LockError::AlreadyHeld { .. } => Code::StoreLocked,
            LockError::Io {
                permission_denied: true,
                ..
            } => Code::StorePermissionDenied,
            LockError::Io { .. } => Code::StoreIo,
        }
    }

    /// The parameters of the code.
    pub fn params(&self) -> Params {
        let (LockError::AlreadyHeld { path } | LockError::Io { path, .. }) = self;
        Params::from([(param::PATH.to_string(), path.display().to_string())])
    }
}
