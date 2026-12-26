//! When the cluster was watched: a list of [`WatchedSpan`]s, so that every other time can
//! be said ([`kd_api::changes::ChangeGap`]) instead of being drawn as calm.
//!
//! The engine tells at each tick whether its sources are live. Two spans closer than
//! [`QUIET_MS`] are one: the lists read again give what changed meanwhile.

use kd_api::UnixMillis;
use kd_api::changes::{ChangeGap, GapReason};
use serde::{Deserialize, Serialize};

use super::{CHANGES_RETENTION_MS, QUIET_MS};

/// How often the end of the span in progress is written.
const WRITE_EVERY_MS: i64 = 60_000;

/// One time the cluster was watched without a hole.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchedSpan {
    /// Its start.
    pub from: UnixMillis,
    /// Its end so far.
    pub to: UnixMillis,
    /// Why nobody watched just before.
    pub after: GapReason,
}

/// The spans, the oldest first.
#[derive(Debug, Clone)]
pub struct Watched {
    spans: Vec<WatchedSpan>,
    started_at: UnixMillis,
    /// The start of the span written last, and its end then.
    written: Option<(UnixMillis, UnixMillis)>,
}

impl Watched {
    /// The spans of the store, for an engine started at `started_at`.
    pub fn new(mut spans: Vec<WatchedSpan>, started_at: UnixMillis) -> Self {
        spans.sort_by_key(|span| span.from);
        let written = spans.last().map(|span| (span.from, span.to));
        Watched {
            spans,
            started_at,
            written,
        }
    }

    /// The spans, the oldest first.
    pub fn spans(&self) -> &[WatchedSpan] {
        &self.spans
    }

    /// The sources are live at `now`. Returns whether a new span started: something may
    /// have happened just before that nobody saw.
    pub fn note(&mut self, now: UnixMillis) -> bool {
        if let Some(last) = self.spans.last_mut() {
            // A clock set back is still the same time watched.
            if now <= last.to {
                return false;
            }
            if now - last.to <= QUIET_MS {
                last.to = now;
                return false;
            }
        }
        let after = match self.spans.last() {
            // The app was already there: only the connection was missing.
            Some(last) if self.started_at - last.to <= QUIET_MS => GapReason::Offline,
            _ => GapReason::Closed,
        };
        self.spans.push(WatchedSpan {
            from: now,
            to: now,
            after,
        });
        true
    }

    /// The spans to write: the last one when it is due (`force`: when its end moved at
    /// all), or all of them after [`Watched::write_again`].
    pub fn take_writes(&mut self, force: bool) -> Vec<WatchedSpan> {
        let Some(last) = self.spans.last().copied() else {
            return Vec::new();
        };
        let from = match self.written {
            None => 0,
            Some((from, to)) if from == last.from => {
                let due = last.to - to >= WRITE_EVERY_MS || (force && last.to != to);
                if !due {
                    return Vec::new();
                }
                self.spans.len() - 1
            }
            Some(_) => self.spans.len() - 1,
        };
        self.written = Some((last.from, last.to));
        self.spans[from..].to_vec()
    }

    /// The store is a new file, or could not write: every span is to write.
    pub fn write_again(&mut self) {
        self.written = None;
    }

    /// Drops the spans that ended more than 7 days before `now`.
    pub fn prune(&mut self, now: UnixMillis) {
        self.spans
            .retain(|span| span.to >= now - CHANGES_RETENTION_MS);
    }

    /// The gaps between `from` and `to`, the oldest first, with their true ends; the time
    /// before the first span is not one. `now` closes nothing: a gap that lasts has no end.
    pub fn gaps(&self, from: UnixMillis, to: UnixMillis, now: UnixMillis) -> Vec<ChangeGap> {
        let mut gaps = Vec::new();
        for pair in self.spans.windows(2) {
            let (before, after) = (pair[0], pair[1]);
            if after.from > from && before.to < to {
                gaps.push(ChangeGap {
                    from: before.to,
                    to: Some(after.from),
                    reason: after.after,
                });
            }
        }
        if let Some(last) = self.spans.last()
            && now - last.to > QUIET_MS
            && last.to < to
        {
            gaps.push(ChangeGap {
                from: last.to,
                to: None,
                // The page is open: so is the app.
                reason: if self.started_at - last.to <= QUIET_MS {
                    GapReason::Offline
                } else {
                    GapReason::Closed
                },
            });
        }
        gaps
    }

    /// When the cluster was first watched, among what is kept.
    pub fn first(&self) -> Option<UnixMillis> {
        self.spans.first().map(|span| span.from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: i64 = 60_000;
    const HOUR: i64 = 60 * MINUTE;

    #[test]
    fn a_short_hole_is_not_a_gap() {
        let mut watched = Watched::new(Vec::new(), 0);
        assert!(watched.note(10));
        assert!(!watched.note(MINUTE));
        assert!(!watched.note(3 * MINUTE));
        assert_eq!(watched.spans().len(), 1);
        assert!(watched.gaps(0, 4 * MINUTE, 4 * MINUTE).is_empty());
    }

    #[test]
    fn a_lost_connection_and_a_closed_app_are_told_apart() {
        let mut watched = Watched::new(Vec::new(), 0);
        watched.note(0);
        watched.note(MINUTE);
        assert!(watched.note(30 * MINUTE), "back after 29 minutes");
        assert_eq!(watched.spans()[1].after, GapReason::Offline);

        // The app starts again 20 minutes later.
        let mut again = Watched::new(watched.spans().to_vec(), 50 * MINUTE);
        assert!(again.note(50 * MINUTE + 4_000));
        let gaps = again.gaps(0, 60 * MINUTE, 51 * MINUTE);
        assert_eq!(gaps.len(), 2);
        assert_eq!(gaps[0].reason, GapReason::Offline);
        assert_eq!(gaps[1].reason, GapReason::Closed);
        assert_eq!(gaps[1].from, 30 * MINUTE);
        assert_eq!(gaps[1].to, Some(50 * MINUTE + 4_000));
    }

    #[test]
    fn an_app_started_again_at_once_leaves_no_gap() {
        let mut watched = Watched::new(Vec::new(), 0);
        watched.note(0);
        watched.note(MINUTE);
        let mut again = Watched::new(watched.spans().to_vec(), 2 * MINUTE);
        assert!(!again.note(2 * MINUTE + 5));
        assert!(again.gaps(0, 3 * MINUTE, 3 * MINUTE).is_empty());
    }

    #[test]
    fn a_connection_still_missing_is_a_gap_without_an_end() {
        let mut watched = Watched::new(Vec::new(), 0);
        watched.note(0);
        watched.note(MINUTE);
        let gaps = watched.gaps(0, 20 * MINUTE, 20 * MINUTE);
        assert_eq!(gaps.len(), 1);
        assert_eq!((gaps[0].from, gaps[0].to), (MINUTE, None));
        assert_eq!(gaps[0].reason, GapReason::Offline);
    }

    #[test]
    fn the_end_of_the_span_is_written_once_a_minute() {
        let mut watched = Watched::new(Vec::new(), 0);
        watched.note(0);
        let ends =
            |spans: Vec<WatchedSpan>| -> Vec<i64> { spans.iter().map(|span| span.to).collect() };
        assert_eq!(ends(watched.take_writes(false)), [0]);
        watched.note(10_000);
        assert!(watched.take_writes(false).is_empty());
        assert_eq!(ends(watched.take_writes(true)), [10_000]);
        watched.note(80_000);
        assert_eq!(ends(watched.take_writes(false)), [80_000]);
        watched.note(HOUR);
        assert_eq!(ends(watched.take_writes(false)), [HOUR]);
        watched.write_again();
        assert_eq!(ends(watched.take_writes(false)), [80_000, HOUR]);
    }
}
