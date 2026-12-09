//! The "Why?" chain the UI asked for, kept up to date.
//!
//! The chain is recomputed at most every [`crate::chain::RECOMPUTE_INTERVAL_MS`], and only
//! when one of its own dependencies changed (an object of the chain, the siblings of its
//! start, the freshness or the undecoded records of a scope it crossed).

use kd_api::chain::ChainOutcome;
use kd_api::{ChainDocument, ObjectKey, Scope, UnixMillis};

use crate::chain::{
    ChainDependencies, ChainThrottle, compute_chain_with_dependencies, mark_conclusion_change,
};
use crate::model::State;

/// The chain requested by the UI.
#[derive(Debug, Clone)]
pub(crate) struct ChainRequest {
    start: ObjectKey,
    throttle: ChainThrottle,
    dependencies: ChainDependencies,
    /// The last document computed, `None` before the first computation.
    document: Option<ChainDocument>,
    /// When a deletion of the start was observed.
    start_deleted_at: Option<UnixMillis>,
}

impl ChainRequest {
    /// A request for the chain of `start`; the first computation runs at the next tick.
    pub(crate) fn new(start: ObjectKey) -> Self {
        let dependencies = ChainDependencies {
            objects: std::iter::once(start.clone()).collect(),
            ..ChainDependencies::default()
        };
        ChainRequest {
            start,
            throttle: ChainThrottle::new(),
            dependencies,
            document: None,
            start_deleted_at: None,
        }
    }

    /// The starting object.
    pub(crate) fn start(&self) -> &ObjectKey {
        &self.start
    }

    /// The last document computed.
    pub(crate) fn document(&self) -> Option<&ChainDocument> {
        self.document.as_ref()
    }

    /// Asks for a new computation at the next tick (the UI asked for the same chain
    /// again); the throttle still applies.
    pub(crate) fn refresh(&mut self) {
        self.throttle.mark_dirty();
    }

    /// Records that the object `key` was added, updated or removed.
    pub(crate) fn note_object_change(&mut self, key: &ObjectKey) {
        if self.dependencies.depends_on_object(key) {
            self.throttle.mark_dirty();
        }
    }

    /// Records that the start was deleted at `at`: the next document keeps the last chain,
    /// marked [`ChainOutcome::StartDeleted`].
    pub(crate) fn note_start_deleted(&mut self, at: UnixMillis) {
        self.start_deleted_at = Some(at);
        self.throttle.mark_dirty();
    }

    /// Records that the start exists again.
    pub(crate) fn note_start_present(&mut self) {
        self.start_deleted_at = None;
    }

    /// Records that the freshness or the undecoded records of `scope` changed.
    pub(crate) fn note_scope_change(&mut self, scope: &Scope) {
        if self.dependencies.depends_on_scope(scope) {
            self.throttle.mark_dirty();
        }
    }

    /// Recomputes the chain when its throttle allows it; returns the new document.
    pub(crate) fn recompute(&mut self, state: &State, now: UnixMillis) -> Option<&ChainDocument> {
        if !self.throttle.should_run(now) {
            return None;
        }
        let (mut next, dependencies) = compute_chain_with_dependencies(state, &self.start, now);
        self.dependencies = dependencies;
        if let Some(deleted_at) = self.deleted_start_at(&next) {
            next = self.deleted_document(deleted_at, now).unwrap_or(next);
        }
        if let Some(previous) = &self.document {
            mark_conclusion_change(previous, &mut next, now);
        }
        self.document = Some(next);
        self.document.as_ref()
    }

    /// When the start was deleted, if the new document did not find it.
    fn deleted_start_at(&self, next: &ChainDocument) -> Option<UnixMillis> {
        let not_found = next.outcome == ChainOutcome::StartNotFound;
        self.start_deleted_at.filter(|_| not_found)
    }

    /// The last chain computed, marked deleted (it stays readable, greyed).
    fn deleted_document(&self, at: UnixMillis, now: UnixMillis) -> Option<ChainDocument> {
        let mut document = self.document.clone()?;
        document.outcome = ChainOutcome::StartDeleted { at };
        document.computed_at = now;
        Some(document)
    }
}

#[cfg(test)]
mod tests {
    use kd_api::Kind;

    use super::*;

    #[test]
    fn first_computation_runs_at_once_then_only_when_dirty() {
        let state = State::new();
        let start = ObjectKey::namespaced(Kind::Pod, "payments", "api-0");
        let mut request = ChainRequest::new(start.clone());
        assert!(request.recompute(&state, 0).is_some());
        assert!(request.recompute(&state, 1_000).is_none());

        let other = ObjectKey::namespaced(Kind::Secret, "web", "tls");
        request.note_object_change(&other);
        assert!(request.recompute(&state, 2_000).is_none());

        request.note_object_change(&start);
        assert!(request.recompute(&state, 3_000).is_some());
    }
}
