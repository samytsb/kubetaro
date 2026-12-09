//! Opening a store file that is not ours to write: a newer schema with frames still in
//! its WAL, a hot rollback journal, a stale WAL next to a missing file, and a corrupt file
//! whose WAL cannot be moved.

use std::path::{Path, PathBuf};

use kd_api::{Code, UnixMillis};
use kd_core::store::{SnapshotStore, StoreError, open_or_recover, quarantine_corrupt_file};
use rusqlite::Connection;

const NOW: UnixMillis = 1_763_107_320_000;

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

/// The bytes of `path`, `None` when it does not exist.
fn bytes(path: &Path) -> Option<Vec<u8>> {
    std::fs::read(path).ok()
}

/// Copies the file and its `suffixes` files (when they exist) from `from` to `to`.
fn copy_files(from: &Path, to: &Path, suffixes: &[&str]) {
    std::fs::copy(from, to).expect("copy the database file");
    for suffix in suffixes {
        let sidecar = with_suffix(from, suffix);
        if sidecar.exists() {
            std::fs::copy(&sidecar, with_suffix(to, suffix)).expect("copy a sidecar file");
        }
    }
}

/// Writes a WAL-mode database with a schema version from the future and copies it to
/// `to` (file, `-wal` and `-shm`) while the writer is still open, so that its last
/// frames are in the WAL only.
fn copy_newer_wal_store(writer_path: &Path, to: &Path) {
    let writer = Connection::open(writer_path).expect("open the writer");
    writer
        .pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get::<_, String>(0))
        .expect("WAL mode");
    writer
        .execute_batch(
            "PRAGMA wal_autocheckpoint = 0;
             CREATE TABLE future (value TEXT);
             INSERT INTO future VALUES ('written by a newer build');
             PRAGMA user_version = 99;",
        )
        .expect("write a newer schema");
    copy_files(writer_path, to, &["-wal", "-shm"]);
    drop(writer);
}

#[cfg(unix)]
fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .expect("file metadata")
        .permissions()
        .mode()
        & 0o777
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("set the mode");
}

#[cfg(unix)]
#[test]
fn a_newer_schema_with_frames_in_its_wal_is_never_written() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("partition.sqlite");
    let wal = with_suffix(&path, "-wal");
    copy_newer_wal_store(&directory.path().join("writer.sqlite"), &path);
    set_mode(&path, 0o644);
    let file_before = bytes(&path).unwrap();
    let wal_before = bytes(&wal).expect("the WAL holds the last frames");
    assert!(!wal_before.is_empty());

    let opened = open_or_recover(&path, NOW).unwrap();

    assert!(opened.store.is_in_memory());
    assert_eq!(
        opened.notice.map(|notice| notice.code),
        Some(Code::StoreSchemaNewer)
    );
    drop(opened.store);
    assert_eq!(bytes(&path).unwrap(), file_before, "main file unchanged");
    assert_eq!(
        bytes(&wal),
        Some(wal_before),
        "WAL unchanged and still there"
    );
    assert_eq!(mode(&path), 0o644, "permissions unchanged");
}

/// Control for the test above: a read-write connection that only reads the version
/// moves the WAL into the main file when it closes. This is why the check is read-only.
#[test]
fn a_read_write_connection_that_only_reads_still_writes_the_file() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("copy.sqlite");
    copy_newer_wal_store(&directory.path().join("writer.sqlite"), &path);
    let file_before = bytes(&path).unwrap();

    let connection = Connection::open(&path).unwrap();
    let version: i64 = connection
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    drop(connection);

    assert_eq!(version, 99);
    assert_ne!(bytes(&path).unwrap(), file_before);
    assert!(!with_suffix(&path, "-wal").exists());
}

#[test]
fn a_hot_rollback_journal_is_never_rolled_back() {
    let directory = tempfile::tempdir().unwrap();
    let writer_path = directory.path().join("writer.sqlite");
    let path = directory.path().join("partition.sqlite");
    let journal = with_suffix(&path, "-journal");
    let writer = Connection::open(&writer_path).unwrap();
    writer
        .execute_batch(
            "CREATE TABLE future (value TEXT);
             INSERT INTO future VALUES ('committed');
             PRAGMA user_version = 99;",
        )
        .unwrap();
    // Without sync, SQLite marks the journal valid at once: copied in the middle of the
    // transaction, it is a hot journal, as after a crash.
    writer
        .execute_batch("PRAGMA synchronous = OFF; BEGIN; UPDATE future SET value = 'pending';")
        .unwrap();
    copy_files(&writer_path, &path, &["-journal"]);
    writer.execute_batch("ROLLBACK;").unwrap();
    drop(writer);
    let file_before = bytes(&path).unwrap();
    let journal_before = bytes(&journal).expect("the journal was copied");

    assert!(matches!(
        SnapshotStore::open(&path),
        Err(StoreError::HotJournal)
    ));
    let opened = open_or_recover(&path, NOW).unwrap();

    assert!(opened.store.is_in_memory());
    assert_eq!(opened.notice.map(|notice| notice.code), Some(Code::StoreIo));
    drop(opened.store);
    assert_eq!(bytes(&path).unwrap(), file_before);
    assert_eq!(bytes(&journal), Some(journal_before), "never rolled back");
}

#[test]
fn a_stale_wal_next_to_a_missing_file_is_never_replayed() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("partition.sqlite");
    // A WAL with committed frames of another store, left behind by a failed rename.
    let other_path = directory.path().join("other.sqlite");
    let other = Connection::open(&other_path).unwrap();
    other
        .pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get::<_, String>(0))
        .unwrap();
    other
        .execute_batch(
            "PRAGMA wal_autocheckpoint = 0;
             CREATE TABLE stale (value TEXT);
             INSERT INTO stale VALUES ('kd-stale-frame');",
        )
        .unwrap();
    for suffix in ["-wal", "-shm"] {
        std::fs::copy(with_suffix(&other_path, suffix), with_suffix(&path, suffix)).unwrap();
    }
    drop(other);
    assert!(!path.exists());

    let store = SnapshotStore::open(&path).unwrap();

    store.quick_check().unwrap();
    assert_eq!(store.object_count().unwrap(), 0);
    assert_eq!(store.load_state().unwrap().taken_at, None);
    let stale_tables: i64 = store
        .connection()
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE name = 'stale'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stale_tables, 0);
}

#[test]
fn a_wal_that_cannot_be_moved_keeps_the_corrupt_file_in_place() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("partition.sqlite");
    let wal = with_suffix(&path, "-wal");
    std::fs::write(&path, b"this is not a sqlite database ".repeat(200)).unwrap();
    std::fs::write(&wal, b"old frames").unwrap();
    // A folder where the WAL copy should go makes its rename fail.
    let copy = directory
        .path()
        .join(format!("partition.sqlite.corrupt-{NOW}"));
    std::fs::create_dir(with_suffix(&copy, "-wal")).unwrap();

    assert!(quarantine_corrupt_file(&path, NOW).is_err());

    // The WAL is moved before the file: nothing was moved, so the old WAL can never sit
    // next to a new empty file.
    assert!(path.exists());
    assert!(!copy.exists());
    assert_eq!(bytes(&wal), Some(b"old frames".to_vec()));
    let opened = open_or_recover(&path, NOW).unwrap();
    assert!(opened.store.is_in_memory());
    assert!(opened.notice.is_some());
}
