//! The host side of "Pourquoi ça ne scale pas ?": the road of a scale-up from the object open
//! in the detail, and the room for a Pod that waits for some. Private: it uses kd-core.
//!
//! The live host owns one [`ScalingHost`] on its engine thread. The UI asks for nothing:
//! - opening the detail of an autoscaler, of an object of KEDA or of a workload reads the
//!   road once ([`ScalingTask::Read`]), then, only when one of its Pods waits for room on a
//!   Node, whether something adds one ([`ScalingTask::Room`]). [`Event::ScalingUpdated`] says
//!   that it is being read, then gives it, or says that there is nothing to follow;
//! - of a Pod nothing is asked until it waits for room: the app watches it already;
//! - the Pods come from the engine, without a request. When those of the road change, it is
//!   read again; and what was read is explained again every [`LOOK_MS`], and sent when it says
//!   something else;
//! - it is read again when the row of one of its objects changes in its list, after a
//!   confirmed action, and every [`AGAIN_MS`] while there is a road: its numbers move, and no
//!   watch says so. Never less than [`READ_INTERVAL_MS`] after the last read, one read at a
//!   time;
//! - what the cluster refused (403) is not asked again while the same detail is open;
//! - nothing is read once the detail shows another object or closes: the read in flight is
//!   cancelled and its answer dropped;
//! - offline, what was read stays on screen; it is read again when the connection is back.

use std::collections::VecDeque;

use kd_api::resources::KindList;
use kd_api::resources::cert_manager::ChainRead;
use kd_api::scaling::{ScalingState, has_scaling, may_scale};
use kd_api::time::has_come;
use kd_api::{Event, EventMessage, Generation, Kind, ObjectKey, UnixMillis};
use kd_core::model::State;
use kd_core::reach::Refusals;
use kd_core::resources::KindFeed;
use kd_core::scaling::{
    ReadOutcome, RoomFacts, ScalingFacts, WaitingPod, explain, waiting_mark, waiting_pod,
};

use crate::detail::EventSink;
use crate::reach::was_cut;

/// The least time between the starts of two reads.
const READ_INTERVAL_MS: UnixMillis = 3_000;

/// How long after a change the road is read again: the controllers follow a moment later.
const SETTLE_MS: UnixMillis = 1_500;

/// The time between two reads while there is a road.
const AGAIN_MS: UnixMillis = 30_000;

/// How often the Pods of the road are looked at, and what was read is explained again.
const LOOK_MS: UnixMillis = 1_000;

/// What the I/O side must do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ScalingTask {
    /// Read the road from `start`; answer [`ScalingInput::Read`] with `id`.
    Read {
        /// Number of the read.
        id: u64,
        /// The object of the detail.
        start: ObjectKey,
        /// The kinds the cluster serves.
        kinds: Box<KindList>,
        /// What is not asked again.
        refused: Refusals,
    },
    /// Read whether something adds a Node for `pod`; answer [`ScalingInput::Room`] with `id`.
    Room {
        /// Number of the read it belongs to.
        id: u64,
        /// The Pod that waits for the longest.
        pod: WaitingPod,
        /// The kinds the cluster serves.
        kinds: Box<KindList>,
        /// What is not asked again.
        refused: Refusals,
    },
    /// Forget the read in flight.
    Cancel,
}

/// What the I/O side answered for read `id`.
#[derive(Debug)]
pub(crate) enum ScalingInput {
    /// The road.
    Read {
        /// Number of the read.
        id: u64,
        /// What the cluster said.
        outcome: ReadOutcome,
    },
    /// The room.
    Room {
        /// Number of the read.
        id: u64,
        /// What the cluster said.
        room: Box<RoomFacts>,
    },
}

/// What was read, and what was said of it.
#[derive(Debug)]
struct Shown {
    facts: Box<ScalingFacts>,
    room: Option<Box<RoomFacts>>,
    read_at: UnixMillis,
    /// The mark of the Pods it was read with.
    mark: u64,
    said: ScalingState,
}

/// The object open in the detail.
#[derive(Debug)]
struct Open {
    key: ObjectKey,
    /// Whether the road must be read again.
    dirty: bool,
    /// The number of the read in flight.
    reading: Option<u64>,
    /// What was read and waits for the room.
    waiting: Option<Box<ScalingFacts>>,
    /// No read starts before.
    not_before: UnixMillis,
    /// When it is read again on its own.
    again_at: Option<UnixMillis>,
    /// The next look at the Pods.
    look_at: UnixMillis,
    refused: Refusals,
    shown: Option<Shown>,
}

impl Open {
    fn new(key: ObjectKey) -> Open {
        Open {
            // The app watches the Pods: one is read about once it is seen to wait for room.
            dirty: key.kind != Kind::Pod,
            key,
            reading: None,
            waiting: None,
            not_before: 0,
            again_at: None,
            look_at: 0,
            refused: Refusals::default(),
            shown: None,
        }
    }

    /// Something changed: the road is read again once it settled.
    fn changed(&mut self, now: UnixMillis) {
        // A change that follows another one does not put the read off.
        if !self.dirty {
            self.dirty = true;
            self.not_before = self.not_before.max(now.saturating_add(SETTLE_MS));
        }
    }

    /// Whether `key` is the object, or one of those its road goes through.
    fn has(&self, key: &ObjectKey) -> bool {
        if self.key == *key {
            return true;
        }
        let Some(ScalingState::Read { scaling }) = self.shown.as_ref().map(|shown| &shown.said)
        else {
            return false;
        };
        let keda = scaling.keda.as_ref().map(|hop| &hop.key);
        let autoscaler = scaling.autoscaler.as_ref().map(|hop| &hop.key);
        let target = scaling.target.as_ref().and_then(|hop| hop.key.as_ref());
        [keda, autoscaler, target].contains(&Some(key))
    }
}

/// What `facts`, read at `read_at`, say now.
fn state_of(
    facts: &ScalingFacts,
    room: Option<&RoomFacts>,
    read_at: UnixMillis,
    state: &State,
    now: UnixMillis,
) -> ScalingState {
    match explain(facts, room, state, now) {
        Some(mut scaling) => {
            scaling.read_at = read_at;
            ScalingState::Read {
                scaling: Box::new(scaling),
            }
        }
        None => ScalingState::Nothing,
    }
}

/// The road of a scale-up from the object of the open detail.
#[derive(Debug, Default)]
pub(crate) struct ScalingHost {
    last_id: u64,
    open: Option<Open>,
    outbox: VecDeque<Event>,
}

crate::host::forgets!(ScalingHost);

impl ScalingHost {
    /// No detail open.
    pub(crate) fn new() -> Self {
        ScalingHost::default()
    }

    fn say(&mut self, state: ScalingState) {
        if let Some(open) = &self.open {
            self.outbox.push_back(Event::ScalingUpdated {
                object: open.key.clone(),
                state,
            });
        }
    }

    /// The detail moved: `open` is the object now open (`None`: closed).
    pub(crate) fn navigated(&mut self, open: Option<&ObjectKey>) -> Option<ScalingTask> {
        if self.open.as_ref().map(|held| &held.key) == open && open.is_some() {
            return None;
        }
        let left = self.open.take();
        let is_followed = |kind: Kind| kind == Kind::Pod || has_scaling(kind) || may_scale(kind);
        if let Some(key) = open.filter(|key| is_followed(key.kind)) {
            self.open = Some(Open::new(key.clone()));
            if key.kind != Kind::Pod {
                self.say(ScalingState::Reading);
            }
        }
        left.and_then(|left| left.reading)
            .map(|_| ScalingTask::Cancel)
    }

    /// A list changed: the road is read again when the row of one of its objects did.
    pub(crate) fn kind_feed(&mut self, feed: &KindFeed, now: UnixMillis) {
        let key = match feed {
            KindFeed::Upsert(row) => &row.key,
            KindFeed::Delete(key) => key,
            _ => return,
        };
        if let Some(open) = self.open.as_mut().filter(|open| open.has(key)) {
            open.changed(now);
        }
    }

    /// A confirmed action was answered: it may have let the Pods come, or stopped them.
    pub(crate) fn acted(&mut self, now: UnixMillis) {
        // Of a Pod only what the app watches says that there is something to read.
        if let Some(open) = self.open.as_mut().filter(|open| open.key.kind != Kind::Pod) {
            open.changed(now);
        }
    }

    /// The session ended: its read in flight is over, and the next session reads again.
    pub(crate) fn session_ended(&mut self) {
        if let Some(open) = &mut self.open {
            open.reading = None;
            open.waiting = None;
            open.dirty = open.key.kind != Kind::Pod || open.shown.is_some();
            // Maybe another user, with other rights.
            open.refused = Refusals::default();
        }
    }

    /// Whether a road is on screen, that a read would replace.
    pub(crate) fn holds(&self) -> bool {
        self.open.as_ref().is_some_and(|open| open.shown.is_some())
    }

    /// Follows the Pods of the road, and gives the read to start now, when one is due and the
    /// host is `connected`.
    pub(crate) fn tick(
        &mut self,
        now: UnixMillis,
        connected: bool,
        state: &State,
        kinds: &KindList,
    ) -> Option<ScalingTask> {
        if let Some(said) = self.open.as_mut().and_then(|open| look(open, state, now)) {
            self.say(said);
        }
        let open = self.open.as_mut().filter(|open| {
            let due = open.dirty || open.again_at.is_some_and(|at| has_come(at, now, AGAIN_MS));
            connected
                && due
                && open.reading.is_none()
                && has_come(open.not_before, now, READ_INTERVAL_MS)
        })?;
        self.last_id += 1;
        open.dirty = false;
        open.again_at = None;
        open.reading = Some(self.last_id);
        open.not_before = now.saturating_add(READ_INTERVAL_MS);
        Some(ScalingTask::Read {
            id: self.last_id,
            start: open.key.clone(),
            kinds: Box::new(kinds.clone()),
            refused: open.refused.clone(),
        })
    }

    /// Takes what the I/O side answered, and gives the read of the room when a Pod waits for
    /// some; an answer for another read than the one in flight is dropped.
    pub(crate) fn apply(
        &mut self,
        input: ScalingInput,
        state: &State,
        kinds: &KindList,
        now: UnixMillis,
    ) -> Option<ScalingTask> {
        let id = match &input {
            ScalingInput::Read { id, .. } | ScalingInput::Room { id, .. } => *id,
        };
        let open = self.open.as_mut().filter(|open| open.reading == Some(id))?;
        let (facts, room) = match input {
            ScalingInput::Read { outcome, .. } => match outcome {
                ReadOutcome::Read(facts) => {
                    open.refused = facts.refused.clone();
                    if let Some(pod) = waiting_pod(&facts, state) {
                        open.waiting = Some(facts);
                        return Some(ScalingTask::Room {
                            id,
                            pod,
                            kinds: Box::new(kinds.clone()),
                            refused: open.refused.clone(),
                        });
                    }
                    (facts, None)
                }
                ReadOutcome::Gone => {
                    open.reading = None;
                    open.shown = None;
                    self.say(ScalingState::Gone);
                    return None;
                }
                ReadOutcome::Unread(read) if open.shown.is_some() && was_cut(&read) => {
                    open.reading = None;
                    open.again_at = Some(now.saturating_add(AGAIN_MS));
                    return None;
                }
                ReadOutcome::Unread(read) => {
                    open.reading = None;
                    open.shown = None;
                    open.refused.note_read(&read, open.key.namespace.as_deref());
                    // A right that is missing stays missing; a failure may pass.
                    if matches!(read, ChainRead::Failed { .. }) {
                        open.again_at = Some(now.saturating_add(AGAIN_MS));
                    }
                    self.say(ScalingState::Unread { read });
                    return None;
                }
            },
            ScalingInput::Room { room, .. } => {
                open.refused = room.refused.clone();
                (open.waiting.take()?, Some(room))
            }
        };
        open.reading = None;
        let said = state_of(&facts, room.as_deref(), now, state, now);
        open.again_at = (said != ScalingState::Nothing).then(|| now.saturating_add(AGAIN_MS));
        open.look_at = now.saturating_add(LOOK_MS);
        open.shown = Some(Shown {
            mark: waiting_mark(&facts, state),
            facts,
            room,
            read_at: now,
            said: said.clone(),
        });
        self.say(said);
        None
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

/// Looks at the Pods of the road: when they changed, it is to be read again, and what was read
/// is explained with them meanwhile. What to say, when it is something else.
fn look(open: &mut Open, state: &State, now: UnixMillis) -> Option<ScalingState> {
    if !has_come(open.look_at, now, LOOK_MS) {
        return None;
    }
    open.look_at = now.saturating_add(LOOK_MS);
    if open.shown.is_none() {
        let begins = open.key.kind == Kind::Pod
            && !open.dirty
            && open.reading.is_none()
            && waiting_pod(&ScalingFacts::of_pod(&open.key), state).is_some();
        open.dirty |= begins;
        return begins.then_some(ScalingState::Reading);
    }
    let shown = open.shown.as_mut()?;
    let mark = waiting_mark(&shown.facts, state);
    let has_changed = mark != shown.mark;
    shown.mark = mark;
    // Another Pod waits, or the first one: whether something adds a Node for it has to be
    // read before anything is said.
    let read_for = shown.room.as_ref().map(|room| room.pod());
    let waits = waiting_pod(&shown.facts, state);
    let is_known = waits
        .as_ref()
        .is_none_or(|pod| read_for == Some(pod.uid.as_str()));
    let news = is_known
        .then(|| {
            let room = shown.room.as_deref();
            state_of(&shown.facts, room, shown.read_at, state, now)
        })
        .filter(|said| *said != shown.said);
    if let Some(said) = &news {
        shown.said = said.clone();
    }
    if has_changed || !is_known {
        open.changed(now);
    }
    news
}

#[cfg(test)]
mod tests;
