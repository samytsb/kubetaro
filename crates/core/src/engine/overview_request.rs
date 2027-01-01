//! The overview of the engine: the sampler (always on) and the subscription of the UI
//! ([`kd_api::Command::SubscribeOverview`]).
//!
//! - Every tick gives the sampler a chance to close its minute; a closed minute is
//!   written to the store at once (one small transaction per minute, with the readings
//!   when they changed). A failed write is logged and the history stays in memory: it
//!   never sends the engine to memory-only mode. The readings are written again with the
//!   next minute.
//! - Every tick also tells the sampler its wall clock (a jump starts the grace period
//!   that prunes nothing, even before the host detects the wake-up) and whether the
//!   counter sources this session watches are live (a minute without them for a real part
//!   of it is not recorded, see [`crate::overview::counter_sources_live`]; a scope only read
//!   from the snapshot, or whose watch the host stopped, is not one of them).
//! - While subscribed, the summary is sent when it changed, at most every
//!   [`OVERVIEW_SUMMARY_INTERVAL_MS`]; the series at once, then each time a minute
//!   closes (and when the range changes).

use kd_api::overview::{OVERVIEW_SUMMARY_INTERVAL_MS, OverviewRange, OverviewSummary};
use kd_api::time::is_due;
use kd_api::{Scope, UnixMillis};

use super::Engine;
use crate::overview::{
    Probe, ProbeOutcome, Sampler, build_series, build_summary, counter_sources_live, gauges,
};
use crate::store::{SnapshotStore, StoredOverview};

/// The sampler and the subscription.
#[derive(Debug)]
pub(crate) struct Overview {
    pub(crate) sampler: Sampler,
    subscription: Option<Subscription>,
}

#[derive(Debug)]
struct Subscription {
    range: OverviewRange,
    summary_sent_at: Option<UnixMillis>,
    /// The last summary sent, with `at` set to 0 (to compare).
    last_summary: Option<OverviewSummary>,
    series_due: bool,
}

impl Subscription {
    /// Whether the summary may be sent again at `now`.
    fn summary_due(&self, now: UnixMillis) -> bool {
        is_due(self.summary_sent_at, now, OVERVIEW_SUMMARY_INTERVAL_MS)
    }
}

impl Overview {
    /// The overview of an engine started at `now`, with the history of `store`.
    pub(crate) fn new(store: Option<&SnapshotStore>, now: UnixMillis) -> Self {
        let mut sampler = Sampler::new(now);
        let stored = store.map(SnapshotStore::read_overview);
        match stored {
            Some(Ok(stored)) => sampler.load(stored, now),
            Some(Err(error)) => {
                tracing::warn!(code = error.code().as_str(), "overview history unreadable");
                sampler.load(StoredOverview::default(), now);
            }
            None => {}
        }
        Overview {
            sampler,
            subscription: None,
        }
    }
}

impl Engine {
    /// Subscribes to the overview with `range`: both events are sent at the next tick.
    pub(super) fn subscribe_overview(&mut self, range: OverviewRange) {
        self.overview.subscription = Some(Subscription {
            range,
            summary_sent_at: None,
            last_summary: None,
            series_due: true,
        });
    }

    /// Stops the overview events.
    pub(super) fn unsubscribe_overview(&mut self) {
        self.overview.subscription = None;
        self.outbox.clear_overview();
    }

    /// Puts what a periodic reading of the live host gave into the overview (and into
    /// the issue list, which reads the same readings, the seats of the Nodes, and what
    /// changed).
    /// The issue list recomputes only when a reading it reads changed what it says
    /// (not its time).
    pub fn apply_overview_reading(&mut self, outcome: &ProbeOutcome) {
        if outcome.probe == Probe::Nodes {
            self.fleet.tracker.nodes(outcome);
        }
        self.note_changes_of_reading(outcome);
        let before = crate::issues::IssueReadings::of(self.overview.sampler.readings());
        if self.overview.sampler.apply_outcome(outcome)
            && crate::issues::IssueReadings::of(self.overview.sampler.readings()) != before
        {
            self.issues.tracker.note_readings();
        }
    }

    /// The overview sampler (tests, diagnostics).
    pub fn overview_sampler(&self) -> &Sampler {
        &self.overview.sampler
    }

    /// Closes the minute when due and writes it; sends what the subscription is due.
    pub(super) fn tick_overview(&mut self, now: UnixMillis) {
        let sources_live = counter_sources_live(&self.state, |scope| self.watches.is_seen(scope));
        self.overview.sampler.watch_clock(now);
        let was_observed = self.overview.sampler.open_minute_observed();
        self.overview.sampler.note_sources(sources_live, now);
        if was_observed != self.overview.sampler.open_minute_observed()
            && let Some(subscription) = self.overview.subscription.as_mut()
        {
            // The open minute has a count on the page, or has none any more.
            subscription.series_due = true;
        }
        // The gauges walk the ExternalSecrets: only when something is due.
        let due = self.overview.sampler.minute_due(now)
            || self
                .overview
                .subscription
                .as_ref()
                .is_some_and(|subscription| {
                    subscription.series_due || subscription.summary_due(now)
                });
        if !due {
            return;
        }
        let just_lost = |scope: &Scope| self.watches.is_just_lost(scope, now);
        let gauges = gauges(&self.state, &self.overview.sampler, just_lost, now);
        if let Some(closed) = self.overview.sampler.tick(now, &gauges) {
            // The minute that opens starts with the sources as they are now.
            self.overview.sampler.note_sources(sources_live, now);
            self.write_overview(closed.change.as_ref(), closed.readings.as_ref());
            if let Some(subscription) = self.overview.subscription.as_mut() {
                subscription.series_due = true;
            }
        }
        let generation = self.generation();
        let Some(subscription) = self.overview.subscription.as_mut() else {
            return;
        };
        if subscription.series_due {
            subscription.series_due = false;
            let series = build_series(subscription.range, &self.overview.sampler, &gauges, now);
            self.outbox.send_overview_series(generation, series);
        }
        if !subscription.summary_due(now) {
            return;
        }
        let summary = build_summary(&self.state, &self.overview.sampler, now);
        let comparable = OverviewSummary {
            at: 0,
            ..summary.clone()
        };
        subscription.summary_sent_at = Some(now);
        if subscription.last_summary.as_ref() == Some(&comparable) {
            return;
        }
        subscription.last_summary = Some(comparable);
        self.outbox.send_overview_summary(generation, summary);
    }

    /// Writes the readings when they changed (at shutdown: the last minute is not
    /// closed, its counters are lost).
    pub(super) fn flush_overview(&mut self) {
        if let Some(readings) = self.overview.sampler.take_changed_readings() {
            self.write_overview(None, Some(&readings));
        }
    }

    fn write_overview(
        &mut self,
        change: Option<&crate::store::HistoryChange>,
        readings: Option<&kd_api::overview::KindReadings>,
    ) {
        let Some(store) = self.persistence.store_mut() else {
            return;
        };
        if let Err(error) = store.write_overview(change, readings) {
            tracing::warn!(code = error.code().as_str(), "overview history not written");
            if readings.is_some() {
                self.overview.sampler.note_readings_unwritten();
            }
        }
    }
}
