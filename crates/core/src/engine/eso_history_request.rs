//! The 24 h history of the ExternalSecrets in the engine (the "24 h" column of the ESO
//! table, [`kd_api::Event::EsoHistoryUpdated`]).
//!
//! - When the engine starts, the history is read from the journal of the store (one
//!   query through the partial index of the ExternalSecret entries); an unreadable
//!   journal is logged and the history starts empty: it never sends the engine to
//!   memory-only mode.
//! - Every tracked change of an ExternalSecret goes to the history when it goes to the
//!   journal, also without a store.
//! - The history is built and sent at the first tick, then each time a minute starts
//!   (the coverage and the open hour move) and, between two minutes, when an
//!   ExternalSecret changed, at most every [`OVERVIEW_SUMMARY_INTERVAL_MS`]. It is sent
//!   only when it differs from the last one sent.

use kd_api::charts::EsoHistory;
use kd_api::overview::OVERVIEW_SUMMARY_INTERVAL_MS;
use kd_api::{ObjectKey, UnixMillis};

use super::Engine;
use crate::overview::EsoHistoryIndex;
use crate::overview::eso_history::first_hour;
use crate::store::overview::minute_start;
use crate::store::{SnapshotStore, TrackedChange};

/// The history and when it was last built and sent.
#[derive(Debug)]
pub(crate) struct EsoHistoryState {
    index: EsoHistoryIndex,
    /// An ExternalSecret changed since the last build.
    dirty: bool,
    /// The minute of the last build.
    built_minute: Option<UnixMillis>,
    /// When it was last built.
    built_at: Option<UnixMillis>,
    /// The last history sent, with `at` set to 0 (to compare).
    last_sent: Option<EsoHistory>,
}

impl EsoHistoryState {
    /// The history of an engine started at `now`, read from the journal of `store`.
    pub(crate) fn new(store: Option<&SnapshotStore>, now: UnixMillis) -> Self {
        let mut index = EsoHistoryIndex::new();
        let first = first_hour(now);
        if let Some(store) = store {
            match store.read_external_secret_journal(first) {
                Ok(entries) => index.load(&entries),
                Err(error) => {
                    tracing::warn!(
                        code = error.code().as_str(),
                        "ExternalSecret history unreadable"
                    );
                }
            }
        }
        index.prune(first);
        EsoHistoryState {
            index,
            dirty: true,
            built_minute: None,
            built_at: None,
            last_sent: None,
        }
    }

    /// Adds a tracked change of an ExternalSecret received at `at`.
    pub(crate) fn note(&mut self, key: &ObjectKey, at: UnixMillis, change: &TrackedChange) {
        self.index.note(key, at, change);
        self.dirty = true;
    }

    /// The set of ExternalSecrets changed (a deletion, a new state).
    pub(crate) fn touch(&mut self) {
        self.dirty = true;
    }

    /// The history kept (tests, diagnostics).
    pub(crate) fn index(&self) -> &EsoHistoryIndex {
        &self.index
    }
}

impl Engine {
    /// Builds and sends the history when it is due and changed.
    pub(super) fn tick_eso_history(&mut self, now: UnixMillis) {
        let minute = minute_start(now);
        let history = &mut self.eso_history;
        let new_minute = history.built_minute != Some(minute);
        let change_due = history.dirty
            && history
                .built_at
                .is_none_or(|at| now - at >= OVERVIEW_SUMMARY_INTERVAL_MS);
        if !new_minute && !change_due {
            return;
        }
        history.dirty = false;
        history.built_minute = Some(minute);
        history.built_at = Some(now);
        history.index.prune(first_hour(now));
        let built = history
            .index
            .build(&self.state, &self.overview.sampler, now);
        let comparable = EsoHistory {
            at: 0,
            ..built.clone()
        };
        if history.last_sent.as_ref() == Some(&comparable) {
            return;
        }
        history.last_sent = Some(comparable);
        let generation = self.generation();
        self.outbox.send_eso_history(generation, built);
    }

    /// The 24 h history of the ExternalSecrets kept by the engine (tests, diagnostics).
    pub fn eso_history_index(&self) -> &EsoHistoryIndex {
        self.eso_history.index()
    }
}
