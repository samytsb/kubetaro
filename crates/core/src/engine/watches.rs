//! Proof of life of each watch, per (kind, namespace).
//!
//! A watch is live once its initial list completed. Every delta of the watch is a proof
//! of life (an object, a heartbeat for a bookmark or a resumed watch). A live watch
//! without any proof of life for [`STALE_AFTER_MS`] becomes "possibly stale", dated by
//! its last proof; the next proof of life makes it live again.

use std::collections::BTreeMap;

use kd_api::time::DurationMillis;
use kd_api::{Scope, UnixMillis};

use crate::overview::HOLE_MS;

/// Silence after which a live watch becomes "possibly stale" (3 minutes).
pub const STALE_AFTER_MS: DurationMillis = 3 * 60 * 1_000;

/// What the engine knows about one watch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct WatchLife {
    /// The initial list of the watch completed at least once.
    listed: bool,
    /// Wall-clock time of the last proof of life.
    last_proof: UnixMillis,
    /// The watch was stopped for good (metadata-only form refused): its deltas
    /// are ignored.
    stopped: bool,
    /// When it ended, while its scope is "possibly stale" for that.
    lost_at: Option<UnixMillis>,
}

/// The proof of life of every watch seen so far.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Watches {
    by_scope: BTreeMap<Scope, WatchLife>,
}

impl Watches {
    /// No watch seen yet.
    pub(crate) fn new() -> Self {
        Watches::default()
    }

    /// Records a proof of life of the watch of `scope` at `at`.
    pub(crate) fn note_proof(&mut self, scope: &Scope, at: UnixMillis) {
        let life = self.by_scope.entry(scope.clone()).or_insert(WatchLife {
            listed: false,
            last_proof: at,
            stopped: false,
            lost_at: None,
        });
        // Replayed or late deltas never move the proof back in time.
        life.last_proof = life.last_proof.max(at);
    }

    /// The wall clock may have been set back to `now`: no proof stays in the future, where it
    /// would hide a silence until the clock is there again.
    pub(crate) fn note_wake(&mut self, now: UnixMillis) {
        for life in self.by_scope.values_mut() {
            life.last_proof = life.last_proof.min(now);
        }
    }

    /// Records that the initial list of the watch of `scope` completed at `at`.
    pub(crate) fn note_listed(&mut self, scope: &Scope, at: UnixMillis) {
        self.note_proof(scope, at);
        if let Some(life) = self.by_scope.get_mut(scope) {
            life.listed = true;
        }
    }

    /// Whether the initial list of the watch of `scope` completed at least once.
    pub(crate) fn is_listed(&self, scope: &Scope) -> bool {
        self.by_scope.get(scope).is_some_and(|life| life.listed)
    }

    /// The last proof of life of the watch of `scope`, if it was seen.
    pub(crate) fn last_proof(&self, scope: &Scope) -> Option<UnixMillis> {
        self.by_scope.get(scope).map(|life| life.last_proof)
    }

    /// The live watch of `scope` ended at `at`.
    pub(crate) fn note_lost(&mut self, scope: &Scope, at: UnixMillis) {
        if let Some(life) = self.by_scope.get_mut(scope) {
            life.lost_at = Some(at);
        }
    }

    /// Since when the watch of `scope` is lost: it is back, or refused.
    pub(crate) fn take_lost(&mut self, scope: &Scope) -> Option<UnixMillis> {
        self.by_scope.get_mut(scope)?.lost_at.take()
    }

    /// Whether the watch of `scope` ended less than [`HOLE_MS`] ago.
    pub(crate) fn is_just_lost(&self, scope: &Scope, now: UnixMillis) -> bool {
        let lost_at = self.by_scope.get(scope).and_then(|life| life.lost_at);
        lost_at.is_some_and(|at| now - at < HOLE_MS)
    }

    /// Stops the watch of `scope` for good: its later deltas are ignored.
    pub(crate) fn stop(&mut self, scope: &Scope, at: UnixMillis) {
        self.note_proof(scope, at);
        if let Some(life) = self.by_scope.get_mut(scope) {
            life.stopped = true;
        }
    }

    /// Whether the watch of `scope` was stopped for good.
    pub(crate) fn is_stopped(&self, scope: &Scope) -> bool {
        self.by_scope.get(scope).is_some_and(|life| life.stopped)
    }

    /// Whether a watch of `scope` ran in this engine (a scope read from the snapshot only
    /// was never seen).
    pub(crate) fn is_seen(&self, scope: &Scope) -> bool {
        self.by_scope.contains_key(scope)
    }

    /// Forgets the watch of `scope`: the host stopped it. A watch stopped for good stays
    /// stopped (its form was refused).
    pub(crate) fn forget(&mut self, scope: &Scope) {
        if !self.is_stopped(scope) {
            self.by_scope.remove(scope);
        }
    }

    /// The listed watches silent for more than [`STALE_AFTER_MS`] at `now`, with their
    /// last proof of life.
    pub(crate) fn silent_at(&self, now: UnixMillis) -> Vec<(Scope, UnixMillis)> {
        self.by_scope
            .iter()
            .filter(|(_, life)| life.listed && !life.stopped)
            .filter(|(_, life)| now - life.last_proof > STALE_AFTER_MS)
            .map(|(scope, life)| (scope.clone(), life.last_proof))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use kd_api::Kind;

    use super::*;

    fn pods() -> Scope {
        Scope {
            kind: Kind::Pod,
            namespace: None,
        }
    }

    #[test]
    fn only_a_listed_and_silent_watch_is_reported() {
        let mut watches = Watches::new();
        watches.note_proof(&pods(), 1_000);
        assert!(watches.silent_at(1_000 + STALE_AFTER_MS + 1).is_empty());

        watches.note_listed(&pods(), 2_000);
        assert!(watches.silent_at(2_000 + STALE_AFTER_MS).is_empty());
        assert_eq!(
            watches.silent_at(2_000 + STALE_AFTER_MS + 1),
            vec![(pods(), 2_000)]
        );
    }

    #[test]
    fn a_late_proof_never_moves_back_in_time() {
        let mut watches = Watches::new();
        watches.note_listed(&pods(), 5_000);
        watches.note_proof(&pods(), 4_000);
        assert_eq!(watches.last_proof(&pods()), Some(5_000));
    }

    #[test]
    fn a_forgotten_watch_is_never_reported() {
        let mut watches = Watches::new();
        watches.note_listed(&pods(), 0);
        assert!(watches.is_seen(&pods()));
        watches.forget(&pods());
        assert!(!watches.is_seen(&pods()));
        assert!(watches.silent_at(10 * STALE_AFTER_MS).is_empty());
        // A watch stopped for good stays stopped.
        watches.stop(&pods(), 0);
        watches.forget(&pods());
        assert!(watches.is_stopped(&pods()));
    }

    #[test]
    fn a_stopped_watch_is_never_reported() {
        let mut watches = Watches::new();
        watches.note_listed(&pods(), 0);
        watches.stop(&pods(), 0);
        assert!(watches.is_stopped(&pods()));
        assert!(watches.silent_at(10 * STALE_AFTER_MS).is_empty());
    }
}
