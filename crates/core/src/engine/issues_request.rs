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
//! - Nothing here sends a request, opens a detail, asks for a chain or changes the
//!   namespaces of interest: phase 2 computes its chains from the state only.

use kd_api::issues::{ISSUES_INTERVAL_MS, Issue, IssueList};
use kd_api::overview::DeletingObject;
use kd_api::time::is_due;
use kd_api::{Kind, Scope, UnixMillis};

use super::Engine;
use crate::issues::{FullVolume, IssueMemory, IssueTracker};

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

    /// Recomputes the list when due; sends it when subscribed and due.
    pub(super) fn tick_issues(&mut self, now: UnixMillis) {
        if self.issues.tracker.due(now) {
            self.issues
                .tracker
                .recompute(&self.state, self.overview.sampler.readings(), now);
        }
        let generation = self.generation();
        let Some(subscription) = self.issues.subscription.as_mut() else {
            return;
        };
        if !is_due(subscription.sent_at, now, ISSUES_INTERVAL_MS) {
            return;
        }
        let list = self.issues.tracker.list().clone();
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
