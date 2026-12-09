//! Retention of the journal of one partition.
//!
//! - Entries older than [`JOURNAL_RETENTION_MS`] (7 days) are deleted, oldest first.
//! - Above [`PARTITION_MAX_BYTES`] (500 MB of used pages), the oldest entries are deleted
//!   whatever their age. The snapshot and the overview history are never deleted here.
//! - Deletes go by batches of [`PURGE_BATCH_ROWS`], each in its own short transaction, so
//!   one step never holds the engine thread for long. Freed pages go back to the file
//!   system with `PRAGMA incremental_vacuum` (the file is created with
//!   `auto_vacuum=INCREMENTAL`), never with a full `VACUUM`.
//!
//! The journal is in `seq` order, the order of reception, so the oldest entries are at
//! the head. A step only looks at the head: entries dated after a later entry (the wall
//! clock went back) stay until the size cap reaches them.
//!
//! [`quick_check_file`] runs `PRAGMA quick_check` on its own read-only connection, so
//! the shell can run it on another thread while the engine writes (WAL mode).
//!
//! No timer here: the engine calls [`SnapshotStore::purge_journal_step`] at its own pace
//! (see `crate::engine`) and the shell trims other partitions for the global cap.

use std::path::Path;

use kd_api::UnixMillis;
use kd_api::time::DurationMillis;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};

use super::error::StoreError;
use super::snapshot::SnapshotStore;

/// How long journal entries are kept: 7 days.
pub const JOURNAL_RETENTION_MS: DurationMillis = 7 * 24 * 60 * 60 * 1_000;

/// Largest size of the used pages of one partition file before the oldest journal
/// entries are deleted: 500 MB.
pub const PARTITION_MAX_BYTES: u64 = 500 * 1024 * 1024;

/// Journal entries deleted by one step at most.
pub const PURGE_BATCH_ROWS: u32 = 5_000;

/// Free pages given back to the file system by one step at most (8 MB of 4 KB pages).
pub const VACUUM_PAGES_PER_STEP: u32 = 2_048;

/// What the purge keeps; [`JournalLimits::default`] keeps 7 days and 500 MB.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JournalLimits {
    /// Entries older than this are deleted.
    pub retention_ms: DurationMillis,
    /// Above this size of used pages, the oldest entries are deleted.
    pub max_bytes: u64,
    /// Entries deleted by one step at most.
    pub batch_rows: u32,
    /// Free pages released by one step at most.
    pub vacuum_pages: u32,
}

impl Default for JournalLimits {
    fn default() -> Self {
        JournalLimits {
            retention_ms: JOURNAL_RETENTION_MS,
            max_bytes: PARTITION_MAX_BYTES,
            batch_rows: PURGE_BATCH_ROWS,
            vacuum_pages: VACUUM_PAGES_PER_STEP,
        }
    }
}

/// What one purge step did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct JournalPurge {
    /// Entries deleted because they were older than the retention.
    pub by_age: u64,
    /// Entries deleted because the file was above its size cap.
    pub by_size: u64,
    /// Whether another step soon would do more (a full batch, pages still to release).
    pub more: bool,
}

impl JournalPurge {
    /// Entries deleted, for any reason.
    pub fn deleted(&self) -> u64 {
        self.by_age + self.by_size
    }
}

impl SnapshotStore {
    /// One step of the journal purge at `now` (see the module documentation).
    ///
    /// While the wall clock is not trusted (`clock_trusted` false: the grace period after
    /// a start, a wake or a clock jump), nothing is deleted for its age: only the size cap
    /// applies.
    pub fn purge_journal_step(
        &mut self,
        now: UnixMillis,
        limits: &JournalLimits,
        clock_trusted: bool,
    ) -> Result<JournalPurge, StoreError> {
        let mut purge = JournalPurge::default();
        if clock_trusted {
            let cutoff = now.saturating_sub(limits.retention_ms);
            purge.by_age = self.delete_expired_head(cutoff, limits.batch_rows)?;
            purge.more = purge.by_age >= u64::from(limits.batch_rows);
        }
        if !purge.more && self.used_bytes()? > limits.max_bytes {
            purge.by_size = self.trim_oldest_journal(limits.batch_rows)?;
            // The next step checks the cap again.
            purge.more = purge.by_size > 0;
        }
        let left = self.release_free_pages(Some(limits.vacuum_pages))?;
        purge.more |= left > 0;
        Ok(purge)
    }

    /// Deletes the `rows` oldest journal entries (in `seq` order), whatever their age.
    /// Returns how many were deleted.
    pub fn trim_oldest_journal(&mut self, rows: u32) -> Result<u64, StoreError> {
        let deleted = self.connection().execute(
            "DELETE FROM journal WHERE seq IN (SELECT seq FROM journal ORDER BY seq LIMIT ?1)",
            params![rows],
        )?;
        Ok(deleted as u64)
    }

    /// When the oldest journal entry (the first in `seq` order) was received, `None` for
    /// an empty journal.
    pub fn oldest_journal_at(&self) -> Result<Option<UnixMillis>, StoreError> {
        let at = self
            .connection()
            .query_row(
                "SELECT received_at FROM journal ORDER BY seq LIMIT 1",
                [],
                |row| row.get(0),
            )
            .optional()?;
        Ok(at)
    }

    /// Size of the used pages of the file (every page but the free ones), in bytes.
    pub fn used_bytes(&self) -> Result<u64, StoreError> {
        let pages = self.pragma_number("page_count")?;
        let free = self.pragma_number("freelist_count")?;
        let page_size = self.pragma_number("page_size")?;
        Ok(pages.saturating_sub(free).saturating_mul(page_size))
    }

    /// Gives free pages back to the file system (`PRAGMA incremental_vacuum`), at most
    /// `limit` of them (`None`: all). Returns the free pages left. A file without
    /// `auto_vacuum=INCREMENTAL` (a memory store) keeps its free pages: 0 is returned, so
    /// the purge does not try again.
    pub fn release_free_pages(&self, limit: Option<u32>) -> Result<u64, StoreError> {
        // 2 is INCREMENTAL.
        if self.pragma_number("auto_vacuum")? != 2 || self.pragma_number("freelist_count")? == 0 {
            return Ok(0);
        }
        let sql = match limit {
            Some(pages) => format!("PRAGMA incremental_vacuum({pages})"),
            None => String::from("PRAGMA incremental_vacuum"),
        };
        drain(self.connection(), &sql)?;
        self.pragma_number("freelist_count")
    }

    /// Deletes the entries older than `cutoff` among the `rows` first entries of the
    /// journal. Returns how many were deleted.
    fn delete_expired_head(&mut self, cutoff: UnixMillis, rows: u32) -> Result<u64, StoreError> {
        let deleted = self.connection().execute(
            "DELETE FROM journal
             WHERE seq IN (SELECT seq FROM journal ORDER BY seq LIMIT ?1)
               AND received_at < ?2",
            params![rows, cutoff],
        )?;
        Ok(deleted as u64)
    }

    /// The value of a pragma that returns one number.
    fn pragma_number(&self, name: &str) -> Result<u64, StoreError> {
        let value: i64 = self
            .connection()
            .pragma_query_value(None, name, |row| row.get(0))?;
        Ok(u64::try_from(value).unwrap_or(0))
    }
}

/// Runs `PRAGMA quick_check` on `path` through its own read-only connection (in the
/// background after the first display). The connection never
/// writes, so the engine can keep its own connection open and write meanwhile.
///
/// A damaged file gives [`StoreError::Corrupt`]: the engine then renames and rebuilds it
/// (`Engine::store_damaged`). Other failures (busy, I/O) say nothing about the file.
pub fn quick_check_file(path: &Path) -> Result<(), StoreError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let connection = Connection::open_with_flags(path, flags)?;
    connection.busy_timeout(std::time::Duration::from_secs(2))?;
    quick_check_on(&connection)
}

/// `PRAGMA quick_check` on `connection`: `ok`, or [`StoreError::Corrupt`].
pub(super) fn quick_check_on(connection: &Connection) -> Result<(), StoreError> {
    let result: String = connection.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
    if result == "ok" {
        Ok(())
    } else {
        Err(StoreError::Corrupt)
    }
}

/// Runs a statement and reads every row it returns (`PRAGMA incremental_vacuum` returns
/// rows on some SQLite builds, which `execute` refuses).
fn drain(connection: &Connection, sql: &str) -> Result<(), StoreError> {
    let mut statement = connection.prepare(sql)?;
    let mut rows = statement.query([])?;
    while rows.next()?.is_some() {}
    Ok(())
}

#[cfg(test)]
mod tests {
    use kd_api::{Kind, ObjectKey};

    use super::*;
    use crate::store::{SnapshotBatch, TrackedChange};

    const DAY: i64 = 24 * 60 * 60 * 1_000;

    fn key(name: &str) -> ObjectKey {
        ObjectKey::namespaced(Kind::ExternalSecret, "payments", name)
    }

    /// Writes one entry per time of `times`, in that order.
    fn write_entries(store: &mut SnapshotStore, times: &[UnixMillis]) {
        let mut batch = SnapshotBatch::new();
        for (index, at) in times.iter().enumerate() {
            batch.push_journal(
                key(&format!("es-{index}")),
                *at,
                TrackedChange::Refreshed { refresh_time: *at },
            );
        }
        batch
            .flush(store, times.last().copied().unwrap_or(0))
            .unwrap();
    }

    fn journal_times(store: &SnapshotStore) -> Vec<UnixMillis> {
        store
            .read_journal()
            .unwrap()
            .into_iter()
            .map(|entry| entry.at_ms)
            .collect()
    }

    #[test]
    fn entries_older_than_the_retention_are_deleted_by_batches() {
        let mut store = SnapshotStore::open_in_memory().unwrap();
        let now = 30 * DAY;
        write_entries(&mut store, &[DAY, 2 * DAY, 3 * DAY, now - DAY, now]);
        let limits = JournalLimits {
            batch_rows: 2,
            ..JournalLimits::default()
        };
        let first = store.purge_journal_step(now, &limits, true).unwrap();
        assert_eq!((first.by_age, first.more), (2, true));
        let second = store.purge_journal_step(now, &limits, true).unwrap();
        assert_eq!((second.by_age, second.more), (1, false));
        assert_eq!(journal_times(&store), vec![now - DAY, now]);
    }

    #[test]
    fn an_untrusted_clock_deletes_nothing_for_its_age() {
        let mut store = SnapshotStore::open_in_memory().unwrap();
        write_entries(&mut store, &[DAY, 2 * DAY]);
        let purge = store
            .purge_journal_step(400 * DAY, &JournalLimits::default(), false)
            .unwrap();
        assert_eq!(purge, JournalPurge::default());
        assert_eq!(journal_times(&store).len(), 2);
    }

    #[test]
    fn above_the_cap_the_oldest_entries_go_and_the_snapshot_stays() {
        let mut store = SnapshotStore::open_in_memory().unwrap();
        let pod = crate::model::Pod {
            meta: crate::model::Meta {
                name: crate::model::Sym::new("api-0"),
                namespace: Some(crate::model::Sym::new("payments")),
                ..Default::default()
            },
            ..Default::default()
        };
        store
            .apply(&[crate::store::SnapshotChange::Upsert(pod.into())], 1)
            .unwrap();
        let times: Vec<UnixMillis> = (1..=50).collect();
        write_entries(&mut store, &times);
        let limits = JournalLimits {
            max_bytes: 0,
            batch_rows: 20,
            ..JournalLimits::default()
        };
        let purge = store.purge_journal_step(100, &limits, true).unwrap();
        assert_eq!((purge.by_age, purge.by_size, purge.more), (0, 20, true));
        assert_eq!(journal_times(&store).first(), Some(&21));
        while store.purge_journal_step(100, &limits, true).unwrap().more {}
        assert!(journal_times(&store).is_empty());
        assert_eq!(store.object_count().unwrap(), 1);
        assert_eq!(store.oldest_journal_at().unwrap(), None);
    }

    #[test]
    fn a_purged_file_gives_its_pages_back() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("store.sqlite");
        let mut store = SnapshotStore::open(&path).unwrap();
        let times: Vec<UnixMillis> = (0..20_000).collect();
        write_entries(&mut store, &times);
        store.checkpoint().unwrap();
        let full = std::fs::metadata(&path).unwrap().len();
        let limits = JournalLimits {
            batch_rows: 100_000,
            vacuum_pages: 100_000,
            ..JournalLimits::default()
        };
        let purge = store.purge_journal_step(10 * DAY, &limits, true).unwrap();
        assert_eq!(purge.by_age, 20_000);
        store.checkpoint().unwrap();
        let purged = std::fs::metadata(&path).unwrap().len();
        assert!(purged * 4 < full, "{purged} bytes left of {full}");
        assert_eq!(quick_check_file(&path).ok(), Some(()));
    }

    #[test]
    fn a_file_that_is_not_a_database_fails_its_quick_check() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("store.sqlite");
        std::fs::write(&path, vec![0x5a; 8_192]).unwrap();
        assert!(matches!(quick_check_file(&path), Err(StoreError::Corrupt)));
    }
}
