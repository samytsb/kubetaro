//! The records of the page "What changed" ([`crate::changes`]) in the store of the
//! partition: names, kinds, codes, numbers, times and image names.
//!
//! The tables are added to any file that lacks them, whatever its schema version, and the
//! version stays the same: an older app opens the file and does not look at them. The
//! journal and its format are not touched.
//!
//! **A file of an older app.** It kept the changes of the ExternalSecrets in its journal,
//! and when it watched in the overview history. The first time, both are read once and
//! written as records: the `Ready` conditions, the deletions, the times watched. Its Pod
//! entries are left where they are: they have neither the reason of a failing container nor
//! its workload. [`LoadedChanges::external_secrets_only_before`] says until when.
//!
//! A row that does not decode is skipped: a newer app may have written it. Nothing here
//! ever sends the engine to memory-only mode.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use kd_api::changes::GapReason;
use kd_api::{Kind, ObjectKey, UnixMillis};
use rusqlite::{OptionalExtension, params};
use serde::de::DeserializeOwned;

use super::error::StoreError;
use super::overview::{HOUR_MS, MINUTE_MS, OverviewHistory};
use super::snapshot::SnapshotStore;
use super::{JournalEntry, TrackedChange};
use crate::changes::{
    CHANGES_RETENTION_MS, ChangeRecord, ChangeWrites, LoadedChanges, QUIET_MS, RecordEnd, Recorded,
    WatchedSpan,
};
use crate::model::ConditionStatus;

/// - `change_record`: one row per record, `record` is the serde JSON of [`ChangeRecord`];
/// - `change_span`: the times watched, `span` is the serde JSON of [`WatchedSpan`];
/// - `change_state`: `baselines` (what the last readings said) and `partial_until`.
const CHANGE_TABLES: &str = "
CREATE TABLE IF NOT EXISTS change_record (
    id INTEGER PRIMARY KEY,
    record TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS change_span (
    start INTEGER PRIMARY KEY,
    until INTEGER NOT NULL,
    span TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS change_state (
    name TEXT PRIMARY KEY,
    value TEXT NOT NULL
) WITHOUT ROWID;
";

/// The row of `change_state` with what the last readings said.
const BASELINES: &str = "baselines";

/// The row of `change_state` with the time an older app stopped recording.
const PARTIAL_UNTIL: &str = "partial_until";

/// An hour of the overview history with this many minutes was watched.
const FULL_HOUR_MINUTES: u32 = 58;

impl SnapshotStore {
    /// Reads the records, the times watched and what the last readings said. The first time
    /// on a file, the tables are created, and what an older app kept is taken over.
    pub fn load_changes(&mut self, now: UnixMillis) -> Result<LoadedChanges, StoreError> {
        let known: Option<String> = self
            .connection()
            .query_row(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'change_state'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        if known.is_none() {
            return self.take_over(now);
        }
        // A file whose creation stopped half way has them all after this.
        self.connection().execute_batch(CHANGE_TABLES)?;
        Ok(LoadedChanges {
            records: self.json_rows("SELECT record FROM change_record ORDER BY id")?,
            spans: self.json_rows("SELECT span FROM change_span ORDER BY start")?,
            baselines: self.change_state(BASELINES)?,
            external_secrets_only_before: self
                .change_state(PARTIAL_UNTIL)?
                .and_then(|text| text.parse().ok()),
        })
    }

    /// Writes what changed, in one transaction.
    pub fn write_changes(&mut self, writes: &ChangeWrites) -> Result<(), StoreError> {
        if writes.is_empty() {
            return Ok(());
        }
        let transaction = self.connection_mut().transaction()?;
        // A file made after the damaged one was put aside has no table yet.
        transaction.execute_batch(CHANGE_TABLES)?;
        {
            let mut write = transaction.prepare_cached(
                "INSERT OR REPLACE INTO change_record (id, record) VALUES (?1, ?2)",
            )?;
            for record in &writes.records {
                write.execute(params![row_id(record.id), json(record)?])?;
            }
            let mut remove =
                transaction.prepare_cached("DELETE FROM change_record WHERE id = ?1")?;
            for id in &writes.removed {
                remove.execute(params![row_id(*id)])?;
            }
        }
        for span in &writes.spans {
            transaction.execute(
                "INSERT OR REPLACE INTO change_span (start, until, span) VALUES (?1, ?2, ?3)",
                params![span.from, span.to, json(span)?],
            )?;
        }
        if let Some(before) = writes.spans_before {
            transaction.execute("DELETE FROM change_span WHERE until < ?1", params![before])?;
        }
        if let Some(baselines) = &writes.baselines {
            set_state(&transaction, BASELINES, baselines)?;
        }
        transaction.commit()?;
        Ok(())
    }

    /// Creates the tables and writes what an older app kept, in one transaction.
    fn take_over(&mut self, now: UnixMillis) -> Result<LoadedChanges, StoreError> {
        let from = now - CHANGES_RETENTION_MS;
        // What cannot be read is not taken over: the page starts now.
        let journal = self.read_external_secret_journal(from).unwrap_or_default();
        let history = self
            .read_overview()
            .map(|overview| overview.history)
            .unwrap_or_default();
        let spans = spans_of(&history, now);
        let records = records_of(&journal, from);
        let partial = (!spans.is_empty() || !records.is_empty()).then_some(now);
        let transaction = self.connection_mut().transaction()?;
        transaction.execute_batch(CHANGE_TABLES)?;
        for record in &records {
            transaction.execute(
                "INSERT OR REPLACE INTO change_record (id, record) VALUES (?1, ?2)",
                params![row_id(record.id), json(record)?],
            )?;
        }
        for span in &spans {
            transaction.execute(
                "INSERT OR REPLACE INTO change_span (start, until, span) VALUES (?1, ?2, ?3)",
                params![span.from, span.to, json(span)?],
            )?;
        }
        if let Some(until) = partial {
            set_state(&transaction, PARTIAL_UNTIL, &until.to_string())?;
        }
        transaction.commit()?;
        Ok(LoadedChanges {
            records,
            spans,
            baselines: None,
            external_secrets_only_before: partial,
        })
    }

    /// The rows of a query of one JSON column; those that do not decode are skipped.
    fn json_rows<T: DeserializeOwned>(&self, sql: &str) -> Result<Vec<T>, StoreError> {
        let mut statement = self.connection().prepare(sql)?;
        let mut rows = statement.query([])?;
        let mut read = Vec::new();
        while let Some(row) = rows.next()? {
            let text: String = row.get(0)?;
            if let Ok(value) = serde_json::from_str(&text) {
                read.push(value);
            }
        }
        Ok(read)
    }

    fn change_state(&self, name: &str) -> Result<Option<String>, StoreError> {
        Ok(self
            .connection()
            .query_row(
                "SELECT value FROM change_state WHERE name = ?1",
                params![name],
                |row| row.get(0),
            )
            .optional()?)
    }
}

fn set_state(
    transaction: &rusqlite::Transaction<'_>,
    name: &str,
    value: &str,
) -> Result<(), StoreError> {
    transaction.execute(
        "INSERT OR REPLACE INTO change_state (name, value) VALUES (?1, ?2)",
        params![name, value],
    )?;
    Ok(())
}

fn json<T: serde::Serialize>(value: &T) -> Result<String, StoreError> {
    serde_json::to_string(value).map_err(|_| StoreError::invalid_payload(0, "."))
}

fn row_id(id: u64) -> i64 {
    i64::try_from(id).unwrap_or(i64::MAX)
}

/// The times an older app watched, from the minutes and the hours of its overview.
fn spans_of(history: &OverviewHistory, now: UnixMillis) -> Vec<WatchedSpan> {
    let mut watched: BTreeMap<UnixMillis, UnixMillis> = BTreeMap::new();
    let first_minute = history.minutes.keys().next().copied().unwrap_or(now);
    for (start, hour) in &history.hours {
        if start + HOUR_MS <= first_minute && hour.minutes >= FULL_HOUR_MINUTES {
            watched.insert(*start, start + HOUR_MS);
        }
    }
    for start in history.minutes.keys() {
        watched.insert(*start, start + MINUTE_MS);
    }
    let mut spans: Vec<WatchedSpan> = Vec::new();
    for (from, to) in watched {
        let to = to.min(now);
        if from >= now || to < now - CHANGES_RETENTION_MS {
            continue;
        }
        match spans.last_mut() {
            Some(last) if from - last.to <= QUIET_MS => last.to = to.max(last.to),
            _ => spans.push(WatchedSpan {
                from,
                to,
                after: GapReason::Closed,
            }),
        }
    }
    spans
}

/// The records an older app would have made of the ExternalSecrets, from its journal.
fn records_of(journal: &[JournalEntry], from: UnixMillis) -> Vec<ChangeRecord> {
    let mut records: Vec<ChangeRecord> = Vec::new();
    let mut open: HashMap<ObjectKey, usize> = HashMap::new();
    let mut was_ready: BTreeSet<ObjectKey> = BTreeSet::new();
    let push = |records: &mut Vec<ChangeRecord>, key: &ObjectKey, at, change| {
        records.push(ChangeRecord {
            id: records.len() as u64 + 1,
            at,
            exact: true,
            object: key.clone(),
            kind: Kind::ExternalSecret.as_str().to_string(),
            deploys_to: None,
            change,
        });
        records.len() - 1
    };
    let end = |records: &mut Vec<ChangeRecord>, index: Option<usize>, over: RecordEnd| {
        if let Some(record) = index.and_then(|index| records.get_mut(index))
            && let Recorded::NotReady { end, .. } = &mut record.change
        {
            *end = Some(RecordEnd {
                at: over.at.max(record.at),
                ..over
            });
        }
    };
    for entry in journal {
        let key = &entry.key;
        match &entry.change {
            TrackedChange::ReadyChanged { status, since } => {
                let since = (*since).min(entry.at_ms);
                if *status == ConditionStatus::True {
                    let over = RecordEnd {
                        at: since,
                        exact: true,
                        recovered: true,
                    };
                    end(&mut records, open.remove(key), over);
                    was_ready.insert(key.clone());
                } else if was_ready.remove(key) {
                    let failing = Recorded::NotReady {
                        reason: None,
                        end: None,
                    };
                    open.insert(key.clone(), push(&mut records, key, since, failing));
                }
            }
            TrackedChange::Deleted => {
                let over = RecordEnd {
                    at: entry.at_ms,
                    exact: true,
                    recovered: false,
                };
                end(&mut records, open.remove(key), over);
                was_ready.remove(key);
                if entry.at_ms >= from {
                    let deleted = Recorded::Deleted {
                        count: 1,
                        names: vec![key.name.clone()],
                        last: entry.at_ms,
                    };
                    push(&mut records, key, entry.at_ms, deleted);
                }
            }
            TrackedChange::Refreshed { .. } | TrackedChange::PodChanged { .. } => {}
        }
    }
    records
}
