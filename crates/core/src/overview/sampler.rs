//! The sampler: counters of the open minute, filled delta by delta by the engine, and
//! closed into the history once per minute.
//!
//! - **Restarts**: the increase of the `restartCount` total of each Pod between two
//!   observations by a watch ([`super::PodTracker::observe`]).
//! - **Successful syncs**: each new `status.refreshTime` of an ExternalSecret (the
//!   [`TrackedChange::Refreshed`] of the journal) dated after the counting reference (the
//!   engine start, see below): a sync first seen after a restart happened while nobody
//!   watched, and is not counted.
//! - **Warnings and failed syncs**: the increase of the `count` of each Warning Event
//!   between two observations; a Warning Event first seen counts its `count` when it
//!   was created after the counting reference (the engine start, see below), 1 when
//!   only its last occurrence was, 0 otherwise. Warning Events about an ExternalSecret
//!   are its failed syncs (ESO emits one, or increments one, per failed reconcile).
//!   Both Event watches deliver the same Event: a baseline never goes down for the same
//!   Event (same uid), so a late copy counts nothing twice; an Event created again under
//!   the same name (another uid) starts a new baseline.
//! - **Gauges** (Pods by status, failing ExternalSecrets, ready nodes, pending claims)
//!   are read when the minute closes; a gauge whose source is not live (or a reading
//!   older than [`READING_MAX_AGE_MS`]) is left out of the sample.
//!
//! Baselines live in memory only: after a restart the first observation of each object
//! sets them, so nothing that happened while the app was closed is counted in the
//! minute it reopens. The same holds after a gap of the open app ([`Sampler::note_wake`]
//! for a wake-up or a clock jump, and the engine when a Pod, Event or ExternalSecret scope
//! comes back after [`HOLE_MS`] or more): the Pod restart baselines are dropped, the Event
//! baselines forgotten, and the counting references moved to now, so the restarts, the
//! Warning Events and the syncs of the gap never land in the minute the watches come back.
//! After a shorter gap (a watch that ended, its list read again at once) the baselines stay:
//! what happened meanwhile is counted once, in the minute the new list is read.
//!
//! Warning Event baselines are capped ([`MAX_EVENT_BASELINES`]): when the cap is
//! reached, the baselines not seen for [`EVENT_BASELINE_MAX_AGE_MS`] are dropped, and
//! all of them when that is not enough; the counting reference then moves to now, so a
//! rebuilt baseline adds no past occurrence.
//!
//! **Covered minutes.** A minute is recorded only when its counter sources were live but for
//! less than [`HOLE_MS`] in all ([`Sampler::note_sources`], see
//! [`super::counter_sources_live`]): no Pod or Event scope watched in the session still
//! read from the snapshot or possibly stale, and at least one of them live. A scope
//! only read from the snapshot, or whose watch the host stopped (its namespace left the
//! plan), is not a source; the time before the app was opened counts as without them. Any
//! other minute is not recorded, its counters are dropped, and it stays uncovered (`covered`
//! 0, hatched like a minute the app was closed), never a measured zero. So does the minute
//! where a source comes back after a longer gap: what happened in the gap is not known.
//!
//! **Clock.** For [`GRACE_MS`] after the start, a wake-up, or a wall clock that moved
//! more than [`CLOCK_JUMP_MS`] between two ticks, minutes are recorded but only the
//! caps prune the history ([`Prune::CapsOnly`]): a clock that jumps and comes back
//! within that time loses no row. The rows recorded from the hour of the first forward
//! jump on may be dated in the future: once the clock is back before it, they are
//! dropped when the grace period is over. Rows recorded before are never dropped for
//! being in the future, so a clock set back (a test date, a VM restored with an old
//! clock) deletes nothing; they only stay hidden until the clock reaches them again.
//! Known limits: a clock that stays ahead longer than the grace period prunes the real
//! rows as too old; after a forward jump that is real (a sleep), a clock set back later
//! drops the rows recorded since that hour and dated after it; the jump is not
//! remembered across a restart (rows recorded ahead then stay until the clock reaches
//! them).

use std::collections::HashMap;

use kd_api::overview::{KindReadings, PodCounts, Reading};
use kd_api::{Kind, ObjectKey, UnixMillis};

use super::pods::{PodTracker, key_hash};
use super::probe::{ProbeOutcome, apply_outcome};
use crate::model::event::EventType;
use crate::model::{EventCompact, Uid};
use crate::store::TrackedChange;
use crate::store::overview::{
    HOUR_MS, HistoryChange, MINUTE_MS, OverviewHistory, Prune, Sample, StoredOverview, hour_start,
    minute_start,
};

/// A reading older than this is not a gauge of the minute.
pub const READING_MAX_AGE_MS: i64 = 10 * 60_000;

/// Most Warning Event baselines kept (Events are capped by the engine far below).
pub const MAX_EVENT_BASELINES: usize = 50_000;

/// A Warning Event baseline not seen for this long may be dropped when the cap is
/// reached: twice the default Event TTL of the API server (1 hour).
pub const EVENT_BASELINE_MAX_AGE_MS: i64 = 2 * HOUR_MS;

/// Sources that were not live for this long in a minute, all in all, leave it without a count.
pub const HOLE_MS: i64 = 15_000;

/// How long the history is only capped after the start, a wake-up or a clock jump.
pub const GRACE_MS: i64 = 10 * MINUTE_MS;

/// A wall clock that moves more than this between two engine ticks (either way)
/// jumped, or the system slept: the engine ticks several times a second.
pub const CLOCK_JUMP_MS: i64 = 2 * MINUTE_MS;

/// The baseline of a Warning Event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct EventBaseline {
    /// The uid of the Event (an Event created again under the same name has another).
    uid: [u8; 16],
    /// The highest `count` seen.
    count: u32,
    /// When it was last seen.
    seen_at: UnixMillis,
}

/// The gauges the engine reads from its state when a minute closes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Gauges {
    /// Pods by status, when the Pod list is live.
    pub pods: Option<PodCounts>,
    /// Failing ExternalSecrets, when their list is live.
    pub eso_failing: Option<u32>,
}

/// A minute that closed: what to write to the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MinuteClosed {
    /// The minute and its hour; `None` for a minute that is not recorded.
    pub change: Option<HistoryChange>,
    /// The readings, when they changed since the last write.
    pub readings: Option<KindReadings>,
}

/// The counters of the open minute, the baselines, the history and the readings.
#[derive(Debug, Clone)]
pub struct Sampler {
    /// A sync counts when it is dated after this: the start, or the end of the last gap of an
    /// ExternalSecret watch.
    syncs_from: UnixMillis,
    /// A Warning Event first seen counts its occurrences after this: the start, or the
    /// last time baselines were forgotten (a gap, the cap).
    events_from: UnixMillis,
    open_minute: UnixMillis,
    /// Counters of the open minute (gauges are read when it closes).
    open: Sample,
    /// The counter sources were not live for a real part of the open minute: it is not
    /// recorded.
    open_unobserved: bool,
    /// How long they were not, in the open minute.
    dark_ms: i64,
    /// Until when this is known, and whether they were live then.
    looked: (UnixMillis, bool),
    /// Whether they were live once in the open minute; `None` while nothing was said of them.
    were_read: Option<bool>,
    pods: PodTracker,
    /// Warning Event key hash to its baseline.
    events: HashMap<u64, EventBaseline>,
    history: OverviewHistory,
    readings: KindReadings,
    readings_changed: bool,
    /// Until this time, only the caps prune the history.
    grace_until: UnixMillis,
    /// The start of the hour of the first forward clock jump the clock has not come
    /// back from: the rows from it on may be dated in the future (a whole hour, so that
    /// its hour row goes with its minutes).
    ahead_from: Option<UnixMillis>,
    /// The wall clock of the last engine tick.
    last_tick: Option<UnixMillis>,
}

impl Sampler {
    /// A sampler started at `now`, with an empty history.
    pub fn new(now: UnixMillis) -> Self {
        Sampler {
            syncs_from: now,
            events_from: now,
            open_minute: minute_start(now),
            open: Sample::default(),
            open_unobserved: false,
            // The app was closed before.
            dark_ms: now - minute_start(now),
            looked: (now, true),
            were_read: None,
            pods: PodTracker::new(),
            events: HashMap::new(),
            history: OverviewHistory::new(),
            readings: KindReadings::default(),
            readings_changed: false,
            // The clock of a start is not proven yet.
            grace_until: now + GRACE_MS,
            ahead_from: None,
            last_tick: None,
        }
    }

    /// Takes the history and the readings of the store, pruned at `now`.
    pub fn load(&mut self, stored: StoredOverview, now: UnixMillis) {
        self.history = stored.history;
        self.history.prune_with(now, self.prune_at(now));
        if let Some(readings) = stored.readings {
            self.readings = readings;
        }
    }

    /// The Pod counts and baselines.
    pub fn pods(&self) -> &PodTracker {
        &self.pods
    }

    /// The Pod counts and baselines, to update.
    pub fn pods_mut(&mut self) -> &mut PodTracker {
        &mut self.pods
    }

    /// Adds restarts to the open minute.
    pub fn note_restarts(&mut self, restarts: u32) {
        self.open.restarts = self.open.restarts.saturating_add(restarts);
    }

    /// Counts the new `refreshTime` values of an ExternalSecret change.
    pub fn note_external_secret_changes(&mut self, changes: &[TrackedChange]) {
        for change in changes {
            if let TrackedChange::Refreshed { refresh_time } = change
                && *refresh_time >= self.syncs_from
            {
                self.open.syncs_succeeded = self.open.syncs_succeeded.saturating_add(1);
            }
        }
    }

    /// Counts the new occurrences of a Warning Event seen at `now` (call it before the
    /// engine stores the Event).
    pub fn note_event(&mut self, event: &EventCompact, now: UnixMillis) {
        if event.event_type != EventType::Warning {
            return;
        }
        let count = event.count.max(1);
        let hash = key_hash(&event.meta.key(Kind::Event));
        let uid = event.meta.uid.0;
        if !self.events.contains_key(&hash) && self.events.len() >= MAX_EVENT_BASELINES {
            self.make_room(now);
        }
        let previous = self
            .events
            .get(&hash)
            .filter(|baseline| baseline.uid == uid)
            .map(|baseline| baseline.count);
        let occurrences = match previous {
            Some(previous) => count.saturating_sub(previous),
            None => {
                // A reference after now (the clock went back) would count nothing.
                let from = self.events_from.min(now);
                let first = event.first_at.unwrap_or(event.meta.created_at);
                if first >= from {
                    count
                } else if event.sort_time() >= from {
                    1
                } else {
                    0
                }
            }
        };
        self.events.insert(
            hash,
            EventBaseline {
                uid,
                count: previous.map_or(count, |previous| previous.max(count)),
                seen_at: now,
            },
        );
        self.open.warnings = self.open.warnings.saturating_add(occurrences);
        if event.involved.kind.as_str() == Kind::ExternalSecret.as_str() {
            self.open.syncs_failed = self.open.syncs_failed.saturating_add(occurrences);
        }
    }

    /// The baselines are at their cap: drops those not seen for
    /// [`EVENT_BASELINE_MAX_AGE_MS`], every one when that is not enough. An Event whose
    /// baseline is gone counts no past occurrence when it is seen again.
    fn make_room(&mut self, now: UnixMillis) {
        self.events
            .retain(|_, baseline| now - baseline.seen_at <= EVENT_BASELINE_MAX_AGE_MS);
        if self.events.len() >= MAX_EVENT_BASELINES {
            self.events.clear();
        }
        self.events_from = now;
    }

    /// Forgets a deleted Event of uid `uid`. A late deletion of an Event since created
    /// again under the same name (another uid) keeps the baseline of the new one; a
    /// missing uid (fixtures, an object that did not decode) matches any uid.
    pub fn forget_event(&mut self, key: &ObjectKey, uid: Uid) {
        let hash = key_hash(key);
        let matches = self.events.get(&hash).is_some_and(|baseline| {
            baseline.uid == Uid::NIL.0 || uid == Uid::NIL || baseline.uid == uid.0
        });
        if matches {
            self.events.remove(&hash);
        }
    }

    /// Forgets every baseline (a new state is installed).
    pub fn clear_baselines(&mut self) {
        self.pods.clear();
        self.events.clear();
    }

    /// Forgets the Warning Event baselines after a gap of the Event watches: an Event
    /// seen again counts only its occurrences from `now` on.
    pub fn restart_event_counting(&mut self, now: UnixMillis) {
        self.events.clear();
        self.events_from = now;
    }

    /// An ExternalSecret watch comes back after a gap: only the syncs from `now` on count.
    pub fn restart_sync_counting(&mut self, now: UnixMillis) {
        self.syncs_from = now;
    }

    /// The system woke up or the wall clock jumped at `now`: no restart, no Warning Event and
    /// no sync of the gap is counted when the watches come back, the open minute is not
    /// recorded, and only the caps prune the history for [`GRACE_MS`].
    pub fn note_wake(&mut self, now: UnixMillis) {
        self.pods.drop_baselines();
        self.restart_event_counting(now);
        self.restart_sync_counting(now);
        self.open_unobserved = true;
        self.grace_until = now + GRACE_MS;
    }

    /// Notes the wall clock of an engine tick: one that moved more than
    /// [`CLOCK_JUMP_MS`] since the previous tick (either way) starts a grace period, so
    /// a jump seen before the wake-up detection deletes no row. A forward one also marks
    /// where rows may start to be dated in the future.
    pub fn watch_clock(&mut self, now: UnixMillis) {
        if let Some(last) = self.last_tick
            && now.abs_diff(last) > CLOCK_JUMP_MS.unsigned_abs()
        {
            self.grace_until = now + GRACE_MS;
            if now > last {
                self.ahead_from.get_or_insert(hour_start(now));
            }
        }
        self.last_tick = Some(now);
    }

    /// Notes whether the counter sources are live at an engine tick: the time since the last
    /// one is without them when they are missing at either end.
    pub fn note_sources(&mut self, live: bool, now: UnixMillis) {
        let (looked, was_live) = self.looked;
        let until = now.min(self.open_minute + MINUTE_MS);
        if !(live && was_live) {
            self.dark_ms += (until - looked.max(self.open_minute)).max(0);
        }
        self.open_unobserved |= self.dark_ms >= HOLE_MS;
        self.looked = (until, live);
        self.were_read = Some(live || self.were_read == Some(true));
    }

    /// A source comes back after a gap whose counts are lost: the open minute is not recorded.
    pub fn note_hole(&mut self) {
        self.open_unobserved = true;
    }

    /// Whether `now` is in the grace period, when only the caps prune the history.
    pub fn in_grace(&self, now: UnixMillis) -> bool {
        now < self.grace_until
    }

    fn prune_at(&self, now: UnixMillis) -> Prune {
        if self.in_grace(now) {
            Prune::CapsOnly
        } else {
            Prune::Full {
                future_from: self.ahead_from,
            }
        }
    }

    /// Puts a probe outcome into the readings; returns whether they changed.
    pub fn apply_outcome(&mut self, outcome: &ProbeOutcome) -> bool {
        let changed = apply_outcome(&mut self.readings, outcome);
        self.readings_changed |= changed;
        changed
    }

    /// The last readings.
    pub fn readings(&self) -> &KindReadings {
        &self.readings
    }

    /// The readings when they changed since the last call (to write them).
    pub fn take_changed_readings(&mut self) -> Option<KindReadings> {
        std::mem::take(&mut self.readings_changed).then(|| self.readings.clone())
    }

    /// The readings taken last could not be written: they are to write again.
    pub fn note_readings_unwritten(&mut self) {
        self.readings_changed = true;
    }

    /// The closed minutes and hours.
    pub fn history(&self) -> &OverviewHistory {
        &self.history
    }

    /// Start of the open minute.
    pub fn open_minute(&self) -> UnixMillis {
        self.open_minute
    }

    /// Whether the open minute is observed so far (it will be recorded when it closes): not
    /// before its sources were live in it.
    pub fn open_minute_observed(&self) -> bool {
        !self.open_unobserved && self.were_read != Some(false)
    }

    /// The open minute as a sample: its counters so far and the gauges of now. A minute
    /// that is not observed has no counter and no minute.
    pub fn open_sample(&self, gauges: &Gauges, now: UnixMillis) -> Sample {
        let is_observed = self.open_minute_observed();
        let mut sample = if is_observed {
            self.open
        } else {
            Sample::default()
        };
        sample.minutes = u32::from(is_observed);
        sample.pods = gauges.pods;
        sample.eso_failing = gauges.eso_failing;
        sample.eso_failing_minutes = u32::from(gauges.eso_failing.is_some_and(|count| count > 0));
        if let Some((ready, total)) = self.node_gauge(now) {
            sample.nodes_ready = Some(ready);
            sample.nodes_total = Some(total);
        }
        sample.pvc_pending = self.claim_gauge(now);
        sample
    }

    /// Whether `now` is in another minute than the open one ([`Sampler::tick`] closes
    /// it).
    pub fn minute_due(&self, now: UnixMillis) -> bool {
        minute_start(now) != self.open_minute
    }

    /// Closes the open minute when `now` is in another one (a minute with nothing in it
    /// is still a sampled minute; minutes the engine never ticked, and minutes whose
    /// counter sources were not live, have no sample: `change` is `None`).
    pub fn tick(&mut self, now: UnixMillis, gauges: &Gauges) -> Option<MinuteClosed> {
        let minute = minute_start(now);
        if minute == self.open_minute {
            return None;
        }
        let change = self.open_minute_observed().then(|| {
            let sample = self.open_sample(gauges, now);
            let prune = self.prune_at(now);
            let change = self
                .history
                .record_minute_with(self.open_minute, sample, now, prune);
            // Back before the jump: the rows recorded ahead are gone, later rows are not
            // dated ahead.
            if matches!(prune, Prune::Full { .. })
                && self.ahead_from.is_some_and(|from| minute_start(now) < from)
            {
                self.ahead_from = None;
            }
            change
        });
        self.open_minute = minute;
        self.open = Sample::default();
        self.open_unobserved = false;
        self.dark_ms = 0;
        self.were_read = None;
        Some(MinuteClosed {
            change,
            readings: self.take_changed_readings(),
        })
    }

    fn node_gauge(&self, now: UnixMillis) -> Option<(u32, u32)> {
        match &self.readings.nodes {
            Reading::Ready { value, at, .. } if now - at <= READING_MAX_AGE_MS => {
                Some((value.ready, value.total()))
            }
            _ => None,
        }
    }

    fn claim_gauge(&self, now: UnixMillis) -> Option<u32> {
        match &self.readings.persistent_volume_claims {
            Reading::Ready { value, at, .. } if now - at <= READING_MAX_AGE_MS => {
                Some(value.pending)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use kd_api::overview::NodeCounts;

    use super::*;
    use crate::model::Sym;
    use crate::model::event::InvolvedObject;
    use crate::overview::probe::{Probe, ProbeResult, ProbeValue};

    const START: UnixMillis = 1_000 * 3_600_000 + 30_000;
    const MINUTE: i64 = 60_000;

    fn warning(name: &str, kind: &str, count: u32, first_at: UnixMillis) -> EventCompact {
        let mut event = EventCompact {
            event_type: EventType::Warning,
            involved: InvolvedObject {
                kind: Sym::new(kind),
                name: Sym::new("db"),
                ..Default::default()
            },
            count,
            first_at: Some(first_at),
            last_at: Some(first_at),
            ..Default::default()
        };
        event.meta.name = Sym::new(name);
        event.meta.namespace = Some(Sym::new("payments"));
        event
    }

    #[test]
    fn a_minute_closes_with_its_counters_and_gauges() {
        let mut sampler = Sampler::new(START);
        sampler.note_restarts(3);
        sampler.note_restarts(2);
        sampler.note_external_secret_changes(&[
            TrackedChange::Refreshed {
                refresh_time: START + 1,
            },
            // A sync that happened before the start (seen at reopening).
            TrackedChange::Refreshed {
                refresh_time: START - MINUTE,
            },
        ]);
        sampler.apply_outcome(&ProbeOutcome {
            probe: Probe::Nodes,
            at: START,
            result: ProbeResult::Ready {
                value: ProbeValue::Nodes {
                    counts: NodeCounts {
                        ready: 9,
                        not_ready: 1,
                        scheduling_disabled: 0,
                        not_ready_nodes: vec!["node-9".to_string()],
                    },
                    rows: Vec::new(),
                },
                truncated: false,
            },
        });
        let gauges = Gauges {
            pods: Some(PodCounts {
                running: 7,
                ..PodCounts::default()
            }),
            eso_failing: Some(1),
        };
        assert!(sampler.tick(START + 10_000, &gauges).is_none());
        let closed = sampler
            .tick(START + MINUTE, &gauges)
            .expect("a minute closes");
        let (minute, sample) = closed.change.expect("recorded").minute;
        assert_eq!(minute, START - 30_000);
        assert_eq!(sample.restarts, 5);
        assert_eq!(sample.syncs_succeeded, 1);
        assert_eq!(sample.nodes_ready, Some(9));
        assert_eq!(sample.nodes_total, Some(10));
        assert_eq!(sample.eso_failing_minutes, 1);
        assert_eq!(sample.pods.map(|pods| pods.running), Some(7));
        assert!(closed.readings.is_some(), "the new readings are written");
        // The next minute starts empty; old readings are no gauge.
        let later = START + 20 * MINUTE;
        let closed = sampler.tick(later, &Gauges::default()).unwrap();
        let change = closed.change.expect("recorded");
        assert_eq!(change.minute.1.restarts, 0);
        assert_eq!(change.minute.1.nodes_ready, None);
        assert!(closed.readings.is_none());
        assert_eq!(sampler.history().minutes.len(), 2);
    }

    #[test]
    fn warning_occurrences_are_counted_from_their_baseline() {
        let mut sampler = Sampler::new(START);
        // Seen first, created before the start: no occurrence.
        sampler.note_event(&warning("old", "Pod", 40, START - MINUTE), START);
        // Created after the start: all its occurrences.
        sampler.note_event(&warning("new", "ExternalSecret", 2, START + 1), START);
        // The old one occurs twice more.
        sampler.note_event(&warning("old", "Pod", 42, START - MINUTE), START);
        // The same version again (the second Event watch): nothing.
        sampler.note_event(&warning("old", "Pod", 42, START - MINUTE), START);
        let mut normal = warning("normal", "Pod", 5, START + 1);
        normal.event_type = EventType::Normal;
        sampler.note_event(&normal, START);
        let closed = sampler.tick(START + MINUTE, &Gauges::default()).unwrap();
        let sample = closed.change.expect("recorded").minute.1;
        assert_eq!(sample.warnings, 4);
        assert_eq!(sample.syncs_failed, 2);
    }

    /// The warnings and failed syncs counted in the open minute.
    fn counted(sampler: &Sampler) -> (u32, u32) {
        let sample = sampler.open_sample(&Gauges::default(), START);
        (sample.warnings, sample.syncs_failed)
    }

    fn with_uid(mut event: EventCompact, uid: u8) -> EventCompact {
        event.meta.uid = crate::model::uid::Uid([uid; 16]);
        event
    }

    #[test]
    fn a_late_copy_never_lowers_a_baseline() {
        let mut sampler = Sampler::new(START);
        let failing = |count| with_uid(warning("db.1", "ExternalSecret", count, START - MINUTE), 1);
        // Created before the start: the first copy sets the baseline.
        sampler.note_event(&failing(2), START);
        // ESO watch: one more failure.
        sampler.note_event(&failing(3), START + 1);
        // The Warning watch delivers the older version late, then the newer one.
        sampler.note_event(&failing(2), START + 2);
        sampler.note_event(&failing(3), START + 3);
        // ESO watch: one more failure.
        sampler.note_event(&failing(4), START + 4);
        assert_eq!(counted(&sampler), (2, 2));
        // The Event is created again under the same name (another uid), after the
        // start: its occurrence counts, from a new baseline.
        let again = |count| with_uid(warning("db.1", "ExternalSecret", count, START + 5), 2);
        sampler.note_event(&again(1), START + 5);
        sampler.note_event(&again(2), START + 6);
        assert_eq!(counted(&sampler), (4, 4));
    }

    #[test]
    fn a_late_deletion_of_an_older_uid_keeps_the_new_baseline() {
        let mut sampler = Sampler::new(START);
        let key = ObjectKey::namespaced(Kind::Event, "payments", "db.1");
        let old = with_uid(warning("db.1", "ExternalSecret", 3, START - MINUTE), 1);
        sampler.note_event(&old, START);
        // Created again under the same name after the start: one occurrence.
        let again = |count| with_uid(warning("db.1", "ExternalSecret", count, START + 5), 2);
        sampler.note_event(&again(1), START + 5);
        assert_eq!(counted(&sampler), (1, 1));
        // The other Event watch delivers the deletion of the old uid late.
        sampler.forget_event(&key, old.meta.uid);
        // The new Event occurs once more: one occurrence, not its whole count again.
        sampler.note_event(&again(2), START + 6);
        assert_eq!(counted(&sampler), (2, 2));
        // Its own deletion forgets it; so does one without a uid.
        sampler.forget_event(&key, again(2).meta.uid);
        assert!(sampler.events.is_empty());
        sampler.note_event(&again(2), START + 7);
        sampler.forget_event(&key, crate::model::Uid::NIL);
        assert!(sampler.events.is_empty());
    }

    #[test]
    fn stale_baselines_make_room_at_the_cap() {
        let mut sampler = Sampler::new(START);
        let old = START - MINUTE;
        for index in 0..MAX_EVENT_BASELINES - 1 {
            sampler.note_event(&warning(&format!("old.{index}"), "Pod", 3, old), START);
        }
        let later = START + 3 * HOUR_MS;
        // A failing ExternalSecret, seen a minute before the cap is reached.
        let recent = |count| warning("recent", "ExternalSecret", count, START + 1);
        sampler.note_event(&recent(5), later - MINUTE);
        assert_eq!(counted(&sampler), (5, 5));
        // The old baselines are stale: they make room, the recent one stays.
        sampler.note_event(&warning("new", "Pod", 1, later), later);
        assert_eq!(sampler.events.len(), 2);
        assert_eq!(counted(&sampler), (6, 5));
        sampler.note_event(&recent(6), later + 1);
        assert_eq!(counted(&sampler), (7, 6));
        // An old Event seen again counts its new occurrence only.
        let mut again = warning("old.7", "Pod", 4, old);
        again.last_at = Some(later + 1);
        sampler.note_event(&again, later + 1);
        assert_eq!(counted(&sampler), (8, 6));
    }

    #[test]
    fn a_full_set_of_fresh_baselines_is_rebuilt_without_counting_the_past() {
        let mut sampler = Sampler::new(START);
        let created = START + 1;
        for index in 0..MAX_EVENT_BASELINES {
            sampler.note_event(
                &warning(&format!("w.{index}"), "Pod", 3, created),
                START + 10,
            );
        }
        sampler.tick(START + MINUTE, &Gauges::default());
        assert_eq!(counted(&sampler), (0, 0));
        // Every baseline was seen a minute ago: the cap clears them all.
        let now = START + 2 * MINUTE;
        sampler.note_event(&warning("x", "Pod", 1, now), now);
        assert_eq!(sampler.events.len(), 1);
        // A known Event occurs once more: one occurrence, not its whole count again.
        let mut again = warning("w.0", "Pod", 4, created);
        again.last_at = Some(now + 1);
        sampler.note_event(&again, now + 1);
        // One that did not occur again: nothing.
        sampler.note_event(&warning("w.1", "Pod", 3, created), now + 2);
        assert_eq!(counted(&sampler), (2, 0));
    }

    #[test]
    fn a_wake_counts_nothing_of_the_gap_and_skips_its_minute() {
        use kd_api::rows::{PodRow, ReadyCount, Severity};

        use crate::model::Pod;
        use crate::model::pod::{ContainerStatus, PodPhase};

        let key = ObjectKey::namespaced(Kind::Pod, "payments", "api-0");
        let pod = |restarts| Pod {
            phase: Some(PodPhase::Running),
            container_statuses: vec![ContainerStatus {
                name: Sym::new("app"),
                restart_count: restarts,
                ..Default::default()
            }],
            ..Default::default()
        };
        let row = PodRow {
            key: key.clone(),
            ready: ReadyCount::default(),
            status: "Running".to_string(),
            severity: Severity::Healthy,
            restarts: 0,
            last_restart_at: None,
            node: None,
            created_at: 0,
            labels: Default::default(),
            meters: Default::default(),
            deleted: false,
        };
        let mut sampler = Sampler::new(START);
        assert_eq!(sampler.pods_mut().observe(&key, &pod(4), &row), 0);
        sampler.note_event(&warning("old", "Pod", 5, START - MINUTE), START);
        let closed = sampler.tick(START + MINUTE, &Gauges::default()).unwrap();
        assert!(closed.change.is_some());
        // Eight hours of sleep: 40 restarts and 30 warnings happened meanwhile.
        let wake = START + 8 * HOUR_MS;
        sampler.note_wake(wake);
        assert_eq!(sampler.pods_mut().observe(&key, &pod(44), &row), 0);
        let mut old = warning("old", "Pod", 35, START - MINUTE);
        old.last_at = Some(wake - MINUTE);
        sampler.note_event(&old, wake);
        let synced = |refresh_time| [TrackedChange::Refreshed { refresh_time }];
        sampler.note_external_secret_changes(&synced(wake - MINUTE));
        assert_eq!(sampler.open.syncs_succeeded, 0);
        assert_eq!(sampler.pods().counts().running, 1, "the counts are kept");
        // The minute of the wake-up is not recorded.
        let closed = sampler.tick(wake + MINUTE, &Gauges::default()).unwrap();
        assert!(closed.change.is_none());
        assert_eq!(sampler.history().minutes.len(), 1);
        // From then on, restarts and syncs count again.
        assert_eq!(sampler.pods_mut().observe(&key, &pod(45), &row), 1);
        sampler.note_external_secret_changes(&synced(wake + MINUTE));
        assert_eq!(sampler.open.syncs_succeeded, 1);
    }

    #[test]
    fn a_minute_without_live_sources_for_fifteen_seconds_is_not_recorded() {
        const SECOND: i64 = 1_000;
        let start = START - 30 * SECOND;
        // The app is opened 10 s after the start of a minute.
        let mut sampler = Sampler::new(start + 10 * SECOND);
        // Whether each of the minutes with these times without the sources is recorded.
        let minutes: [(&[(i64, i64)], bool); 5] = [
            (&[(10, 13)], true),
            (&[(10, 12), (20, 32)], true),
            (&[(10, 18), (20, 28)], false),
            // Lost at the end of a minute, back in the next.
            (&[(50, 60)], true),
            (&[(0, 15)], false),
        ];
        for (index, (dark, is_recorded)) in minutes.into_iter().enumerate() {
            let minute = start + index as i64 * MINUTE;
            sampler.note_restarts(1);
            let first = if index == 0 { 10 } else { 0 };
            for tenth in first * 10..600 {
                let live = !(dark.iter()).any(|(from, to)| (from * 10..to * 10).contains(&tenth));
                sampler.note_sources(live, minute + tenth * 100);
            }
            let end = minute + MINUTE;
            let live = (minutes.get(index + 1)).is_none_or(|(next, _)| next[0].0 > 0);
            sampler.note_sources(live, end);
            assert_eq!(sampler.open_minute_observed(), is_recorded, "{dark:?}");
            let closed = sampler.tick(end, &Gauges::default()).unwrap();
            let restarts = closed.change.map(|change| change.minute.1.restarts);
            assert_eq!(restarts, is_recorded.then_some(1), "{dark:?}");
        }
        assert_eq!(sampler.history().minutes.len(), 3);
    }

    #[test]
    fn a_clock_jump_starts_a_grace_period_without_pruning() {
        let mut sampler = Sampler::new(START);
        let mut now = START;
        for _ in 0..20 {
            now += MINUTE;
            sampler.watch_clock(now);
            sampler.tick(now, &Gauges::default());
        }
        assert!(!sampler.in_grace(now));
        let rows = sampler.history().minutes.len();
        // Eight days ahead: the minute is recorded, nothing is pruned.
        let ahead = now + 8 * 24 * HOUR_MS;
        sampler.watch_clock(ahead);
        assert!(sampler.in_grace(ahead));
        let change = sampler
            .tick(ahead, &Gauges::default())
            .unwrap()
            .change
            .unwrap();
        assert_eq!(
            (change.minutes_before, change.after),
            (UnixMillis::MIN, None)
        );
        assert_eq!(sampler.history().minutes.len(), rows + 1);
        // Back again: a new grace period.
        let back = now + MINUTE;
        sampler.watch_clock(back);
        assert!(sampler.in_grace(back));
        assert!(!sampler.in_grace(back + GRACE_MS));
    }

    /// Ticks every minute from `from` for `minutes` minutes; returns the last time.
    fn run(sampler: &mut Sampler, from: UnixMillis, minutes: i64) -> UnixMillis {
        let mut now = from;
        for minute in 1..=minutes {
            now = from + minute * MINUTE;
            sampler.watch_clock(now);
            sampler.note_restarts(1);
            sampler.tick(now, &Gauges::default());
        }
        now
    }

    #[test]
    fn a_clock_set_back_deletes_no_row_recorded_before() {
        let mut sampler = Sampler::new(START);
        let now = run(&mut sampler, START, 40);
        let real: Vec<UnixMillis> = sampler.history().minutes.keys().copied().collect();
        assert_eq!(real.len(), 40);
        // The date is set back a day, for longer than the grace period.
        let back = now - 24 * HOUR_MS;
        sampler.watch_clock(back);
        let later = run(&mut sampler, back, 15);
        assert!(!sampler.in_grace(later));
        let change = sampler
            .tick(later + MINUTE, &Gauges::default())
            .and_then(|closed| closed.change)
            .expect("recorded");
        assert_eq!(change.after, None, "the store drops no future row");
        for minute in &real {
            assert!(
                sampler.history().minutes.contains_key(minute),
                "{minute} is kept"
            );
        }
    }

    #[test]
    fn only_the_rows_recorded_ahead_are_dropped_when_the_clock_comes_back() {
        let mut sampler = Sampler::new(START);
        let now = run(&mut sampler, START, 20);
        let real: Vec<UnixMillis> = sampler.history().minutes.keys().copied().collect();
        // Eight days ahead for three minutes, then back to a day before the real rows.
        let ahead = now + 8 * 24 * HOUR_MS;
        sampler.watch_clock(ahead);
        let ahead_end = run(&mut sampler, ahead, 3);
        assert!(
            sampler
                .history()
                .minutes
                .keys()
                .any(|minute| *minute > ahead),
            "recorded meanwhile"
        );
        let back = START - 24 * HOUR_MS;
        sampler.watch_clock(back);
        let later = run(&mut sampler, back, 15);
        assert!(!sampler.in_grace(later));
        let minutes = &sampler.history().minutes;
        let jump_hour = hour_start(ahead);
        assert!(
            minutes.keys().all(|minute| *minute < jump_hour),
            "no row of the jump"
        );
        assert!(sampler.history().hours.keys().all(|hour| *hour < jump_hour));
        for minute in &real {
            assert!(minutes.contains_key(minute), "{minute} is kept");
        }
        // The jump is resolved: a later clock set back deletes nothing again.
        assert_eq!(sampler.ahead_from, None);
        assert!(ahead_end > ahead);
    }
}
