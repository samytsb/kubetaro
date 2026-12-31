//! What changed, in the engine ([`kd_api::Command::SubscribeChanges`]).
//!
//! - The recorder ([`crate::changes`]) is told every object and reading, whether the page is
//!   open or not. Its records are written to the store at most once a second.
//! - While subscribed, the page is sent at the first tick after the subscription, then when
//!   it changed, at most every [`CHANGES_INTERVAL_MS`]. It is built again when something was
//!   recorded, and every [`REFRESH_MS`] for what changes with time.
//! - The store failing never stops the recorder: what it holds stays in memory.
//! - Nothing here sends a request. The host reads the Applications the recorder names
//!   ([`Engine::applications_to_read`]).

use kd_api::changes::{CHANGES_INTERVAL_MS, ChangeList, ChangeQuery};
use kd_api::time::is_due;
use kd_api::{Code, ObjectKey, UnixMillis};

use super::Engine;
use crate::changes::{ApplicationHistory, ChangeRecorder, LoadedChanges, Seen, build};
use crate::overview::{ProbeOutcome, ProbeResult, ProbeValue, counter_sources_live};
use crate::store::{SnapshotStore, StoreError};

/// How often the page is built again when nothing was recorded: the period moves, and a
/// lost connection becomes a gap.
const REFRESH_MS: i64 = 30_000;

/// Shortest time between two writes of the records.
const WRITE_INTERVAL_MS: i64 = 1_000;

/// The recorder and the subscription.
#[derive(Debug)]
pub(crate) struct Changes {
    pub(crate) recorder: ChangeRecorder,
    subscription: Option<Subscription>,
    written_at: Option<UnixMillis>,
    /// The objects of the last reading of the Deployments, and of the Applications. Not those
    /// the recorder compares with: they come back from the disk, and keep a deleted object.
    deployments: Vec<ObjectKey>,
    applications: Vec<ObjectKey>,
    /// The Events were still to come at the last tick, or since.
    pub(super) awaited_events: bool,
}

#[derive(Debug)]
struct Subscription {
    query: ChangeQuery,
    /// When the page was built last, and the revision of the recorder then.
    built: Option<(UnixMillis, u64)>,
    /// The last page sent, without the times that move with the clock.
    last_sent: Option<ChangeList>,
}

impl Changes {
    /// The changes of an engine started at `now`, read from `store`.
    pub(crate) fn new(store: Option<&mut SnapshotStore>, now: UnixMillis) -> Self {
        let loaded = store.map_or_else(LoadedChanges::default, |store| {
            store.load_changes(now).unwrap_or_else(|error| {
                tracing::warn!(code = error.code().as_str(), "changes unreadable");
                LoadedChanges::default()
            })
        });
        Changes {
            recorder: ChangeRecorder::new(loaded, now),
            subscription: None,
            written_at: None,
            deployments: Vec::new(),
            applications: Vec::new(),
            awaited_events: false,
        }
    }
}

impl Engine {
    /// Subscribes to the page of `query`: it is sent at the next tick.
    pub(super) fn subscribe_changes(&mut self, query: &ChangeQuery) {
        self.outbox.clear_changes();
        self.changes.subscription = Some(Subscription {
            query: query.clone(),
            built: None,
            last_sent: None,
        });
    }

    /// Stops the events of the page.
    pub(super) fn unsubscribe_changes(&mut self) {
        self.changes.subscription = None;
        self.outbox.clear_changes();
    }

    /// Whether an object of `scope` is told as it happens, or found by a list after a time
    /// nobody watched it.
    pub(super) fn seen(&self, scope: &kd_api::Scope) -> Seen {
        let live = self
            .state
            .freshness
            .get(scope)
            .is_some_and(kd_api::Freshness::is_live);
        if live { Seen::Live } else { Seen::Found }
    }

    /// Gives a reading of the Deployments or of the Applications to the recorder, and keeps
    /// their names ([`Engine::read_objects`]).
    pub(super) fn note_changes_of_reading(&mut self, outcome: &ProbeOutcome) {
        let ProbeResult::Ready { value, truncated } = &outcome.result else {
            return;
        };
        let recorder = &mut self.changes.recorder;
        match value {
            ProbeValue::Deployments { rows, .. } => {
                self.changes.deployments = rows.iter().map(|row| row.key.clone()).collect();
                recorder.note_deployments(rows, !truncated, &self.state, outcome.at);
            }
            ProbeValue::Applications { rows, .. } => {
                self.changes.applications = rows.iter().map(|row| row.key.clone()).collect();
                recorder.note_applications(rows, !truncated, outcome.at);
            }
            _ => {}
        }
    }

    /// The Deployments, then the Applications, that the last periodic readings named.
    pub fn read_objects(&self) -> impl Iterator<Item = &ObjectKey> {
        let Changes {
            deployments,
            applications,
            ..
        } = &self.changes;
        deployments.iter().chain(applications)
    }

    /// The Applications whose sync or revision moved, for the host to read once each after
    /// a reading of all of them ([`crate::changes::read_application`]).
    pub fn applications_to_read(&mut self) -> Vec<ObjectKey> {
        self.changes.recorder.wanted_applications()
    }

    /// What the read of an Application gave.
    pub fn apply_application(
        &mut self,
        key: &ObjectKey,
        result: Result<&ApplicationHistory, Code>,
    ) {
        self.changes.recorder.note_application(key, result.ok());
    }

    /// Tells the crash loops as soon as the Events have answered: until then a container that
    /// ended with its Node reads as one that crashed.
    pub(super) fn tick_events_answered(&mut self, now: UnixMillis) {
        let awaits = self.state.awaits_events();
        if std::mem::replace(&mut self.changes.awaited_events, awaits) && !awaits {
            self.changes.recorder.note_crash_loops(&self.state, now);
            self.issues.tracker.hurry();
        }
    }

    /// Moves the recorder on, writes what it holds, and sends the page when it is due.
    pub(super) fn tick_changes(&mut self, now: UnixMillis) {
        let live = counter_sources_live(&self.state, |scope| self.watches.is_seen(scope));
        let clock_trusted = !self.overview.sampler.in_grace(now);
        self.changes
            .recorder
            .tick(&self.state, live, clock_trusted, now);
        if is_due(self.changes.written_at, now, WRITE_INTERVAL_MS) {
            self.changes.written_at = Some(now);
            self.write_changes(false, now);
        }

        let generation = self.generation();
        let revision = self.changes.recorder.revision();
        let Some(subscription) = self.changes.subscription.as_mut() else {
            return;
        };
        let due = subscription.built.is_none_or(|(at, built)| {
            let interval = if built == revision {
                REFRESH_MS
            } else {
                CHANGES_INTERVAL_MS
            };
            is_due(Some(at), now, interval)
        });
        if !due {
            return;
        }
        subscription.built = Some((now, revision));
        let page = build(&self.changes.recorder, &subscription.query, now);
        let mut comparable = page.clone();
        comparable.at = 0;
        if page.query.focus.is_none() {
            (comparable.from, comparable.to) = (0, 0);
        }
        if subscription.last_sent.as_ref() == Some(&comparable) {
            return;
        }
        subscription.last_sent = Some(comparable);
        self.outbox.send_changes(generation, page);
    }

    /// Writes what the recorder holds and the store does not (`force`: also when the
    /// cluster was watched until, at shutdown). What a failed write held is written again
    /// with the next one.
    pub(super) fn write_changes(&mut self, force: bool, now: UnixMillis) {
        let Some(store) = self.persistence.store_mut() else {
            return;
        };
        let writes = self.changes.recorder.take_writes(force);
        if let Err(error) = store.write_changes(&writes) {
            tracing::warn!(code = error.code().as_str(), "changes not written");
            self.changes.recorder.put_back(&writes);
            if matches!(error, StoreError::Corrupt) {
                self.store_damaged(now);
            }
        }
    }

    /// The page of `query` now (tests).
    pub fn change_page(&self, query: &ChangeQuery, now: UnixMillis) -> ChangeList {
        build(&self.changes.recorder, query, now)
    }
}
