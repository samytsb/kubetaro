//! Store errors, each with its code.

use std::io::ErrorKind;

use kd_api::Code;
use rusqlite::ErrorCode;
use thiserror::Error;

/// A store failure.
///
/// Display texts are for developers' logs only; the UI renders [`StoreError::code`].
///
/// The `From` conversions sort SQLite and I/O failures: a full disk, a permission problem,
/// a lock held by another process and a corrupt file each get their own variant, so `?`
/// is enough to report the right code.
#[derive(Debug, Error)]
pub enum StoreError {
    /// The disk is full.
    #[error("disk full")]
    DiskFull,
    /// The file or folder is not writable.
    #[error("permission denied")]
    PermissionDenied,
    /// Another instance holds the database.
    #[error("database locked")]
    Locked,
    /// The database is corrupt.
    #[error("database corrupt")]
    Corrupt,
    /// The database has a newer schema than this build.
    #[error("schema version {found} is newer than {supported}")]
    SchemaNewer {
        /// Version found in the file.
        found: u32,
        /// Version of this build.
        supported: u32,
    },
    /// The file has a hot rollback journal (a writer stopped in the middle of a
    /// transaction). Rolling it back writes to the file, which is never done before its
    /// schema version is known, so the app runs in memory only.
    #[error("hot rollback journal")]
    HotJournal,
    /// A stored payload or a fixture line could not be read back, or a delta may not be
    /// recorded.
    #[error("invalid payload at line {line}: {json_path}")]
    InvalidPayload {
        /// Row number or line number (1-based), 0 when not relevant.
        line: usize,
        /// JSON path of the failing field.
        json_path: String,
    },
    /// Another SQLite error.
    #[error("sqlite error")]
    Sqlite(#[source] rusqlite::Error),
    /// Another I/O error.
    #[error("i/o error")]
    Io(#[source] std::io::Error),
}

impl StoreError {
    /// The code shown to the user.
    pub fn code(&self) -> Code {
        match self {
            StoreError::DiskFull => Code::StoreDiskFull,
            StoreError::PermissionDenied => Code::StorePermissionDenied,
            StoreError::Locked => Code::StoreLocked,
            StoreError::Corrupt => Code::StoreCorruptRebuilt,
            StoreError::SchemaNewer { .. } => Code::StoreSchemaNewer,
            StoreError::InvalidPayload { .. } => Code::StorePayloadInvalid,
            StoreError::HotJournal | StoreError::Sqlite(_) | StoreError::Io(_) => Code::StoreIo,
        }
    }

    /// Builds an [`StoreError::InvalidPayload`].
    pub fn invalid_payload(line: usize, json_path: &str) -> Self {
        StoreError::InvalidPayload {
            line,
            json_path: json_path.to_string(),
        }
    }
}

impl From<rusqlite::Error> for StoreError {
    fn from(error: rusqlite::Error) -> Self {
        let Some(code) = error.sqlite_error_code() else {
            return StoreError::Sqlite(error);
        };
        match code {
            ErrorCode::DiskFull => StoreError::DiskFull,
            ErrorCode::PermissionDenied | ErrorCode::ReadOnly => StoreError::PermissionDenied,
            ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked => StoreError::Locked,
            ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase => StoreError::Corrupt,
            _ => StoreError::Sqlite(error),
        }
    }
}

impl From<std::io::Error> for StoreError {
    fn from(error: std::io::Error) -> Self {
        match error.kind() {
            ErrorKind::StorageFull => StoreError::DiskFull,
            ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => {
                StoreError::PermissionDenied
            }
            _ => StoreError::Io(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sqlite_failure(code: i32) -> rusqlite::Error {
        rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(code), None)
    }

    #[test]
    fn sqlite_failures_get_their_own_codes() {
        let full = StoreError::from(sqlite_failure(rusqlite::ffi::SQLITE_FULL));
        assert_eq!(full.code(), Code::StoreDiskFull);
        let busy = StoreError::from(sqlite_failure(rusqlite::ffi::SQLITE_BUSY));
        assert_eq!(busy.code(), Code::StoreLocked);
        let not_a_database = StoreError::from(sqlite_failure(rusqlite::ffi::SQLITE_NOTADB));
        assert!(matches!(not_a_database, StoreError::Corrupt));
        let read_only = StoreError::from(sqlite_failure(rusqlite::ffi::SQLITE_READONLY));
        assert_eq!(read_only.code(), Code::StorePermissionDenied);
        let other = StoreError::from(sqlite_failure(rusqlite::ffi::SQLITE_ERROR));
        assert_eq!(other.code(), Code::StoreIo);
    }

    #[test]
    fn io_failures_get_their_own_codes() {
        let denied = StoreError::from(std::io::Error::from(ErrorKind::PermissionDenied));
        assert_eq!(denied.code(), Code::StorePermissionDenied);
        let full = StoreError::from(std::io::Error::from(ErrorKind::StorageFull));
        assert_eq!(full.code(), Code::StoreDiskFull);
        let missing = StoreError::from(std::io::Error::from(ErrorKind::NotFound));
        assert_eq!(missing.code(), Code::StoreIo);
    }
}
