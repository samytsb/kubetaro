//! Upkeep of the partition store, run by [`super::Engine::tick`]:
//! the journal purge by age and size ([`crate::store::retention`]), and a regular
//! `wal_checkpoint(TRUNCATE)`.
//!
//! The first step runs [`MAINTENANCE_DELAY_MS`] after the engine starts, never during
//! the first display and the first lists. A step that leaves work runs again after
//! [`MAINTENANCE_BUSY_INTERVAL_MS`], otherwise after [`MAINTENANCE_INTERVAL_MS`]. A wall
//! clock that goes back makes both due at once instead of waiting for the old dates.

use kd_api::UnixMillis;
use kd_api::time::DurationMillis;

use crate::store::{JournalLimits, JournalPurge, SnapshotStore, StoreError};

/// Time between the start of the engine and the first purge step.
pub const MAINTENANCE_DELAY_MS: DurationMillis = 60_000;

/// Time between two purge steps when the last one left nothing to do.
pub const MAINTENANCE_INTERVAL_MS: DurationMillis = 10 * 60_000;

/// Time between two purge steps while there is work left.
pub const MAINTENANCE_BUSY_INTERVAL_MS: DurationMillis = 1_000;

/// Time between two `wal_checkpoint(TRUNCATE)`.
pub const CHECKPOINT_INTERVAL_MS: DurationMillis = 5 * 60_000;

/// When the next purge step and the next checkpoint are due.
#[derive(Debug)]
pub(crate) struct Maintenance {
    next_purge_at: UnixMillis,
    next_checkpoint_at: UnixMillis,
    limits: JournalLimits,
}

impl Maintenance {
    /// The upkeep of a store opened at `now`.
    pub(crate) fn new(now: UnixMillis) -> Self {
        Maintenance {
            next_purge_at: now + MAINTENANCE_DELAY_MS,
            next_checkpoint_at: now + MAINTENANCE_DELAY_MS,
            limits: JournalLimits::default(),
        }
    }

    /// Runs what is due at `now` on `store`. Returns the purge step, if one ran.
    pub(crate) fn tick(
        &mut self,
        store: &mut SnapshotStore,
        now: UnixMillis,
        clock_trusted: bool,
    ) -> Result<Option<JournalPurge>, StoreError> {
        let mut purged = None;
        if due(&mut self.next_purge_at, now, MAINTENANCE_INTERVAL_MS) {
            // A failed step waits for the normal interval.
            self.next_purge_at = now + MAINTENANCE_INTERVAL_MS;
            let purge = store.purge_journal_step(now, &self.limits, clock_trusted)?;
            if purge.more {
                self.next_purge_at = now + MAINTENANCE_BUSY_INTERVAL_MS;
            }
            if purge.deleted() > 0 {
                self.next_checkpoint_at = now;
            }
            purged = Some(purge);
        }
        if due(&mut self.next_checkpoint_at, now, CHECKPOINT_INTERVAL_MS) {
            self.next_checkpoint_at = now + CHECKPOINT_INTERVAL_MS;
            store.checkpoint()?;
        }
        Ok(purged)
    }
}

/// Whether `next_at` is due at `now`. A date further than `interval` ahead (the wall
/// clock went back) is brought to `now` first.
fn due(next_at: &mut UnixMillis, now: UnixMillis, interval: DurationMillis) -> bool {
    if *next_at - now > interval {
        *next_at = now;
    }
    now >= *next_at
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{SnapshotBatch, TrackedChange};

    const DAY: i64 = 24 * 60 * 60 * 1_000;

    fn store_with_old_entries(count: u32) -> SnapshotStore {
        let mut store = SnapshotStore::open_in_memory().unwrap();
        let mut batch = SnapshotBatch::new();
        for index in 0..count {
            let key = kd_api::ObjectKey::namespaced(
                kd_api::Kind::ExternalSecret,
                "payments",
                &format!("es-{index}"),
            );
            batch.push_journal(key, 1, TrackedChange::Refreshed { refresh_time: 1 });
        }
        batch.flush(&mut store, 1).unwrap();
        store
    }

    #[test]
    fn the_first_step_waits_then_repeats_while_work_is_left() {
        let start = 30 * DAY;
        let mut store = store_with_old_entries(3);
        let mut maintenance = Maintenance::new(start);
        maintenance.limits.batch_rows = 2;
        assert_eq!(
            maintenance.tick(&mut store, start + 1_000, true).unwrap(),
            None
        );
        let at = start + MAINTENANCE_DELAY_MS;
        let first = maintenance.tick(&mut store, at, true).unwrap().unwrap();
        assert_eq!((first.by_age, first.more), (2, true));
        // Busy: the next step comes after a second, not ten minutes.
        assert_eq!(maintenance.tick(&mut store, at + 500, true).unwrap(), None);
        let at = at + MAINTENANCE_BUSY_INTERVAL_MS;
        let second = maintenance.tick(&mut store, at, true).unwrap().unwrap();
        assert_eq!((second.by_age, second.more), (1, false));
        assert_eq!(
            maintenance
                .tick(&mut store, at + MAINTENANCE_BUSY_INTERVAL_MS, true)
                .unwrap(),
            None
        );
        assert!(store.read_journal().unwrap().is_empty());
    }

    #[test]
    fn a_clock_that_goes_back_does_not_postpone_the_purge() {
        let start = 30 * DAY;
        let mut store = store_with_old_entries(1);
        let mut maintenance = Maintenance::new(start);
        let back = start - 2 * DAY;
        let step = maintenance.tick(&mut store, back, true).unwrap();
        assert!(step.is_some());
    }
}
