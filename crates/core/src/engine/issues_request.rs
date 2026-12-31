//! The issue list of the engine ([`kd_api::Command::SubscribeIssues`]).
//!
//! - The list is recomputed whether the UI subscribed or not, so that "Resolved today"
//!   holds what cleared while the Issues screen was closed: at most every
//!   [`ISSUES_INTERVAL_MS`] when an input changed (an object, a scope, a reading), and
//!   every [`kd_api::issues::ISSUES_REFRESH_MS`] for the states that change with time
//!   ([`crate::issues::IssueTracker::due`]).
//! - While subscribed, the list is sent at the first tick after the subscription (a
//!   recompute is allowed at once), then when it changed, at most every
//!   [`ISSUES_INTERVAL_MS`].
//! - A source that answers, is refused or fails, and Pods that are live again after the cache or
//!   a silence, wait for neither interval, and the list is sent before the overview summary: the
//!   page that knows from the summary that everything was read holds the problems of it.
//! - Nothing here sends a request, opens a detail, asks for a chain or changes the
//!   namespaces of interest: phase 2 computes its chains from the state only.

use kd_api::issues::{ISSUES_INTERVAL_MS, Issue, IssueList};
use kd_api::overview::DeletingObject;
use kd_api::time::is_due;
use kd_api::{Freshness, Kind, Scope, UnixMillis};

use super::Engine;
use super::relist::covers;
use crate::issues::{Answers, FullVolume, IssueMemory, IssueTracker};
use crate::model::FirstList;

/// The tracker and the subscription.
#[derive(Debug)]
pub(crate) struct Issues {
    pub(crate) tracker: IssueTracker,
    subscription: Option<Subscription>,
}

#[derive(Debug, Default)]
struct Subscription {
    sent_at: Option<UnixMillis>,
    /// The last list sent, with `at` set to 0 (to compare).
    last_sent: Option<IssueList>,
}

impl Issues {
    /// The issues of an engine started at `now`.
    pub(crate) fn new(now: UnixMillis) -> Self {
        Issues {
            tracker: IssueTracker::new(now),
            subscription: None,
        }
    }
}

impl Engine {
    /// Subscribes to the issue list: it is sent at the next tick.
    pub(super) fn subscribe_issues(&mut self) {
        self.issues.subscription = Some(Subscription::default());
        self.issues.tracker.hurry();
    }

    /// Stops the issue events.
    pub(super) fn unsubscribe_issues(&mut self) {
        self.issues.subscription = None;
        self.outbox.clear_issues();
    }

    /// Takes the Namespaces that are being deleted, from their table: those that do not go
    /// away are issues.
    pub fn note_deleting_namespaces(&mut self, deleting: Vec<DeletingObject>) {
        self.issues.tracker.note_namespaces(deleting);
    }

    /// Takes whether the cluster serves `kind`, as its discovery says
    /// ([`crate::model::State::unserved`]).
    pub fn note_served(&mut self, kind: Kind, served: bool) {
        let unserved = &mut self.state.unserved;
        let changed = if served {
            unserved.remove(&kind)
        } else {
            unserved.insert(kind)
        };
        if changed {
            self.note_scope_change(&Scope {
                kind,
                namespace: None,
            });
        }
    }

    /// Takes the volumes nearly full, which are issues; `None` while nobody can tell.
    pub fn note_full_volumes(&mut self, volumes: Option<Vec<FullVolume>>) {
        self.issues.tracker.note_volumes(volumes);
    }

    /// The host starts the watch of `scope`: the issues say that they wait for its first list
    /// ([`crate::model::State::awaited`]). What the cache kept of it does not wait, but the
    /// Events: without the latest, a Node that restarted reads as containers that crash. One
    /// that failed is no news when it starts again: it stays so until it answers.
    pub fn note_watched(&mut self, scope: &Scope) {
        if scope.namespace.is_none() {
            // A new session: it says again which namespaces it watches one by one, and one that
            // was dropped meanwhile is not awaited for ever.
            let cluster_wide = |of: &Scope| of.kind != scope.kind || of.namespace.is_none();
            self.state.awaited.retain(|of, _| cluster_wide(of));
        }
        let held = |(of, freshness): (&Scope, &Freshness)| match freshness {
            // Of a namespace, it says nothing of another one.
            Freshness::Cache { .. } => {
                of.kind == scope.kind
                    && scope.kind != Kind::Event
                    && (scope.namespace.is_none()
                        || covers(of, scope.kind, scope.namespace.as_deref()))
            }
            Freshness::Forbidden { .. } => of == scope,
            _ => false,
        };
        if !self.watches.is_listed(scope) && !self.state.freshness.iter().any(held) {
            let first = self.state.awaited.entry(scope.clone());
            first.or_insert(FirstList::Reading);
            // They may answer before the next tick.
            self.changes.awaited_events |= self.state.awaits_events();
        }
    }

    /// The second list of the Events of the whole cluster, the Warning Events, has answered: it
    /// was read or refused. The Events now hold all that they will.
    pub fn note_events_answered(&mut self) {
        let events = Scope {
            kind: Kind::Event,
            namespace: None,
        };
        if self.state.awaited.remove(&events).is_some() {
            self.note_scope_change(&events);
        }
    }

    /// Recomputes the list when due; sends it when subscribed and due.
    pub(super) fn tick_issues(&mut self, now: UnixMillis) {
        let readings = self.overview.sampler.readings();
        let tracker = &mut self.issues.tracker;
        tracker.note_answers(&self.state, readings);
        if tracker.due(now) {
            tracker.recompute(&self.state, readings, now);
        }
        let generation = self.generation();
        let Some(subscription) = self.issues.subscription.as_mut() else {
            return;
        };
        let list = self.issues.tracker.list();
        let sent = subscription.last_sent.as_ref();
        let answered = sent.is_some_and(|sent| Answers::of(sent) != Answers::of(list));
        if !answered && !is_due(subscription.sent_at, now, ISSUES_INTERVAL_MS) {
            return;
        }
        let list = list.clone();
        let comparable = IssueList {
            at: 0,
            ..list.clone()
        };
        if subscription.last_sent.as_ref() == Some(&comparable) {
            return;
        }
        subscription.sent_at = Some(now);
        subscription.last_sent = Some(comparable);
        self.outbox.send_issues(generation, list);
    }

    /// The last issue list computed (tests).
    pub fn issue_list(&self) -> &IssueList {
        self.issues.tracker.list()
    }

    /// Every open issue, the worst first ([`IssueTracker::open_issues`]).
    pub fn open_issues(&self) -> &[Issue] {
        self.issues.tracker.open_issues()
    }

    /// How many times the issue list was computed (tests).
    pub fn issues_revision(&self) -> u64 {
        self.issues.tracker.revision()
    }

    /// What the next engine of this context keeps of the issues (resolved today,
    /// first-seen times, the start of the app).
    pub fn issue_memory(&self) -> IssueMemory {
        self.issues.tracker.memory()
    }

    /// Takes over the issues of the previous engine of this context.
    pub fn restore_issue_memory(&mut self, memory: IssueMemory) {
        self.issues.tracker.restore(memory);
    }
}

#[cfg(test)]
mod tests {
    use kd_api::Code;
    use kd_api::issues::IssueSource;

    use super::*;
    use crate::engine::EngineConfig;
    use crate::model::{Delta, DeltaOp};

    fn engine() -> Engine {
        let config = EngineConfig {
            store_path: None,
            event_capacity: 16,
        };
        Engine::new(config, 0).expect("an engine in memory").0
    }

    fn scope(kind: Kind, namespace: Option<&str>) -> Scope {
        Scope {
            kind,
            namespace: namespace.map(str::to_string),
        }
    }

    /// The cache kept the Pods of `shop`: it says nothing of a namespace picked since.
    #[test]
    fn the_cache_of_a_namespace_says_nothing_of_another_one() {
        let mut engine = engine();
        let shop = scope(Kind::Pod, Some("shop"));
        let kept = Freshness::Cache { at: 0 };
        engine.state.freshness.insert(shop.clone(), kept);
        engine.note_watched(&scope(Kind::Pod, None));
        engine.note_watched(&shop);
        engine.tick(1);
        assert!(!engine.issue_list().unanswered.contains(&IssueSource::Pods));
        engine.note_watched(&scope(Kind::Pod, Some("web")));
        engine.tick(2);
        assert!(engine.issue_list().unanswered.contains(&IssueSource::Pods));
    }

    /// External Secrets may be installed without the ClusterSecretStores: nothing is missing.
    #[test]
    fn a_kind_of_store_that_the_cluster_does_not_serve_is_not_missing() {
        let mut engine = engine();
        let stores = scope(Kind::ClusterSecretStore, None);
        engine.note_watched(&stores);
        let not_found = Delta {
            seq: 1,
            at_ms: 1,
            kind: stores.kind,
            namespace: None,
            op: DeltaOp::WatchError,
            object: None,
            error: Some(Code::WatchError),
        };
        engine.apply_delta(&not_found, 1);
        engine.tick(1);
        assert_eq!(engine.issue_list().failed, [IssueSource::SecretStores]);
        engine.note_served(stores.kind, false);
        engine.tick(2);
        assert_eq!(engine.issue_list().failed, []);
    }
}
