//! Buffered relists: the objects of an initial list (or of a relist after a
//! `410 Gone`) are buffered per (kind, namespace), then replace the objects of that scope
//! in one step when the list completes.
//!
//! Until then, the state keeps showing the previous data (from the snapshot, or from the
//! watch before the relist) under its own freshness: a half-received list is never shown.

use std::collections::BTreeMap;

use kd_api::{Kind, ObjectKey, Scope};

use super::decode::Decoded;
use crate::model::Undecoded;

/// What an initial list received so far.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct RelistBuffer {
    /// Objects that decoded, in reception order.
    pub(crate) objects: Vec<Decoded>,
    /// Objects that did not decode.
    pub(crate) undecoded: Vec<Undecoded>,
}

/// The lists in progress, by watch scope.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Relists {
    by_scope: BTreeMap<Scope, RelistBuffer>,
}

impl Relists {
    /// No list in progress.
    pub(crate) fn new() -> Self {
        Relists::default()
    }

    /// Starts (or restarts) the list of `scope`, forgetting what a previous unfinished
    /// list of the same scope received.
    pub(crate) fn start(&mut self, scope: &Scope) {
        self.by_scope.insert(scope.clone(), RelistBuffer::default());
    }

    /// The buffer of the list in progress for `scope`, if any.
    pub(crate) fn buffer_mut(&mut self, scope: &Scope) -> Option<&mut RelistBuffer> {
        self.by_scope.get_mut(scope)
    }

    /// Ends the list of `scope` and returns what it received (`None` if no list was in
    /// progress).
    pub(crate) fn finish(&mut self, scope: &Scope) -> Option<RelistBuffer> {
        self.by_scope.remove(scope)
    }

    /// Drops the list in progress for `scope` (the watch failed).
    pub(crate) fn abandon(&mut self, scope: &Scope) {
        self.by_scope.remove(scope);
    }

    /// Number of objects received so far by the list of `scope` (progress of the
    /// section header).
    pub(crate) fn received(&self, scope: &Scope) -> Option<usize> {
        self.by_scope
            .get(scope)
            .map(|buffer| buffer.objects.len() + buffer.undecoded.len())
    }
}

/// Whether the watch of `watch` covers objects of `kind` in `namespace`: same kind, and
/// either a cluster-wide watch or the same namespace.
pub(crate) fn covers(watch: &Scope, kind: Kind, namespace: Option<&str>) -> bool {
    watch.kind == kind && (watch.namespace.is_none() || watch.namespace.as_deref() == namespace)
}

/// Whether the watch of `watch` covers the object `key`.
pub(crate) fn covers_key(watch: &Scope, key: &ObjectKey) -> bool {
    covers(watch, key.kind, key.namespace.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cluster_wide_watch_covers_every_namespace_of_its_kind() {
        let pods = Scope {
            kind: Kind::Pod,
            namespace: None,
        };
        let payments_secrets = Scope {
            kind: Kind::Secret,
            namespace: Some("payments".to_string()),
        };
        assert!(covers(&pods, Kind::Pod, Some("web")));
        assert!(!covers(&pods, Kind::Secret, Some("web")));
        assert!(covers(&payments_secrets, Kind::Secret, Some("payments")));
        assert!(!covers(&payments_secrets, Kind::Secret, Some("web")));
    }

    #[test]
    fn restarting_a_list_forgets_what_it_received() {
        let scope = Scope {
            kind: Kind::Pod,
            namespace: None,
        };
        let mut relists = Relists::new();
        relists.start(&scope);
        relists
            .buffer_mut(&scope)
            .unwrap()
            .objects
            .push(Decoded::Pod(crate::model::Pod::default()));
        assert_eq!(relists.received(&scope), Some(1));
        relists.start(&scope);
        assert_eq!(relists.received(&scope), Some(0));
        assert!(relists.finish(&scope).is_some());
        assert!(relists.finish(&scope).is_none());
    }
}
