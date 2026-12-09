//! The change rate of a table, for the highlight rule: above 20 changes per
//! second, no row is highlighted.
//!
//! The rate is driven by the caller's clock (`now` arguments), never by the system
//! clock, so that tests are deterministic.

use std::collections::VecDeque;

use kd_api::UnixMillis;
use kd_api::time::DurationMillis;

/// Changes per second above which rows are not highlighted.
pub const HIGHLIGHT_MAX_CHANGES_PER_SECOND: u32 = 20;

/// Length of the sliding window.
const WINDOW_MS: DurationMillis = 1_000;

/// Counts row changes over the last second.
#[derive(Debug, Clone, Default)]
pub struct ChangeRate {
    /// Changes recorded at each time, oldest first, all inside the window.
    recent: VecDeque<(UnixMillis, u32)>,
    /// Sum of the counts in `recent`.
    total: u64,
}

impl ChangeRate {
    /// A rate with no change.
    pub fn new() -> Self {
        ChangeRate::default()
    }

    /// Records `count` changes at `now` and forgets changes older than one second.
    /// Call it with `count: 0` to let old changes expire.
    ///
    /// If the clock goes back, the window starts again from `now`.
    pub fn record(&mut self, count: u32, now: UnixMillis) {
        let clock_went_back = self.recent.back().is_some_and(|(at, _)| *at > now);
        if clock_went_back {
            self.recent.clear();
            self.total = 0;
        }
        self.forget_before(now.saturating_sub(WINDOW_MS));
        if count > 0 {
            self.add(count, now);
        }
    }

    /// Whether changed rows may be highlighted: at most
    /// [`HIGHLIGHT_MAX_CHANGES_PER_SECOND`] changes in the last second.
    pub fn allows_highlight(&self) -> bool {
        self.total <= u64::from(HIGHLIGHT_MAX_CHANGES_PER_SECOND)
    }

    /// Drops the entries recorded at or before `limit`.
    fn forget_before(&mut self, limit: UnixMillis) {
        while let Some(&(at, count)) = self.recent.front() {
            if at > limit {
                break;
            }
            self.recent.pop_front();
            self.total = self.total.saturating_sub(u64::from(count));
        }
    }

    /// Adds changes at `now`, merged with the last entry when it has the same time.
    fn add(&mut self, count: u32, now: UnixMillis) {
        match self.recent.back_mut() {
            Some((at, recorded)) if *at == now => *recorded = recorded.saturating_add(count),
            _ => self.recent.push_back((now, count)),
        }
        self.total = self.total.saturating_add(u64::from(count));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn twenty_changes_per_second_still_highlight() {
        let mut rate = ChangeRate::new();
        for step in 0..20 {
            rate.record(1, 1_000 + step * 10);
        }
        assert_eq!(rate.total, 20);
        assert!(rate.allows_highlight());
        rate.record(1, 1_300);
        assert!(!rate.allows_highlight());
    }

    #[test]
    fn old_changes_expire_after_one_second() {
        let mut rate = ChangeRate::new();
        rate.record(50, 1_000);
        assert!(!rate.allows_highlight());
        rate.record(0, 1_999);
        assert!(!rate.allows_highlight());
        rate.record(0, 2_000);
        assert_eq!(rate.total, 0);
        assert!(rate.allows_highlight());
    }

    #[test]
    fn clock_going_back_restarts_the_window() {
        let mut rate = ChangeRate::new();
        rate.record(50, 10_000);
        rate.record(1, 5_000);
        assert_eq!(rate.total, 1);
    }
}
