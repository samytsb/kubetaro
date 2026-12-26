//! The host side of the "Pourquoi ?" of an object that is being deleted: what keeps it.
//! Private: it uses kd-core.
//!
//! The live host owns one [`DeletionHost`] on its engine thread. The UI asks for nothing:
//! - when the object open in the detail is being deleted, or starts to be, what keeps it is
//!   read ([`DeletionTask::Read`]). [`Event::DeletionUpdated`] says that it is being read,
//!   then gives it. An object nobody deletes costs no request;
//! - the Pods and the Events come from what the app holds already: the explanation is made
//!   again every [`EXPLAIN_MS`] and sent when it says something else (a Pod went, two
//!   minutes passed);
//! - it is read again when the row of the object changes in its list, after a confirmed
//!   action, and every [`AGAIN_MS`] while the object is there: what keeps it goes elsewhere in
//!   the cluster, where nothing is watched. Never less than [`READ_INTERVAL_MS`] after the
//!   last read, one read at a time;
//! - what the cluster refused (403) is not asked again while the same detail is open;
//! - nothing is read once the detail shows another object or closes: the read in flight is
//!   cancelled and its answer dropped;
//! - offline, what was read stays on screen; it is read again when the connection is back.
//!
//! The two actions of that page (a finalizer taken away, a Pod forced) are offered on what is
//! on screen only: [`DeletionHost::can_remove`] and [`DeletionHost::dead_node`] are asked
//! before their popup opens.

use std::collections::VecDeque;

use kd_api::deletion::{BlockKind, Deletion, DeletionState, Said};
use kd_api::detail::DetailEventType;
use kd_api::resources::cert_manager::ChainRead;
use kd_api::resources::{KindList, ResourceKind};
use kd_api::{Event, EventMessage, Generation, ObjectKey, UnixMillis};
use kd_core::deletion::{DeletionFacts, ReadOutcome, explain};
use kd_core::model::State;
use kd_core::model::event::EventType;
use kd_core::reach::Refusals;
use kd_core::resources::KindFeed;

use crate::detail::EventSink;
use crate::kinds::KindHost;

/// The least time between the starts of two reads.
const READ_INTERVAL_MS: UnixMillis = 3_000;

/// How long after a change the object is read again: its controllers follow a moment later.
const SETTLE_MS: UnixMillis = 1_500;

/// The time between two reads while the object is there.
const AGAIN_MS: UnixMillis = 30_000;

/// How often the open object is looked at in what the app holds.
const LOOK_MS: UnixMillis = 500;

/// How often what was read is explained again.
const EXPLAIN_MS: UnixMillis = 2_000;

/// What the I/O side must do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DeletionTask {
    /// Read what keeps `object`; answer [`DeletionInput`] with `id`.
    Read {
        /// Number of the read.
        id: u64,
        /// The object.
        object: ObjectKey,
        /// Its kind.
        kind: Box<ResourceKind>,
        /// The kinds the cluster serves.
        kinds: Box<KindList>,
        /// What is not asked again.
        refused: Refusals,
    },
    /// Forget the read in flight.
    Cancel,
}

/// What the cluster said for read `id`.
#[derive(Debug)]
pub(crate) struct DeletionInput {
    /// Number of the read.
    pub(crate) id: u64,
    /// What it said.
    pub(crate) outcome: ReadOutcome,
}

/// What the app holds of the open object.
#[derive(Debug, Clone, Default)]
struct Seen {
    /// Whether it is being deleted.
    deleting: bool,
    /// Its kind, once discovery knows it.
    kind: Option<ResourceKind>,
    /// Its newest Warning Event.
    warning: Option<Said>,
}

/// What is on screen.
#[derive(Debug)]
struct Shown {
    facts: Box<DeletionFacts>,
    read_at: UnixMillis,
    deletion: Deletion,
}

/// The object open in the detail.
#[derive(Debug)]
struct Open {
    key: ObjectKey,
    seen: Seen,
    /// Whether its deletion is followed.
    active: bool,
    /// It went: nothing is read until a new one of its name is there.
    ended: bool,
    /// Whether it must be read again.
    dirty: bool,
    /// The number of the read in flight.
    reading: Option<u64>,
    /// No read starts before.
    not_before: UnixMillis,
    /// When it is read again on its own.
    again_at: Option<UnixMillis>,
    look_at: UnixMillis,
    explain_at: UnixMillis,
    refused: Refusals,
    shown: Option<Shown>,
}

impl Open {
    fn new(key: ObjectKey) -> Open {
        Open {
            key,
            seen: Seen::default(),
            active: false,
            ended: false,
            dirty: false,
            reading: None,
            not_before: 0,
            again_at: None,
            look_at: 0,
            explain_at: 0,
            refused: Refusals::default(),
            shown: None,
        }
    }

    /// Something changed: the object is read again once it settled.
    fn changed(&mut self, now: UnixMillis) {
        // A change that follows another one does not put the read off.
        if self.active && !self.dirty {
            self.dirty = true;
            self.not_before = self.not_before.max(now.saturating_add(SETTLE_MS));
        }
    }

    /// What `facts`, read at `read_at`, say now.
    fn explain(
        &self,
        facts: &DeletionFacts,
        read_at: UnixMillis,
        state: &State,
        now: UnixMillis,
    ) -> Deletion {
        Deletion {
            read_at,
            ..explain(facts, self.seen.warning.as_ref(), state, now)
        }
    }
}

/// What keeps the object of the open detail.
#[derive(Debug, Default)]
pub(crate) struct DeletionHost {
    last_id: u64,
    open: Option<Open>,
    outbox: VecDeque<Event>,
}

impl DeletionHost {
    /// No detail open.
    pub(crate) fn new() -> Self {
        DeletionHost::default()
    }

    fn say(&mut self, state: DeletionState) {
        if let Some(open) = &self.open {
            self.outbox.push_back(Event::DeletionUpdated {
                object: open.key.clone(),
                state,
            });
        }
    }

    /// The detail moved: `open` is the object now open (`None`: closed).
    pub(crate) fn navigated(&mut self, open: Option<&ObjectKey>) -> Option<DeletionTask> {
        if self.open.as_ref().map(|held| &held.key) == open && open.is_some() {
            return None;
        }
        let left = self.open.take();
        self.open = open.cloned().map(Open::new);
        left.and_then(|left| left.reading)
            .map(|_| DeletionTask::Cancel)
    }

    /// A list changed: the object is read again when its row did.
    pub(crate) fn kind_feed(&mut self, feed: &KindFeed, now: UnixMillis) {
        let key = match feed {
            KindFeed::Upsert(row) => &row.key,
            KindFeed::Delete(key) => key,
            _ => return,
        };
        if let Some(open) = self.open.as_mut().filter(|open| open.key == *key) {
            if matches!(feed, KindFeed::Upsert(_)) {
                open.ended = false;
            }
            open.changed(now);
        }
    }

    /// A confirmed action was answered: it may have let the object go.
    pub(crate) fn acted(&mut self, now: UnixMillis) {
        if let Some(open) = &mut self.open {
            open.changed(now);
        }
    }

    /// The session ended: its read in flight is over, and the next session reads again.
    pub(crate) fn session_ended(&mut self) {
        if let Some(open) = &mut self.open {
            open.reading = None;
            open.dirty = open.active;
            // Maybe another user, with other rights.
            open.refused = Refusals::default();
        }
    }

    /// Looks at the open object, and gives the read to start now, when one is due and the
    /// host is `connected`.
    pub(crate) fn tick(
        &mut self,
        now: UnixMillis,
        connected: bool,
        state: &State,
        kinds: &KindHost,
    ) -> Option<DeletionTask> {
        let open = self.open.as_ref()?;
        let seen = (now >= open.look_at).then(|| see(&open.key, state, kinds));
        self.follow(now, connected, state, seen, kinds.kinds())
    }

    /// [`DeletionHost::tick`], with what the app holds of the object, when it was looked at.
    fn follow(
        &mut self,
        now: UnixMillis,
        connected: bool,
        state: &State,
        seen: Option<Seen>,
        kinds: &KindList,
    ) -> Option<DeletionTask> {
        if let Some(seen) = seen
            && let Some(said) = self
                .open
                .as_mut()
                .and_then(|open| look(open, seen, state, now))
        {
            self.say(said);
        }
        let open = self.open.as_mut().filter(|open| {
            let due = open.dirty || open.again_at.is_some_and(|at| now >= at);
            connected && open.active && due && open.reading.is_none() && now >= open.not_before
        })?;
        let kind = open.seen.kind.clone()?;
        self.last_id += 1;
        open.dirty = false;
        open.again_at = None;
        open.reading = Some(self.last_id);
        open.not_before = now.saturating_add(READ_INTERVAL_MS);
        Some(DeletionTask::Read {
            id: self.last_id,
            object: open.key.clone(),
            kind: Box::new(kind),
            kinds: Box::new(kinds.clone()),
            refused: open.refused.clone(),
        })
    }

    /// Takes what the cluster said; an answer for another read than the one in flight is
    /// dropped.
    pub(crate) fn apply(&mut self, input: DeletionInput, state: &State, now: UnixMillis) {
        let DeletionInput { id, outcome } = input;
        let Some(open) = self.open.as_mut().filter(|open| open.reading == Some(id)) else {
            return;
        };
        open.reading = None;
        open.shown = None;
        let said = match outcome {
            ReadOutcome::Read(facts) => {
                open.refused = facts.refused.clone();
                open.again_at = Some(now.saturating_add(AGAIN_MS));
                open.explain_at = now.saturating_add(EXPLAIN_MS);
                let deletion = open.explain(&facts, now, state, now);
                open.shown = Some(Shown {
                    facts,
                    read_at: now,
                    deletion: deletion.clone(),
                });
                DeletionState::Read {
                    deletion: Box::new(deletion),
                }
            }
            ReadOutcome::Gone => {
                open.active = false;
                open.ended = true;
                DeletionState::Gone
            }
            ReadOutcome::Unread(read) => {
                // A right that is missing stays missing; a failure may pass.
                if matches!(read, ChainRead::Failed { .. }) {
                    open.again_at = Some(now.saturating_add(AGAIN_MS));
                }
                DeletionState::Unread { read }
            }
        };
        self.say(said);
    }

    /// The deletion of `object` on screen.
    fn shown(&self, object: &ObjectKey) -> Option<&Deletion> {
        let open = self.open.as_ref().filter(|open| open.key == *object)?;
        open.shown.as_ref().map(|shown| &shown.deletion)
    }

    /// Whether taking `finalizer` away from `object` is offered on screen.
    pub(crate) fn can_remove(&self, object: &ObjectKey, finalizer: &str) -> bool {
        self.shown(object).is_some_and(|deletion| {
            let hop = |hop: &&kd_api::deletion::FinalizerHop| hop.name == finalizer;
            deletion
                .finalizers
                .iter()
                .find(hop)
                .is_some_and(|hop| deletion.can_remove(hop))
        })
    }

    /// The Node that does not answer, when deleting the Pod `object` at once is offered on
    /// screen.
    pub(crate) fn dead_node(&self, object: &ObjectKey) -> Option<&str> {
        let deletion = self.shown(object).filter(|deletion| deletion.can_force())?;
        deletion.blocks.iter().find_map(|block| match &block.what {
            BlockKind::NodeDown { node } => Some(node.key.name.as_str()),
            _ => None,
        })
    }

    /// Sends what waits to `sink`, tagged with `generation`, while it has room. Returns
    /// whether anything was sent.
    pub(crate) fn flush(&mut self, generation: Generation, sink: &dyn EventSink) -> bool {
        let mut sent = false;
        while let Some(event) = self.outbox.pop_front() {
            let message = EventMessage {
                generation,
                body: event,
            };
            if let Some(kept) = sink.try_send(message) {
                self.outbox.push_front(kept.body);
                break;
            }
            sent = true;
        }
        sent
    }
}

/// Takes what the app holds of the open object: what to say, when it changes what is shown.
fn look(open: &mut Open, seen: Seen, state: &State, now: UnixMillis) -> Option<DeletionState> {
    open.look_at = now.saturating_add(LOOK_MS);
    open.ended &= seen.deleting;
    let begins = seen.deleting && !open.active && !open.ended;
    open.seen = seen;
    if begins {
        open.active = true;
        open.dirty = true;
        return Some(DeletionState::Reading);
    }
    if now < open.explain_at {
        return None;
    }
    open.explain_at = now.saturating_add(EXPLAIN_MS);
    let mut shown = open.shown.take()?;
    let deletion = open.explain(&shown.facts, shown.read_at, state, now);
    let news = (deletion != shown.deletion).then(|| DeletionState::Read {
        deletion: Box::new(deletion.clone()),
    });
    shown.deletion = deletion;
    open.shown = Some(shown);
    news
}

/// What the engine or the generic detail holds of `key`.
fn see(key: &ObjectKey, state: &State, kinds: &KindHost) -> Seen {
    let in_detail = kinds
        .detail_object(key)
        .and_then(|object| object.pointer("/metadata/deletionTimestamp"))
        .is_some_and(|at| !at.is_null());
    let watched = state
        .meta(key)
        .is_some_and(|meta| meta.deleted_at.is_some());
    if !in_detail && !watched {
        return Seen::default();
    }
    Seen {
        deleting: true,
        kind: kinds.kind_of_key(key),
        warning: warning(key, state, kinds),
    }
}

/// The newest Warning Event about `key`.
fn warning(key: &ObjectKey, state: &State, kinds: &KindHost) -> Option<Said> {
    let said = |reason: String, message: String, at: Option<UnixMillis>| Said {
        source: "Event".to_string(),
        reason,
        message,
        at,
    };
    let watched = state
        .events_for(key)
        .into_iter()
        .find(|event| event.event_type == EventType::Warning)
        .map(|event| {
            let text = |text: Option<String>| text.unwrap_or_default();
            said(
                text(event.reason.as_ref().map(ToString::to_string)),
                text(event.message.as_ref().map(|said| said.as_str().to_string())),
                Some(event.sort_time()),
            )
        });
    watched.or_else(|| {
        kinds
            .detail_events(key)
            .iter()
            .filter(|event| event.event_type == DetailEventType::Warning)
            .max_by_key(|event| event.last_at.or(event.first_at))
            .map(|event| {
                said(
                    event.reason.clone().unwrap_or_default(),
                    event.message.clone().unwrap_or_default(),
                    event.last_at.or(event.first_at),
                )
            })
    })
}

#[cfg(test)]
mod tests;
