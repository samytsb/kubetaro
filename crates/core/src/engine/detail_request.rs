//! The detail the UI opened, kept up to date.
//!
//! The view is computed again at most every [`crate::chain::RECOMPUTE_INTERVAL_MS`], and
//! only when the object, an Event about it, what it names (the ExternalSecrets of a store, the
//! Pods that use the Secret of an ExternalSecret, the writers of the Secrets of a Pod), or the
//! freshness of its scope or of the Events changed. A view equal to the last one sent (but for
//! its computation time) is not sent again.

use kd_api::detail::{DetailPresence, DetailSummary, DetailView};
use kd_api::{Kind, ObjectKey, Scope, UnixMillis};

use crate::chain::ChainThrottle;
use crate::detail::{detail_view, uses_secret};
use crate::model::{Pod, State};

/// The detail opened by the UI.
#[derive(Debug, Clone)]
pub(crate) struct DetailRequest {
    key: ObjectKey,
    throttle: ChainThrottle,
    /// The last view sent, `None` before the first one.
    last: Option<DetailView>,
}

impl DetailRequest {
    /// A request for the detail of `key`; the first view is computed at the next tick.
    pub(crate) fn new(key: ObjectKey) -> Self {
        DetailRequest {
            key,
            throttle: ChainThrottle::new(),
            last: None,
        }
    }

    /// The object of the detail.
    pub(crate) fn key(&self) -> &ObjectKey {
        &self.key
    }

    /// Asks for a new view at the next tick (the UI opened the same object again); the
    /// next view is sent even when nothing changed.
    pub(crate) fn refresh(&mut self) {
        self.last = None;
        self.throttle.mark_dirty();
    }

    /// Records that the object `key` changed: the object itself or an Event about it (the engine
    /// reports the involved object of each Event), an ExternalSecret when the object is a store,
    /// which names those that read from it, or a Secret that the Pod uses (the engine reports the
    /// Secret an ExternalSecret writes), which it names with its writer.
    pub(crate) fn note_object_change(&mut self, key: &ObjectKey) {
        let is_named = match self.shown() {
            Some(DetailSummary::Store(_)) => key.kind == Kind::ExternalSecret,
            Some(DetailSummary::Pod(pod)) => {
                key.namespace == self.key.namespace
                    && (pod.references.iter())
                        .any(|used| used.kind == key.kind && used.name == key.name)
            }
            _ => false,
        };
        if *key == self.key || is_named {
            self.throttle.mark_dirty();
        }
    }

    /// Records that the Pod `key` came, changed or went (`pods`: as it was, and as it is): an
    /// ExternalSecret names those that use its Secret.
    pub(crate) fn note_pod_change<'p>(
        &mut self,
        key: &ObjectKey,
        pods: impl IntoIterator<Item = &'p Pod>,
    ) {
        let Some(DetailSummary::ExternalSecret(shown)) = self.shown() else {
            return;
        };
        if key.namespace == self.key.namespace
            && (pods.into_iter()).any(|pod| uses_secret(pod, &shown.target_secret))
        {
            self.throttle.mark_dirty();
        }
    }

    /// What the last view sent shows; before it, one is to come anyway.
    fn shown(&self) -> Option<&DetailSummary> {
        self.last.as_ref().map(|view| &view.summary)
    }

    /// Records that the freshness of `scope` changed.
    pub(crate) fn note_scope_change(&mut self, scope: &Scope) {
        let shown = scope.kind == self.key.kind || scope.kind == Kind::Event;
        let covers = scope.namespace.is_none() || scope.namespace == self.key.namespace;
        if shown && covers {
            self.throttle.mark_dirty();
        }
    }

    /// Computes the view again when its throttle allows it; returns it when it differs
    /// from the last one sent.
    pub(crate) fn recompute(&mut self, state: &State, now: UnixMillis) -> Option<DetailView> {
        if !self.throttle.should_run(now) {
            return None;
        }
        let mut next = detail_view(state, &self.key, now);
        if next.presence == DetailPresence::NotFound
            && let Some(previous) = &self.last
        {
            next = deleted_view(previous, now);
        }
        if self
            .last
            .as_ref()
            .is_some_and(|last| same_content(last, &next))
        {
            return None;
        }
        self.last = Some(next.clone());
        Some(next)
    }
}

/// The last view, marked deleted: it stays readable, greyed (as the chain).
fn deleted_view(previous: &DetailView, now: UnixMillis) -> DetailView {
    let mut view = previous.clone();
    if previous.presence == DetailPresence::Present {
        view.presence = DetailPresence::Deleted { at: now };
    }
    view.computed_at = now;
    view
}

/// Whether two views show the same thing (their computation times aside).
fn same_content(left: &DetailView, right: &DetailView) -> bool {
    let mut right = right.clone();
    right.computed_at = left.computed_at;
    *left == right
}

#[cfg(test)]
mod tests {
    use kd_api::detail::{DetailPresence, DetailSummary};

    use super::*;
    use crate::model::eso::{StoreKind, StoreRef};
    use crate::model::{ExternalSecret, Meta, Pod, SecretStore, Sym};

    #[test]
    fn a_view_is_sent_once_then_only_when_it_changes() {
        let mut state = State::new();
        let key = state.upsert_pod(Pod {
            meta: Meta {
                name: Sym::new("api-0"),
                namespace: Some(Sym::new("payments")),
                ..Meta::default()
            },
            ..Pod::default()
        });
        let mut request = DetailRequest::new(key.clone());
        assert!(request.recompute(&state, 0).is_some());
        request.note_object_change(&key);
        // Dirty, but nothing changed.
        assert!(request.recompute(&state, 1_000).is_none());

        let other = ObjectKey::namespaced(Kind::Pod, "payments", "api-1");
        state.remove(&key);
        request.note_object_change(&other);
        assert!(request.recompute(&state, 2_000).is_none());
        request.note_object_change(&key);
        let deleted = request.recompute(&state, 3_000).unwrap_or_else(|| {
            panic!("the deletion is sent");
        });
        assert_eq!(deleted.presence, DetailPresence::Deleted { at: 3_000 });
    }

    /// The Pods of a busy cluster change all the time: those of no concern cost nothing.
    #[test]
    fn a_pod_that_does_not_use_the_secret_computes_nothing() {
        let mut state = State::new();
        let external_secret = state.upsert_external_secret(ExternalSecret {
            meta: Meta {
                name: Sym::new("db"),
                namespace: Some(Sym::new("payments")),
                ..Meta::default()
            },
            ..ExternalSecret::default()
        });
        let mut request = DetailRequest::new(external_secret);
        assert!(request.recompute(&state, 0).is_some());
        let using = |secret: &str| Pod {
            image_pull_secrets: vec![Sym::new(secret)],
            ..Pod::default()
        };
        let key = |namespace: &str| ObjectKey::namespaced(Kind::Pod, namespace, "api-0");
        request.note_pod_change(&key("payments"), &[using("other")]);
        request.note_pod_change(&key("web"), &[using("db")]);
        assert!(!request.throttle.should_run(1_000));
        request.note_pod_change(&key("payments"), &[using("other"), using("db")]);
        assert!(request.throttle.should_run(1_000));
    }

    #[test]
    fn an_open_store_follows_the_external_secrets_that_read_from_it() {
        let mut state = State::new();
        let meta = |name: &str| Meta {
            name: Sym::new(name),
            namespace: Some(Sym::new("payments")),
            ..Meta::default()
        };
        let store = state.upsert_secret_store(SecretStore {
            meta: meta("vault"),
            ..SecretStore::default()
        });
        let mut request = DetailRequest::new(store);
        assert!(request.recompute(&state, 0).is_some());
        let reader = state.upsert_external_secret(ExternalSecret {
            meta: meta("db"),
            store_ref: StoreRef {
                kind: StoreKind::SecretStore,
                name: Sym::new("vault"),
            },
            ..ExternalSecret::default()
        });
        request.note_object_change(&reader);
        let view = request.recompute(&state, 1_000).expect("the new reader");
        let DetailSummary::Store(summary) = view.summary else {
            panic!("a store summary");
        };
        assert_eq!(summary.readers, [reader]);
    }
}
