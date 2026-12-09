//! SQLite file setup: a private file, the pragmas, the schema version check and the
//! tables.
//!
//! The schema version is `PRAGMA user_version`. An existing file is first opened read-only
//! to read it: a read-write connection can write to the file even when it only reads (it
//! rolls back a hot journal on the first read, and moves the WAL into the main file when
//! it closes). So a file with a newer schema is never modified, not even its permissions.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use rusqlite::config::DbConfig;
use rusqlite::{Connection, OpenFlags};

use super::SCHEMA_VERSION;
use super::error::StoreError;

/// How long SQLite waits for a lock held by another connection before failing.
const BUSY_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(500);

/// Largest size the WAL file keeps after a checkpoint (`journal_size_limit`).
pub const JOURNAL_SIZE_LIMIT_BYTES: i64 = 64 * 1024 * 1024;

/// The tables of the current schema (version 2).
///
/// - `snapshot`: one row per object. `namespace` is `''` for cluster-scoped objects (a
///   Kubernetes namespace is never empty, and SQLite treats `NULL`s as distinct in a
///   key). The primary key also serves lookups by `(kind, namespace)`. `updated_seq` is
///   the number of the write batch that last wrote the row (see `snapshot_info`); it is
///   not a journal `seq`.
/// - `snapshot_scope`: one row per tracked scope (the scope of a watch whose list
///   completed), `namespace` `''` for a cluster-wide watch. `proof_at` is `NULL` when the
///   watch was live at the last write, otherwise the time its data is current as of.
/// - `snapshot_info`: a single row with the snapshot time and the last write batch number.
/// - `journal`: tracked changes only. `seq` is given by SQLite
///   (`AUTOINCREMENT`), so it is local, monotonic and never reused, even after a purge.
/// - `overview_sample` and `overview_state` (version 2): see [`OVERVIEW_TABLES`].
/// - `journal_external_secrets` (version 3): see [`JOURNAL_INDEXES`].
const CREATE_TABLES: &str = "
CREATE TABLE IF NOT EXISTS snapshot (
    kind TEXT NOT NULL,
    namespace TEXT NOT NULL,
    name TEXT NOT NULL,
    uid BLOB NOT NULL,
    payload TEXT NOT NULL,
    updated_seq INTEGER NOT NULL,
    PRIMARY KEY (kind, namespace, name)
);
CREATE TABLE IF NOT EXISTS snapshot_scope (
    kind TEXT NOT NULL,
    namespace TEXT NOT NULL,
    proof_at INTEGER,
    PRIMARY KEY (kind, namespace)
);
CREATE TABLE IF NOT EXISTS snapshot_info (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    taken_at INTEGER NOT NULL,
    last_seq INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS journal (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    received_at INTEGER NOT NULL,
    kind TEXT NOT NULL,
    namespace TEXT NOT NULL,
    name TEXT NOT NULL,
    diff TEXT NOT NULL
);
";

/// The tables added by schema version 2 (the overview history, see
/// [`super::overview`]):
///
/// - `overview_sample`: one row per sample, keyed by its resolution (the bucket length
///   in milliseconds: one minute or one hour) and its start. `sample` is the serde JSON
///   of [`super::overview::Sample`]: counts and times only.
/// - `overview_state`: a single row with the last periodic readings of the live host
///   (the serde JSON of `kd_api::overview::KindReadings`: counts, names of pending
///   claims and codes only).
const OVERVIEW_TABLES: &str = "
CREATE TABLE IF NOT EXISTS overview_sample (
    resolution INTEGER NOT NULL,
    start INTEGER NOT NULL,
    sample TEXT NOT NULL,
    PRIMARY KEY (resolution, start)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS overview_state (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    readings TEXT NOT NULL
);
";

/// The `kind` column of the ExternalSecret journal entries, as the partial index
/// [`JOURNAL_INDEXES`] names it.
pub(super) const EXTERNAL_SECRET_KIND: &str = "ExternalSecret";

/// The index added by schema version 3: the journal entries of the ExternalSecrets by
/// reception time, for their 24 h history (a partial index: the Pod entries, by far the
/// most, are not in it).
const JOURNAL_INDEXES: &str = "
CREATE INDEX IF NOT EXISTS journal_external_secrets ON journal (received_at)
    WHERE kind = 'ExternalSecret';
";

/// Opens the store file at `path`: checks the schema version without writing anything,
/// creates the file with mode 0600 if needed, applies the pragmas and creates the tables
/// of a new file.
pub(super) fn open_file(path: &Path) -> Result<Connection, StoreError> {
    // Nothing may touch an existing file before this check.
    if has_content(path)? {
        check_version(read_schema_version_read_only(path)?)?;
    }
    let created = prepare_private_file(path)?;
    if created {
        // WAL frames are not tied to one database file: a WAL left by an older file
        // must never be replayed into this new one.
        remove_stale_sidecar_files(path)?;
    }
    let connection = Connection::open(path)?;
    // A short concurrent reader (a diagnostic tool) must not send the app to memory-only
    // mode: SQLite waits internally, the store adds no timer.
    connection.busy_timeout(BUSY_TIMEOUT)?;
    let version = read_schema_version_once_more(&connection)?;
    // Version 0 is a new (empty) file.
    let is_new = version == 0;
    if is_new {
        // Must come before the first table, or SQLite ignores it.
        connection.pragma_update(None, "auto_vacuum", "INCREMENTAL")?;
    }
    connection
        .pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get::<_, String>(0))?;
    connection.pragma_update(None, "synchronous", "NORMAL")?;
    connection.pragma_update(None, "journal_size_limit", JOURNAL_SIZE_LIMIT_BYTES)?;
    if is_new {
        create_tables(&connection)?;
    } else if version < SCHEMA_VERSION {
        migrate(&connection, version)?;
    }
    restrict_sidecar_files(path)?;
    Ok(connection)
}

/// Opens a store that lives in memory only.
pub(super) fn open_memory() -> Result<Connection, StoreError> {
    let connection = Connection::open_in_memory()?;
    create_tables(&connection)?;
    Ok(connection)
}

/// Whether `path` is a file with at least one byte. A missing file has no content.
fn has_content(path: &Path) -> Result<bool, StoreError> {
    match std::fs::metadata(path) {
        Ok(metadata) => Ok(metadata.len() > 0),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

/// Refuses a schema newer than this build.
fn check_version(version: u32) -> Result<(), StoreError> {
    if version > SCHEMA_VERSION {
        return Err(StoreError::SchemaNewer {
            found: version,
            supported: SCHEMA_VERSION,
        });
    }
    Ok(())
}

/// Reads `PRAGMA user_version` through a read-only connection, which never writes to the
/// main file or to the WAL, and never rolls back a hot journal.
fn read_schema_version_read_only(path: &Path) -> Result<u32, StoreError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let connection = Connection::open_with_flags(path, flags).map_err(read_only_error)?;
    let version: i64 = connection
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(read_only_error)?;
    version_from_pragma(version)
}

/// Sorts a failure of the read-only check. A hot rollback journal (a writer stopped in
/// the middle of a transaction) can only be rolled back by a read-write connection, which
/// would write to a file whose schema is not known yet.
fn read_only_error(error: rusqlite::Error) -> StoreError {
    if error.sqlite_extended_error_code() == Some(rusqlite::ffi::SQLITE_READONLY_ROLLBACK) {
        StoreError::HotJournal
    } else {
        StoreError::from(error)
    }
}

/// Reads the version again through the read-write connection: a newer build may have
/// written the file since the read-only check. SQLite moves the WAL into the main file
/// when the last connection closes, so that is turned off until the version is known.
fn read_schema_version_once_more(connection: &Connection) -> Result<u32, StoreError> {
    connection.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
    let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    let version = version_from_pragma(version)?;
    check_version(version)?;
    connection.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, false)?;
    Ok(version)
}

/// Converts the pragma value. A negative value is not ours: the file is corrupt.
fn version_from_pragma(version: i64) -> Result<u32, StoreError> {
    u32::try_from(version).map_err(|_| StoreError::Corrupt)
}

/// Creates the tables if they do not exist and records the schema version, in one
/// transaction.
fn create_tables(connection: &Connection) -> Result<(), StoreError> {
    let sql = format!(
        "BEGIN; {CREATE_TABLES} {OVERVIEW_TABLES} {JOURNAL_INDEXES} \
         PRAGMA user_version = {SCHEMA_VERSION}; COMMIT;"
    );
    connection.execute_batch(&sql)?;
    Ok(())
}

/// Brings a file of an older schema to the current one, in one transaction: every
/// step only adds tables or indexes, so the data of the older version is kept.
///
/// - 1 to 2: the overview tables ([`OVERVIEW_TABLES`]).
/// - 2 to 3: the index of the ExternalSecret journal entries ([`JOURNAL_INDEXES`]).
fn migrate(connection: &Connection, from: u32) -> Result<(), StoreError> {
    let mut steps = String::new();
    if from < 2 {
        steps.push_str(OVERVIEW_TABLES);
    }
    if from < 3 {
        steps.push_str(JOURNAL_INDEXES);
    }
    let sql = format!("BEGIN; {steps} PRAGMA user_version = {SCHEMA_VERSION}; COMMIT;");
    connection.execute_batch(&sql)?;
    Ok(())
}

/// The WAL and shared-memory files SQLite puts next to the store file.
pub(super) fn sidecar_paths(path: &Path) -> [PathBuf; 2] {
    [with_suffix(path, "-wal"), with_suffix(path, "-shm")]
}

/// `path` with `suffix` appended to its file name.
pub(super) fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

/// Deletes the WAL and shared-memory files found next to a file that was just created.
fn remove_stale_sidecar_files(path: &Path) -> Result<(), StoreError> {
    for sidecar in sidecar_paths(path) {
        match std::fs::remove_file(&sidecar) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

/// Creates the store file with mode 0600 if it does not exist, so that it is never
/// readable by others, even for an instant; restricts an existing file.
/// Returns whether the file was created.
#[cfg(unix)]
fn prepare_private_file(path: &Path) -> Result<bool, StoreError> {
    use std::fs::OpenOptions;
    use std::os::unix::fs::OpenOptionsExt;

    let created = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path);
    match created {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
            restrict_to_owner(path)?;
            Ok(false)
        }
        Err(error) => Err(error.into()),
    }
}

/// On other systems the file is created by SQLite with the default permissions.
#[cfg(not(unix))]
fn prepare_private_file(path: &Path) -> Result<bool, StoreError> {
    Ok(!path.exists())
}

/// SQLite gives the WAL and shared-memory files the mode of the store file; this also
/// fixes files left by an older build.
fn restrict_sidecar_files(path: &Path) -> Result<(), StoreError> {
    for sidecar in sidecar_paths(path) {
        if sidecar.exists() {
            restrict_to_owner(&sidecar)?;
        }
    }
    Ok(())
}

/// Sets mode 0600 (owner read and write only).
#[cfg(unix)]
fn restrict_to_owner(path: &Path) -> Result<(), StoreError> {
    use std::os::unix::fs::PermissionsExt;

    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(())
}

#[cfg(not(unix))]
fn restrict_to_owner(_path: &Path) -> Result<(), StoreError> {
    Ok(())
}
