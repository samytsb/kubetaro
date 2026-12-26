//! The 24 h history of each ExternalSecret, the "24 h" column of the ESO table, built from
//! the local journal (the API is [`kd_api::charts::EsoHistory`]).
//!
//! [`EsoHistoryIndex`] keeps, per ExternalSecret, what the history needs from the change
//! journal: the `refreshTime` values of the last day and the transitions of `Ready`
//! between failing and not failing (the last one before the day too, so a failure that
//! started earlier still counts). The engine fills it from the store when it starts
//! ([`crate::store::SnapshotStore::read_external_secret_journal`]), then with every
//! change it writes to the journal, also without a store. [`EsoHistoryIndex::build`]
//! adds the current objects (their `refreshTime` and `Ready` condition are the latest
//! facts, even when the journal lost them) and the coverage of each hour, the minutes
//! the overview sampler observed.
//!
//! Rules:
//! - a success is a new `refreshTime`, counted in the hour of that time;
//! - a failure is a `Ready=False` interval, from its `lastTransitionTime` to the next
//!   transition; Warning Events never count (their `count` merges occurrences);
//! - cluster times are never after the time the change was received (a cluster clock
//!   ahead of the local one cannot put a sync in the future, nor count it twice).
//!
//! Times and counts only: nothing here holds a message.

use std::collections::{BTreeMap, HashMap};

use kd_api::charts::{ESO_HISTORY_HOUR_MS, ESO_HISTORY_HOURS, EsoHistory, EsoHistoryRow, EsoHour};
use kd_api::time::DurationMillis;
use kd_api::{ObjectKey, UnixMillis};

use super::Sampler;
use crate::model::{ConditionStatus, ExternalSecret, State};
use crate::store::overview::{MINUTE_MS, hour_start};
use crate::store::{JournalEntry, TrackedChange};

/// Most `refreshTime` values kept per ExternalSecret: a day and an hour at one sync per
/// minute, the shortest interval in use. The oldest go first.
pub const MAX_REFRESHES_PER_EXTERNAL_SECRET: usize = 1_500;

/// The start of the first hour of the history at `now`: 23 hours before the hour that
/// holds `now`.
pub fn first_hour(now: UnixMillis) -> UnixMillis {
    hour_start(now) - (ESO_HISTORY_HOURS as DurationMillis - 1) * ESO_HISTORY_HOUR_MS
}

/// What the history keeps per ExternalSecret.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Track {
    /// Each `refreshTime` as written, and the time it counts at: at most its reception time.
    refreshes: BTreeMap<UnixMillis, UnixMillis>,
    /// Transitions of `Ready`: when, and whether it fails from then on. In time order,
    /// each one changes the failing state.
    transitions: Vec<(UnixMillis, bool)>,
}

impl Track {
    fn note_refresh(&mut self, refresh_time: UnixMillis, received_at: UnixMillis) {
        self.refreshes
            .entry(refresh_time)
            .or_insert(refresh_time.min(received_at));
        while self.refreshes.len() > MAX_REFRESHES_PER_EXTERNAL_SECRET {
            self.refreshes.pop_first();
        }
    }

    /// A `Ready` status from `at`; nothing when the failing state does not change.
    fn note_ready(&mut self, at: UnixMillis, failing: bool) {
        match self.transitions.last() {
            Some((_, last)) if *last == failing => {}
            Some((last_at, _)) => {
                let at = at.max(*last_at);
                self.transitions.push((at, failing));
            }
            None => self.transitions.push((at, failing)),
        }
    }

    /// Drops what ends before `cutoff`: refreshes before it, and the transitions before
    /// it but the last one (the state at `cutoff`).
    fn prune(&mut self, cutoff: UnixMillis) {
        self.refreshes.retain(|_, at| *at >= cutoff);
        let before = self
            .transitions
            .iter()
            .take_while(|(at, _)| *at < cutoff)
            .count();
        if before > 1 {
            self.transitions.drain(..before - 1);
        }
    }
}

/// The history of the ExternalSecrets of one partition, in memory.
#[derive(Debug, Clone, Default)]
pub struct EsoHistoryIndex {
    tracks: HashMap<ObjectKey, Track>,
}

impl EsoHistoryIndex {
    /// An empty history.
    pub fn new() -> Self {
        EsoHistoryIndex::default()
    }

    /// Adds journal entries, in `seq` order; entries of other kinds are skipped.
    pub fn load(&mut self, entries: &[JournalEntry]) {
        for entry in entries {
            self.note(&entry.key, entry.at_ms, &entry.change);
        }
    }

    /// Adds one tracked change of `key` received at `received_at`. A deletion forgets
    /// the ExternalSecret: one created again with the same name starts empty.
    pub fn note(&mut self, key: &ObjectKey, received_at: UnixMillis, change: &TrackedChange) {
        match change {
            TrackedChange::Refreshed { refresh_time } => self
                .tracks
                .entry(key.clone())
                .or_default()
                .note_refresh(*refresh_time, received_at),
            TrackedChange::ReadyChanged { status, since } => self
                .tracks
                .entry(key.clone())
                .or_default()
                .note_ready((*since).min(received_at), *status == ConditionStatus::False),
            TrackedChange::Deleted => {
                self.tracks.remove(key);
            }
            TrackedChange::PodChanged { .. } => {}
        }
    }

    /// Drops what ends before `cutoff`, and the ExternalSecrets left with nothing.
    pub fn prune(&mut self, cutoff: UnixMillis) {
        self.tracks.retain(|_, track| {
            track.prune(cutoff);
            !track.refreshes.is_empty() || !track.transitions.is_empty()
        });
    }

    /// Number of ExternalSecrets with a history (tests, diagnostics).
    pub fn len(&self) -> usize {
        self.tracks.len()
    }

    /// Whether no ExternalSecret has a history.
    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty()
    }

    /// The history at `now` of every ExternalSecret of `state`, with the coverage of
    /// the hours from `sampler`.
    pub fn build(&self, state: &State, sampler: &Sampler, now: UnixMillis) -> EsoHistory {
        let first = first_hour(now);
        let rows = state
            .external_secrets
            .iter()
            .map(|(key, external_secret)| EsoHistoryRow {
                key: key.clone(),
                hours: hours_of(self.tracks.get(key), external_secret, first, now),
            })
            .collect();
        EsoHistory {
            at: now,
            first_hour: first,
            covered_ms: coverage(sampler, first),
            collecting_since: sampler.history().oldest(),
            rows,
        }
    }
}

/// The hours of one ExternalSecret from `first` to `now`.
fn hours_of(
    track: Option<&Track>,
    external_secret: &ExternalSecret,
    first: UnixMillis,
    now: UnixMillis,
) -> Vec<EsoHour> {
    let mut hours = vec![EsoHour::default(); ESO_HISTORY_HOURS];
    let mut track = track.cloned().unwrap_or_default();
    // The current object is the latest fact, also when the journal lost its entries.
    if let Some(refresh_time) = external_secret.status.refresh_time {
        track.note_refresh(refresh_time, now);
    }
    if let Some(condition) = external_secret.ready_condition() {
        let since = condition.last_transition_at.unwrap_or(now).min(now);
        track.note_ready(since, condition.status == ConditionStatus::False);
    }
    let counted = track.refreshes.values();
    for refresh in counted.filter(|at| (first..=now).contains(*at)) {
        if let Some(hour) = hours.get_mut(hour_index(*refresh, first)) {
            hour.succeeded = hour.succeeded.saturating_add(1);
        }
    }
    let ends = track
        .transitions
        .iter()
        .skip(1)
        .map(|(at, _)| *at)
        .chain(std::iter::once(now));
    for (&(start, failing), end) in track.transitions.iter().zip(ends) {
        if failing {
            add_failure(&mut hours, start.max(first), end.min(now), first);
        }
    }
    hours
}

/// Adds the failure from `start` to `end` to the hours it crosses.
fn add_failure(hours: &mut [EsoHour], start: UnixMillis, end: UnixMillis, first: UnixMillis) {
    let mut from = start;
    while from < end {
        let index = hour_index(from, first);
        let hour_end = first + (index as DurationMillis + 1) * ESO_HISTORY_HOUR_MS;
        let to = end.min(hour_end);
        if let Some(hour) = hours.get_mut(index) {
            hour.failing_ms += to - from;
        }
        from = to;
    }
}

/// The hour of `time`, counted from `first` (`time` is not before `first`).
fn hour_index(time: UnixMillis, first: UnixMillis) -> usize {
    usize::try_from((time - first) / ESO_HISTORY_HOUR_MS).unwrap_or(0)
}

/// How long the sampler observed each hour from `first`: its minute rows (through the
/// hour rows) and the open minute when it is observed.
fn coverage(sampler: &Sampler, first: UnixMillis) -> Vec<DurationMillis> {
    let history = sampler.history();
    let open_minute = sampler.open_minute();
    (0..ESO_HISTORY_HOURS)
        .map(|index| {
            let start = first + index as DurationMillis * ESO_HISTORY_HOUR_MS;
            let minutes = history.hours.get(&start).map_or(0, |hour| hour.minutes);
            let open = sampler.open_minute_observed()
                && (start..start + ESO_HISTORY_HOUR_MS).contains(&open_minute);
            (i64::from(minutes) + i64::from(open)).min(60) * MINUTE_MS
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use kd_api::Kind;

    use super::*;
    use crate::model::{Condition, Sym};

    const HOUR: i64 = ESO_HISTORY_HOUR_MS;
    /// 2026-11-17 12:30 UTC.
    const NOW: UnixMillis = 1_795_437_000_000;

    fn key(name: &str) -> ObjectKey {
        ObjectKey::namespaced(Kind::ExternalSecret, "payments", name)
    }

    fn external_secret(name: &str, ready: Option<(ConditionStatus, UnixMillis)>) -> ExternalSecret {
        let mut external_secret = ExternalSecret::default();
        external_secret.meta.name = Sym::new(name);
        external_secret.meta.namespace = Some(Sym::new("payments"));
        if let Some((status, since)) = ready {
            external_secret.status.conditions = vec![Condition {
                condition_type: Sym::new("Ready"),
                status,
                last_transition_at: Some(since),
                ..Default::default()
            }];
        }
        external_secret
    }

    fn state_of(objects: Vec<ExternalSecret>) -> State {
        let mut state = State::new();
        for object in objects {
            state.upsert_external_secret(object);
        }
        state
    }

    fn entry(seq: u64, at_ms: UnixMillis, name: &str, change: TrackedChange) -> JournalEntry {
        JournalEntry {
            seq,
            at_ms,
            key: key(name),
            change,
        }
    }

    #[test]
    fn the_first_hour_ends_the_day_on_the_hour_of_now() {
        let first = first_hour(NOW);
        assert_eq!(first, hour_start(NOW) - 23 * HOUR);
        assert_eq!(first % HOUR, 0);
    }

    #[test]
    fn syncs_and_failures_land_in_their_hours() {
        let first = first_hour(NOW);
        let ready = |status, since| TrackedChange::ReadyChanged { status, since };
        let mut index = EsoHistoryIndex::new();
        index.load(&[
            // Failing since two days: the last transition before the day.
            entry(
                1,
                first - 48 * HOUR,
                "db",
                ready(ConditionStatus::False, first - 48 * HOUR),
            ),
            entry(
                2,
                first + 2 * HOUR + 600_000,
                "db",
                TrackedChange::Refreshed {
                    refresh_time: first + 2 * HOUR + 600_000,
                },
            ),
            // Synced again 3 h 30 into the day.
            entry(
                3,
                first + 3 * HOUR + 1_800_000,
                "db",
                ready(ConditionStatus::True, first + 3 * HOUR + 1_800_000),
            ),
            // A Pod change is not part of it.
            entry(4, first + HOUR, "api-0", TrackedChange::Deleted),
        ]);
        let state = state_of(vec![external_secret(
            "db",
            Some((ConditionStatus::True, first + 3 * HOUR + 1_800_000)),
        )]);
        let sampler = Sampler::new(NOW);
        let history = index.build(&state, &sampler, NOW);
        assert_eq!(history.first_hour, first);
        assert_eq!(history.rows.len(), 1);
        let hours = &history.rows[0].hours;
        assert_eq!(hours.len(), ESO_HISTORY_HOURS);
        assert_eq!(hours[0].failing_ms, HOUR);
        assert_eq!(
            hours[2],
            EsoHour {
                succeeded: 1,
                failing_ms: HOUR
            }
        );
        assert_eq!(hours[3].failing_ms, HOUR / 2);
        assert_eq!(hours[4], EsoHour::default());
        assert_eq!(hours.iter().map(|hour| hour.succeeded).sum::<u32>(), 1);
    }

    #[test]
    fn the_current_object_completes_a_lost_journal() {
        // No journal at all (memory only, or a purged one): failing for 90 minutes, last
        // sync at 10:05.
        let mut object = external_secret("db", Some((ConditionStatus::False, NOW - 90 * 60_000)));
        object.status.refresh_time = Some(hour_start(NOW) - 2 * HOUR + 300_000);
        let state = state_of(vec![object]);
        let history = EsoHistoryIndex::new().build(&state, &Sampler::new(NOW), NOW);
        let hours = &history.rows[0].hours;
        assert_eq!(hours[21].succeeded, 1);
        // Failing from 11:00: the whole 11:00 hour and the 30 minutes of the open one.
        assert_eq!(hours[22].failing_ms, HOUR);
        assert_eq!(hours[23].failing_ms, 30 * 60_000);
        assert_eq!(
            hours[..22].iter().map(|hour| hour.failing_ms).sum::<i64>(),
            0
        );
    }

    #[test]
    fn a_cluster_clock_ahead_never_puts_a_sync_in_the_future() {
        let mut index = EsoHistoryIndex::new();
        index.note(
            &key("db"),
            NOW,
            &TrackedChange::Refreshed {
                refresh_time: NOW + 10 * HOUR,
            },
        );
        let state = state_of(vec![external_secret("db", None)]);
        let history = index.build(&state, &Sampler::new(NOW), NOW);
        assert_eq!(history.rows[0].hours[23].succeeded, 1);
    }

    #[test]
    fn the_last_sync_counts_once_when_the_cluster_clock_is_ahead() {
        let refresh_time = NOW + 2_000;
        let mut index = EsoHistoryIndex::new();
        index.note(&key("db"), NOW, &TrackedChange::Refreshed { refresh_time });
        // The object that was synced still says so ten seconds later.
        let mut object = external_secret("db", None);
        object.status.refresh_time = Some(refresh_time);
        let state = state_of(vec![object]);
        let history = index.build(&state, &Sampler::new(NOW), NOW + 10_000);
        assert_eq!(history.rows[0].hours[23].succeeded, 1);
    }

    #[test]
    fn a_deletion_forgets_and_pruning_keeps_the_state_at_the_cutoff() {
        let first = first_hour(NOW);
        let mut index = EsoHistoryIndex::new();
        let ready = |status, since| TrackedChange::ReadyChanged { status, since };
        index.note(
            &key("old"),
            first - 5 * HOUR,
            &ready(ConditionStatus::False, first - 5 * HOUR),
        );
        index.note(&key("old"), first - 4 * HOUR, &TrackedChange::Deleted);
        assert!(index.is_empty());

        index.note(
            &key("db"),
            first - 5 * HOUR,
            &ready(ConditionStatus::True, first - 5 * HOUR),
        );
        index.note(
            &key("db"),
            first - 3 * HOUR,
            &ready(ConditionStatus::False, first - 3 * HOUR),
        );
        index.note(
            &key("db"),
            first - 2 * HOUR,
            &TrackedChange::Refreshed {
                refresh_time: first - 2 * HOUR,
            },
        );
        index.prune(first);
        assert_eq!(index.len(), 1);
        let track = &index.tracks[&key("db")];
        assert!(track.refreshes.is_empty());
        assert_eq!(track.transitions, vec![(first - 3 * HOUR, true)]);
    }

    #[test]
    fn refreshes_are_capped_per_external_secret() {
        let mut index = EsoHistoryIndex::new();
        for minute in 0..(MAX_REFRESHES_PER_EXTERNAL_SECRET as i64 + 10) {
            let at = NOW - 26 * HOUR + minute * 60_000;
            index.note(
                &key("db"),
                at,
                &TrackedChange::Refreshed { refresh_time: at },
            );
        }
        let track = &index.tracks[&key("db")];
        assert_eq!(track.refreshes.len(), MAX_REFRESHES_PER_EXTERNAL_SECRET);
        let oldest = NOW - 26 * HOUR + 10 * 60_000;
        assert_eq!(track.refreshes.first_key_value(), Some((&oldest, &oldest)));
    }

    #[test]
    fn coverage_counts_the_observed_minutes() {
        let mut sampler = Sampler::new(NOW - 3 * MINUTE_MS);
        let gauges = super::super::Gauges::default();
        sampler.note_sources(true);
        for minute in 1..=3 {
            sampler.watch_clock(NOW - 3 * MINUTE_MS + minute * MINUTE_MS);
            sampler.tick(NOW - 3 * MINUTE_MS + minute * MINUTE_MS, &gauges);
            sampler.note_sources(true);
        }
        let history = EsoHistoryIndex::new().build(&State::new(), &sampler, NOW);
        assert!(history.rows.is_empty());
        // The three closed minutes and the open one, all in the hour of `now`.
        assert_eq!(history.covered_ms[23], 4 * MINUTE_MS);
        assert_eq!(history.covered_ms[..23].iter().sum::<i64>(), 0);
        assert!(history.collecting_since.is_some());
    }
}
