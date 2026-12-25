//! Local store.
//!
//! One SQLite file per partition: the materialized snapshot (WAL mode,
//! `auto_vacuum=INCREMENTAL` at creation, mode 0600) with the freshness of its tracked
//! scopes, and the journal of tracked changes; for the tests, a reader and a recorder of
//! recorded deltas.
//!
//! Payloads are the serde JSON form of the model types, one row per object: they can
//! never hold a Secret value, since no model type can. Journal diffs hold codes, times
//! and numbers only. The store is not compressed.
//!
//! Files of this module:
//! - [`snapshot`]: [`SnapshotStore`] (snapshot, scope and journal tables) and
//!   [`SnapshotBatch`] (objects, scopes and journal entries, one transaction per batch);
//! - [`recovery`]: [`open_or_recover`] (memory-only mode, corrupt file renamed and rebuilt);
//! - [`changes`]: the records of the page "What changed" ([`crate::changes`]);
//! - [`journal`]: the change journal ([`TrackedChange`], [`JournalEntry`]);
//! - [`overview`]: the overview history (one sample per minute, retention and size
//!   cap) and the last periodic readings;
//! - `replay` (tests and the `testkit` feature only): recorded deltas (`read_deltas`,
//!   `DeltaRecorder`);
//! - [`retention`]: the journal purge (7 days, 500 MB per partition), page release and
//!   [`quick_check_file`];
//! - [`error`]: [`StoreError`] and its codes;
//! - `sqlite` (private): file setup.
//!
//! Depends only on [`crate::model`] and `kd-api` (never on decoders). No timer, no thread:
//! the engine calls [`SnapshotBatch::flush`] every 100 ms and passes `now` everywhere.

pub mod changes;
pub mod error;
pub mod journal;
pub mod overview;
pub mod recovery;
#[cfg(any(test, feature = "testkit"))]
pub mod replay;
pub mod retention;
pub mod snapshot;
mod sqlite;

pub use error::StoreError;
pub use journal::{JournalEntry, TrackedChange};
pub use overview::{HistoryChange, OverviewHistory, Sample, StoredOverview};
pub use recovery::{OpenedStore, StoreNotice, open_or_recover, quarantine_corrupt_file};
#[cfg(any(test, feature = "testkit"))]
pub use replay::{DeltaRecorder, parse_deltas, read_deltas};
pub use retention::{JournalLimits, JournalPurge, quick_check_file};
pub use snapshot::{LoadedSnapshot, SnapshotBatch, SnapshotChange, SnapshotStore, StoredObject};
pub use sqlite::JOURNAL_SIZE_LIMIT_BYTES;

/// Schema version of the SQLite file (`PRAGMA user_version`). A file with a newer version
/// is never overwritten: the app runs in memory only ([`StoreError::SchemaNewer`]).
/// An older file is migrated forward when it opens (tables are only added).
///
/// - 1: snapshot, scopes, snapshot info, journal;
/// - 2: the overview history (`overview_sample`, `overview_state`);
/// - 3: the index of the ExternalSecret journal entries (their 24 h history).
pub const SCHEMA_VERSION: u32 = 3;
