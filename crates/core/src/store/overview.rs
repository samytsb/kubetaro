//! The overview history of one partition (schema version 2): one [`Sample`] per minute
//! for [`MINUTE_RETENTION_MS`] and one per hour for [`HOUR_RETENTION_MS`], plus the
//! last periodic readings of the live host.
//!
//! Each partition (context and identity) has its own store file, so the history is
//! partitioned like the snapshot. Rows hold counts, times and codes only: never a
//! message, never a Secret value.
//!
//! How a minute becomes history ([`OverviewHistory::record_minute`]):
//! - the minute row is written (a minute seen twice, after a clock jump back, replaces
//!   the first one);
//! - its hour row is computed again from the minute rows of that hour, so it never
//!   counts a minute twice: minutes outlive their hour by far (25 hours), so the
//!   minutes of the current hour are always there, also after a restart;
//! - rows older than the retention are dropped, rows dated after the minute of `now`
//!   that were recorded while the clock was ahead too (it came back: they never count),
//!   and the oldest rows above [`MAX_MINUTE_ROWS`] or [`MAX_HOUR_ROWS`] (a clock that
//!   jumps cannot grow the table: about 0.5 MB at most). A clock set back keeps the rows
//!   recorded before (they are real, only dated after its wrong time);
//! - while the wall clock is not trusted (the grace period after a start, a wake or a
//!   clock jump, [`Prune::CapsOnly`]), only the caps apply: a clock that jumps for a few
//!   minutes and comes back deletes nothing.
//!
//! The 6-hour buckets of the week range are summed from hour rows when the series is
//! built; they are not stored.

use std::collections::BTreeMap;

use kd_api::UnixMillis;
use kd_api::overview::{KindReadings, OverviewBucket, PodCounts};
use rusqlite::params;
use serde::{Deserialize, Serialize};

use super::error::StoreError;
use super::snapshot::SnapshotStore;

/// One minute.
pub const MINUTE_MS: i64 = 60_000;

/// One hour.
pub const HOUR_MS: i64 = 60 * MINUTE_MS;

/// How long minute rows are kept: 25 hours (the "24 h ago" figures read the hour that
/// ended 24 hours ago).
pub const MINUTE_RETENTION_MS: i64 = 25 * HOUR_MS;

/// How long hour rows are kept: 7 days and 6 hours (the oldest 6-hour bucket of the
/// week range).
pub const HOUR_RETENTION_MS: i64 = (7 * 24 + 6) * HOUR_MS;

/// Most minute rows kept (the size cap).
pub const MAX_MINUTE_ROWS: usize = 1_600;

/// Most hour rows kept (the size cap).
pub const MAX_HOUR_ROWS: usize = 200;

/// `resolution` of a minute row.
const MINUTE_RESOLUTION: i64 = MINUTE_MS;

/// `resolution` of an hour row.
const HOUR_RESOLUTION: i64 = HOUR_MS;

/// The counters and gauges of one minute, or of several minutes merged
/// ([`Sample::absorb`]). Counters are sums; gauges (`Option`) are the last value seen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Sample {
    /// Minutes merged into this sample (1 for a minute row).
    pub minutes: u32,
    /// Pods by status at the end; `None` while the Pod list was not live.
    pub pods: Option<PodCounts>,
    /// Container restarts.
    pub restarts: u32,
    /// Warning Event occurrences.
    pub warnings: u32,
    /// Successful ExternalSecret syncs.
    pub syncs_succeeded: u32,
    /// Failed ExternalSecret syncs.
    pub syncs_failed: u32,
    /// Failing ExternalSecrets at the end; `None` while their list was not live.
    pub eso_failing: Option<u32>,
    /// Minutes during which at least one ExternalSecret was failing.
    pub eso_failing_minutes: u32,
    /// Ready nodes at the end, from the last reading.
    pub nodes_ready: Option<u32>,
    /// Every node at the end, from the last reading.
    pub nodes_total: Option<u32>,
    /// Pending PersistentVolumeClaims at the end, from the last reading.
    pub pvc_pending: Option<u32>,
}

impl Sample {
    /// Adds a later sample: counters are summed, the later gauges replace the earlier
    /// ones when they are known.
    pub fn absorb(&mut self, later: &Sample) {
        self.minutes = self.minutes.saturating_add(later.minutes);
        self.restarts = self.restarts.saturating_add(later.restarts);
        self.warnings = self.warnings.saturating_add(later.warnings);
        self.syncs_succeeded = self.syncs_succeeded.saturating_add(later.syncs_succeeded);
        self.syncs_failed = self.syncs_failed.saturating_add(later.syncs_failed);
        self.eso_failing_minutes = self
            .eso_failing_minutes
            .saturating_add(later.eso_failing_minutes);
        self.pods = later.pods.or(self.pods);
        self.eso_failing = later.eso_failing.or(self.eso_failing);
        self.nodes_ready = later.nodes_ready.or(self.nodes_ready);
        self.nodes_total = later.nodes_total.or(self.nodes_total);
        self.pvc_pending = later.pvc_pending.or(self.pvc_pending);
    }

    /// The bucket of the UI starting at `start`.
    pub fn to_bucket(&self, start: UnixMillis) -> OverviewBucket {
        OverviewBucket {
            start,
            covered: i64::from(self.minutes) * MINUTE_MS,
            pods: self.pods,
            restarts: self.restarts,
            warnings: self.warnings,
            syncs_succeeded: self.syncs_succeeded,
            syncs_failed: self.syncs_failed,
            external_secrets_failing: self.eso_failing,
            external_secrets_failing_ms: i64::from(self.eso_failing_minutes) * MINUTE_MS,
            nodes_ready: self.nodes_ready,
            nodes_total: self.nodes_total,
            pvc_pending: self.pvc_pending,
        }
    }
}

/// The start of the minute that contains `time`.
pub fn minute_start(time: UnixMillis) -> UnixMillis {
    time - time.rem_euclid(MINUTE_MS)
}

/// The start of the hour that contains `time`.
pub fn hour_start(time: UnixMillis) -> UnixMillis {
    time - time.rem_euclid(HOUR_MS)
}

/// The history in memory: the rows of the store, kept and pruned the same way.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OverviewHistory {
    /// Minute rows by start.
    pub minutes: BTreeMap<UnixMillis, Sample>,
    /// Hour rows by start.
    pub hours: BTreeMap<UnixMillis, Sample>,
}

/// What a recorded minute changed, for the store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HistoryChange {
    /// The minute row.
    pub minute: (UnixMillis, Sample),
    /// Its hour row, computed again.
    pub hour: (UnixMillis, Sample),
    /// Minute rows before this start are dropped.
    pub minutes_before: UnixMillis,
    /// Hour rows before this start are dropped.
    pub hours_before: UnixMillis,
    /// Rows (minutes and hours) starting after this are dropped: they are dated in the
    /// future. `None` while only the caps apply, or when no row was dated ahead.
    pub after: Option<UnixMillis>,
}

/// What pruning the history may drop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prune {
    /// Rows older than the retention, the rows dated after the minute of `now` that
    /// start at or after `future_from` (`None`: none of them), then the oldest rows above
    /// the caps. `future_from` is where the clock jumped ahead: the rows recorded before
    /// are real, and a clock set back later must not delete them.
    Full {
        /// The first minute recorded while the clock was ahead.
        future_from: Option<UnixMillis>,
    },
    /// Only the oldest rows above the caps: the wall clock may just have jumped, so no
    /// row is surely too old or in the future (the grace period after a start, a wake or
    /// a clock jump).
    CapsOnly,
}

/// [`Prune::Full`] that drops every row dated after the minute of `now`.
const EVERY_FUTURE_ROW: Prune = Prune::Full {
    future_from: Some(UnixMillis::MIN),
};

/// The bounds of what a prune dropped (see [`HistoryChange`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pruned {
    /// Minute rows before this start are gone.
    pub minutes_before: UnixMillis,
    /// Hour rows before this start are gone.
    pub hours_before: UnixMillis,
    /// Rows starting after this are gone, `None` for [`Prune::CapsOnly`] or when no row
    /// may be dated ahead.
    pub after: Option<UnixMillis>,
}

impl OverviewHistory {
    /// An empty history.
    pub fn new() -> Self {
        OverviewHistory::default()
    }

    /// Records the sample of the minute starting at `minute` (`sample.minutes` is set
    /// to 1), computes its hour again and prunes the history at `now` ([`Prune::Full`],
    /// every row dated after `now` dropped).
    pub fn record_minute(
        &mut self,
        minute: UnixMillis,
        sample: Sample,
        now: UnixMillis,
    ) -> HistoryChange {
        self.record_minute_with(minute, sample, now, EVERY_FUTURE_ROW)
    }

    /// Like [`OverviewHistory::record_minute`], pruned with `prune`. With
    /// [`Prune::Full`], the hour never counts a minute dated after `now`.
    pub fn record_minute_with(
        &mut self,
        minute: UnixMillis,
        mut sample: Sample,
        now: UnixMillis,
        prune: Prune,
    ) -> HistoryChange {
        let minute = minute_start(minute);
        sample.minutes = 1;
        self.minutes.insert(minute, sample);
        let hour = hour_start(minute);
        let end = match prune {
            Prune::Full { .. } => (hour + HOUR_MS).min(minute_start(now) + 1).max(hour),
            Prune::CapsOnly => hour + HOUR_MS,
        };
        let mut merged = Sample::default();
        for (_, part) in self.minutes.range(hour..end) {
            merged.absorb(part);
        }
        self.hours.insert(hour, merged);
        let pruned = self.prune_with(now, prune);
        HistoryChange {
            minute: (minute, sample),
            hour: (hour, merged),
            minutes_before: pruned.minutes_before,
            hours_before: pruned.hours_before,
            after: pruned.after,
        }
    }

    /// Drops the rows older than the retention at `now` and the rows dated after the
    /// minute of `now`, then the oldest rows above the caps ([`Prune::Full`]).
    pub fn prune(&mut self, now: UnixMillis) -> Pruned {
        self.prune_with(now, EVERY_FUTURE_ROW)
    }

    /// Prunes the history at `now` with `prune`; returns the bounds of what is gone.
    pub fn prune_with(&mut self, now: UnixMillis, prune: Prune) -> Pruned {
        let (minutes_from, hours_from, after) = match prune {
            Prune::Full { future_from } => (
                now - MINUTE_RETENTION_MS,
                now - HOUR_RETENTION_MS,
                future_from.map(|from| minute_start(now).max(from.saturating_sub(1))),
            ),
            Prune::CapsOnly => (UnixMillis::MIN, UnixMillis::MIN, None),
        };
        if let Some(after) = after {
            drop_after(&mut self.minutes, after);
            drop_after(&mut self.hours, after);
        }
        Pruned {
            minutes_before: keep_from(&mut self.minutes, minutes_from, MAX_MINUTE_ROWS),
            hours_before: keep_from(&mut self.hours, hours_from, MAX_HOUR_ROWS),
            after,
        }
    }

    /// When the history begins ("Collecte depuis …"): the oldest minute, or the oldest hour once
    /// its minutes are gone. The row of an hour starts before the first minute it counts.
    pub fn oldest(&self) -> Option<UnixMillis> {
        let minute = self.minutes.keys().next().copied();
        let hour = self.hours.keys().next().copied();
        match (minute, hour) {
            (Some(minute), Some(hour)) if hour_start(minute) == hour => Some(minute),
            (Some(minute), Some(hour)) => Some(minute.min(hour)),
            (minute, hour) => minute.or(hour),
        }
    }

    /// Whether nothing was recorded.
    pub fn is_empty(&self) -> bool {
        self.minutes.is_empty() && self.hours.is_empty()
    }
}

/// Drops the rows before `from`, then the oldest above `cap`; returns the start
/// before which no row is left.
fn keep_from(rows: &mut BTreeMap<UnixMillis, Sample>, from: UnixMillis, cap: usize) -> UnixMillis {
    let kept = rows.split_off(&from);
    *rows = kept;
    let mut before = from;
    while rows.len() > cap {
        if let Some((start, _)) = rows.pop_first() {
            before = before.max(start + 1);
        }
    }
    before
}

/// Drops the rows starting after `after`.
fn drop_after(rows: &mut BTreeMap<UnixMillis, Sample>, after: UnixMillis) {
    if after < UnixMillis::MAX {
        rows.split_off(&(after + 1));
    }
}

/// What the store holds for the overview.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StoredOverview {
    /// The history.
    pub history: OverviewHistory,
    /// The last readings, if any were written.
    pub readings: Option<KindReadings>,
}

impl SnapshotStore {
    /// Writes a recorded minute (its row, its hour row, the pruning, rows dated in the
    /// future included) and the readings when given, in one transaction.
    pub fn write_overview(
        &mut self,
        change: Option<&HistoryChange>,
        readings: Option<&KindReadings>,
    ) -> Result<(), StoreError> {
        if change.is_none() && readings.is_none() {
            return Ok(());
        }
        let transaction = self.connection_mut().transaction()?;
        if let Some(change) = change {
            for (resolution, (start, sample)) in [
                (MINUTE_RESOLUTION, change.minute),
                (HOUR_RESOLUTION, change.hour),
            ] {
                transaction.execute(
                    "INSERT OR REPLACE INTO overview_sample (resolution, start, sample)
                     VALUES (?1, ?2, ?3)",
                    params![resolution, start, to_json(&sample)?],
                )?;
            }
            for (resolution, before) in [
                (MINUTE_RESOLUTION, change.minutes_before),
                (HOUR_RESOLUTION, change.hours_before),
            ] {
                transaction.execute(
                    "DELETE FROM overview_sample WHERE resolution = ?1 AND start < ?2",
                    params![resolution, before],
                )?;
            }
            if let Some(after) = change.after {
                transaction.execute(
                    "DELETE FROM overview_sample WHERE start > ?1",
                    params![after],
                )?;
            }
        }
        if let Some(readings) = readings {
            transaction.execute(
                "INSERT OR REPLACE INTO overview_state (id, readings) VALUES (1, ?1)",
                params![to_json(readings)?],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }

    /// Reads the overview history and the last readings back. A row that does not
    /// decode is skipped (the history is a convenience, never a reason to rebuild the
    /// store).
    pub fn read_overview(&self) -> Result<StoredOverview, StoreError> {
        let connection = self.connection();
        let mut statement = connection
            .prepare("SELECT resolution, start, sample FROM overview_sample ORDER BY start")?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        let mut stored = StoredOverview::default();
        for row in rows {
            let (resolution, start, json) = row?;
            let Ok(sample) = serde_json::from_str::<Sample>(&json) else {
                continue;
            };
            match resolution {
                MINUTE_RESOLUTION => stored.history.minutes.insert(start, sample),
                HOUR_RESOLUTION => stored.history.hours.insert(start, sample),
                _ => None,
            };
        }
        let readings: Option<String> = connection
            .query_row(
                "SELECT readings FROM overview_state WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .map(Some)
            .or_else(|error| match error {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                error => Err(error),
            })?;
        stored.readings = readings.and_then(|json| serde_json::from_str(&json).ok());
        Ok(stored)
    }
}

fn to_json<T: Serialize>(value: &T) -> Result<String, StoreError> {
    serde_json::to_string(value).map_err(|_| StoreError::invalid_payload(0, "overview"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 24 * HOUR_MS;
    const START: UnixMillis = 1_000 * DAY;

    fn sample(restarts: u32, ready: Option<u32>) -> Sample {
        Sample {
            restarts,
            nodes_ready: ready,
            ..Sample::default()
        }
    }

    #[test]
    fn absorb_sums_counters_and_keeps_the_last_gauges() {
        let mut merged = Sample::default();
        merged.absorb(&Sample {
            minutes: 1,
            ..sample(2, Some(10))
        });
        merged.absorb(&Sample {
            minutes: 1,
            ..sample(3, None)
        });
        assert_eq!(merged.minutes, 2);
        assert_eq!(merged.restarts, 5);
        assert_eq!(merged.nodes_ready, Some(10));
        let bucket = merged.to_bucket(START);
        assert_eq!(bucket.covered, 2 * MINUTE_MS);
        assert_eq!(bucket.nodes_ready, Some(10));
    }

    #[test]
    fn a_minute_seen_twice_is_counted_once_in_its_hour() {
        let mut history = OverviewHistory::new();
        history.record_minute(START, sample(4, Some(1)), START + MINUTE_MS);
        history.record_minute(START + MINUTE_MS, sample(1, Some(2)), START + 2 * MINUTE_MS);
        // The clock went back: the first minute again.
        let change = history.record_minute(START + 10, sample(6, None), START + 2 * MINUTE_MS);
        assert_eq!(change.minute.0, START);
        assert_eq!(change.hour.0, START);
        assert_eq!(change.hour.1.restarts, 7);
        assert_eq!(change.hour.1.minutes, 2);
        assert_eq!(change.hour.1.nodes_ready, Some(2));
    }

    #[test]
    fn retention_keeps_25_hours_of_minutes_and_a_week_of_hours() {
        let mut history = OverviewHistory::new();
        let mut now = START;
        // Eight days of minutes.
        for _ in 0..8 * 24 * 60 {
            history.record_minute(now, sample(1, None), now + MINUTE_MS);
            now += MINUTE_MS;
        }
        assert_eq!(history.minutes.len(), 25 * 60);
        assert_eq!(history.hours.len(), 7 * 24 + 6);
        let oldest_hour = *history.hours.keys().next().unwrap();
        assert!(oldest_hour >= now - HOUR_RETENTION_MS);
        assert!(history.hours.values().all(|hour| hour.restarts == 60));
        assert_eq!(history.oldest(), Some(oldest_hour));
    }

    /// The row of an hour starts with the hour, before the first minute of a first run.
    #[test]
    fn a_first_run_is_dated_from_its_first_minute() {
        let mut history = OverviewHistory::new();
        let first = START + 49 * MINUTE_MS;
        for minute in [first, first + MINUTE_MS, first + 30 * MINUTE_MS] {
            history.record_minute(minute, sample(0, None), minute + MINUTE_MS);
        }
        assert_eq!(history.oldest(), Some(first));
        // Its minutes gone, the hour is all that is left of it.
        let later = START + 2 * DAY;
        history.record_minute(later, sample(0, None), later + MINUTE_MS);
        assert_eq!(history.oldest(), Some(START));
    }

    #[test]
    fn the_caps_hold_when_the_clock_jumps_forward() {
        let mut history = OverviewHistory::new();
        // Samples far in the future, then a jump back, during the grace period: only the
        // caps apply, and they drop the oldest.
        for index in 0..2_000 {
            let minute = START + index * MINUTE_MS;
            history.record_minute_with(minute, sample(1, None), START, Prune::CapsOnly);
        }
        assert_eq!(history.minutes.len(), MAX_MINUTE_ROWS);
        assert!(history.hours.len() <= MAX_HOUR_ROWS);
    }

    #[test]
    fn rows_dated_in_the_future_are_dropped_and_never_counted() {
        let mut history = OverviewHistory::new();
        history.record_minute(START, sample(2, None), START + MINUTE_MS);
        // The clock was ten minutes ahead, then ten days ahead.
        let ahead = START + 10 * MINUTE_MS;
        let far = START + 10 * DAY;
        history.record_minute_with(ahead, sample(5, None), ahead, Prune::CapsOnly);
        history.record_minute_with(far, sample(7, None), far, Prune::CapsOnly);
        assert_eq!(history.minutes.len(), 3, "the grace period drops nothing");
        // Back to the right time: the next minute is recorded, its hour leaves the
        // future minute out, and the future rows are gone.
        let now = START + 2 * MINUTE_MS + 5_000;
        let change = history.record_minute(START + MINUTE_MS, sample(1, None), now);
        assert_eq!(change.after, Some(START + 2 * MINUTE_MS));
        assert_eq!(change.hour.1.restarts, 3);
        assert_eq!(
            history.minutes.keys().copied().collect::<Vec<_>>(),
            vec![START, START + MINUTE_MS]
        );
        assert_eq!(
            history.hours.keys().copied().collect::<Vec<_>>(),
            vec![START]
        );
        assert_eq!(history.hours[&START].restarts, 3);
        // The store drops them too.
        let mut store = SnapshotStore::open_in_memory().unwrap();
        let mut written = OverviewHistory::new();
        let first = written.record_minute_with(far, sample(7, None), far, Prune::CapsOnly);
        store.write_overview(Some(&first), None).unwrap();
        let second = written.record_minute(START, sample(2, None), START + MINUTE_MS);
        store.write_overview(Some(&second), None).unwrap();
        let stored = store.read_overview().unwrap();
        assert_eq!(stored.history, written);
        assert_eq!(stored.history.minutes.len(), 1);
    }

    #[test]
    fn the_store_keeps_the_history_and_the_readings() {
        let mut store = SnapshotStore::open_in_memory().unwrap();
        let mut history = OverviewHistory::new();
        let change = history.record_minute(START, sample(3, Some(5)), START + MINUTE_MS);
        let readings = KindReadings {
            ingresses: kd_api::overview::Reading::Ready {
                value: 18,
                at: START,
                truncated: false,
            },
            ..KindReadings::default()
        };
        store
            .write_overview(Some(&change), Some(&readings))
            .unwrap();
        let change =
            history.record_minute(START + MINUTE_MS, sample(2, None), START + 2 * MINUTE_MS);
        store.write_overview(Some(&change), None).unwrap();
        let stored = store.read_overview().unwrap();
        assert_eq!(stored.history, history);
        assert_eq!(stored.readings, Some(readings));
        assert_eq!(stored.history.hours[&START].restarts, 5);
    }
}
