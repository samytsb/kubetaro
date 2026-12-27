//! The host side of the "Pourquoi ?" of a Service, of an Ingress and of an HTTPRoute: the way
//! of a request from the object open in the detail. Private: it uses kd-core.
//!
//! The live host owns one [`ReachHost`] on its engine thread. The UI asks for nothing:
//! - opening the detail of one of them reads the way once ([`ReachTask::Read`]), then the
//!   workloads of a namespace only when a selector matches no Pod there
//!   ([`ReachTask::Workloads`]). [`Event::ReachUpdated`] says that it is being read, then gives
//!   it;
//! - the Pods come from the engine, without a request. When those of the way change, the
//!   way is explained again at once with what was read, then read again: the EndpointSlices
//!   follow the Pods;
//! - it is read again when the row of the object changes in its list, after a confirmed
//!   action, and every [`AGAIN_MS`] while something is wrong or could not be read. Never
//!   less than [`READ_INTERVAL_MS`] after the last read, one read at a time. A way that is
//!   whole is not read again on its own;
//! - what the cluster refused (403) is not asked again while the same detail is open;
//! - nothing is read once the detail shows another object or closes: the read in flight is
//!   cancelled and its answer dropped;
//! - offline, what was read stays on screen; it is read again when the connection is back.

use std::collections::VecDeque;

use kd_api::reach::{Reach, ReachState, has_reach};
use kd_api::resources::KindList;
use kd_api::resources::cert_manager::ChainRead;
use kd_api::time::has_come;
use kd_api::{Code, Event, EventMessage, Generation, ObjectKey, UnixMillis};
use kd_core::model::State;
use kd_core::reach::{
    GatewayVersions, ReachFacts, ReadOutcome, Refusals, WorkloadFacts, explain, needs_workloads,
    pods_mark,
};
use kd_core::resources::KindFeed;

use crate::detail::EventSink;

/// The least time between the starts of two reads.
const READ_INTERVAL_MS: UnixMillis = 3_000;

/// How long after a change the way is read again: the EndpointSlices follow the Pods and
/// the Services a moment later.
const SETTLE_MS: UnixMillis = 1_500;

/// The time between two reads while something is wrong: what was fixed is another object
/// (a class, a Secret), and no watch says so.
const AGAIN_MS: UnixMillis = 30_000;

/// How often the Pods of the way are compared with those it was explained with.
const PODS_CHECK_MS: UnixMillis = 500;

/// What the I/O side must do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReachTask {
    /// Read the way from `start`; answer [`ReachInput::Read`] with `id`.
    Read {
        /// Number of the read.
        id: u64,
        /// The Service, the Ingress or the HTTPRoute.
        start: ObjectKey,
        /// The versions the cluster serves the Gateway API in.
        versions: GatewayVersions,
        /// What is not asked again.
        refused: Refusals,
    },
    /// Read the workloads of `namespaces`; answer [`ReachInput::Workloads`] with `id`.
    Workloads {
        /// Number of the read they belong to.
        id: u64,
        /// The namespaces where a selector matches no Pod.
        namespaces: Vec<String>,
        /// What is not asked again.
        refused: Refusals,
    },
    /// Forget the read in flight.
    Cancel,
}

/// What the I/O side answered for read `id`.
#[derive(Debug)]
pub(crate) enum ReachInput {
    /// The way.
    Read {
        /// Number of the read.
        id: u64,
        /// What the cluster said.
        outcome: ReadOutcome,
    },
    /// The workloads.
    Workloads {
        /// Number of the read.
        id: u64,
        /// What the cluster said.
        workloads: WorkloadFacts,
    },
}

/// The way that is on screen.
#[derive(Debug)]
struct Shown {
    facts: ReachFacts,
    workloads: Option<WorkloadFacts>,
    read_at: UnixMillis,
    /// The mark of the Pods it was explained with.
    mark: u64,
}

/// The Service, the Ingress or the HTTPRoute open in the detail.
#[derive(Debug)]
struct Open {
    key: ObjectKey,
    /// Whether the way must be read again.
    dirty: bool,
    /// The number of the read in flight.
    reading: Option<u64>,
    /// What was read and waits for the workloads.
    waiting: Option<ReachFacts>,
    /// No read starts before.
    not_before: UnixMillis,
    /// When it is read again on its own.
    again_at: Option<UnixMillis>,
    /// The next look at the Pods.
    pods_at: UnixMillis,
    refused: Refusals,
    shown: Option<Shown>,
}

impl Open {
    fn new(key: ObjectKey) -> Open {
        Open {
            key,
            dirty: true,
            reading: None,
            waiting: None,
            not_before: 0,
            again_at: None,
            pods_at: 0,
            refused: Refusals::default(),
            shown: None,
        }
    }

    /// Something changed: the way is read again once it settled.
    fn changed(&mut self, now: UnixMillis) {
        // A change that follows another one does not put the read off.
        if !self.dirty {
            self.dirty = true;
            self.not_before = self.not_before.max(now.saturating_add(SETTLE_MS));
        }
    }

    /// Explains what was read at `read_at` with the Pods of now, and keeps it.
    fn explain(
        &mut self,
        facts: ReachFacts,
        workloads: Option<WorkloadFacts>,
        read_at: UnixMillis,
        state: &State,
        now: UnixMillis,
    ) -> Reach {
        let reach = Reach {
            read_at,
            ..explain(&facts, workloads.as_ref(), state, now)
        };
        self.shown = Some(Shown {
            mark: pods_mark(&facts, state),
            facts,
            workloads,
            read_at,
        });
        reach
    }
}

/// Whether the network cut this read, which says nothing of the cluster.
pub(crate) fn was_cut(read: &ChainRead) -> bool {
    matches!(read, ChainRead::Failed { code } if is_cut(*code))
}

/// Whether a read that failed with `code` never reached the cluster.
pub(crate) fn is_cut(code: Code) -> bool {
    matches!(
        code,
        Code::WatchUnreachable | Code::WatchProxyFailed | Code::AuthTlsFailed
    )
}

/// Whether a later read can say something else on its own.
fn unsettled(reach: &Reach) -> bool {
    let failed = |read: &ChainRead| matches!(read, ChainRead::Failed { .. });
    !reach.breaks.is_empty() || reach.reads().any(failed)
}

/// The way of a request from the object of the open detail.
#[derive(Debug, Default)]
pub(crate) struct ReachHost {
    last_id: u64,
    open: Option<Open>,
    outbox: VecDeque<Event>,
}

crate::host::forgets!(ReachHost);

impl ReachHost {
    /// No detail open.
    pub(crate) fn new() -> Self {
        ReachHost::default()
    }

    fn say(&mut self, state: ReachState) {
        if let Some(open) = &self.open {
            self.outbox.push_back(Event::ReachUpdated {
                object: open.key.clone(),
                state,
            });
        }
    }

    /// The detail moved: `open` is the object now open (`None`: closed).
    pub(crate) fn navigated(&mut self, open: Option<&ObjectKey>) -> Option<ReachTask> {
        if self.open.as_ref().map(|held| &held.key) == open && open.is_some() {
            return None;
        }
        let left = self.open.take();
        if let Some(key) = open.filter(|key| has_reach(key.kind)) {
            self.open = Some(Open::new(key.clone()));
            self.say(ReachState::Reading);
        }
        left.and_then(|left| left.reading)
            .map(|_| ReachTask::Cancel)
    }

    /// A list changed: the way is read again when the row of its object did.
    pub(crate) fn kind_feed(&mut self, feed: &KindFeed, now: UnixMillis) {
        let key = match feed {
            KindFeed::Upsert(row) => &row.key,
            KindFeed::Delete(key) => key,
            _ => return,
        };
        if let Some(open) = self.open.as_mut().filter(|open| open.key == *key) {
            open.changed(now);
        }
    }

    /// A confirmed action was answered: it may have repaired or broken the way.
    pub(crate) fn acted(&mut self, now: UnixMillis) {
        if let Some(open) = &mut self.open {
            open.changed(now);
        }
    }

    /// The session ended: its read in flight is over, and the next session reads again.
    pub(crate) fn session_ended(&mut self) {
        if let Some(open) = &mut self.open {
            open.reading = None;
            open.waiting = None;
            open.dirty = true;
            // Maybe another user, with other rights.
            open.refused = Refusals::default();
        }
    }

    /// Whether a way is on screen, that a read would replace.
    pub(crate) fn holds(&self) -> bool {
        self.open.as_ref().is_some_and(|open| open.shown.is_some())
    }

    /// Follows the Pods of the way, and gives the read to start now, when one is due and the
    /// host is `connected`.
    pub(crate) fn tick(
        &mut self,
        now: UnixMillis,
        connected: bool,
        state: &State,
        kinds: &KindList,
    ) -> Option<ReachTask> {
        if let Some(reach) = self
            .open
            .as_mut()
            .and_then(|open| follow_pods(open, state, now))
        {
            self.say(ReachState::Read {
                reach: Box::new(reach),
            });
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
        Some(ReachTask::Read {
            id: self.last_id,
            start: open.key.clone(),
            versions: GatewayVersions::served(kinds),
            refused: open.refused.clone(),
        })
    }

    /// Takes what the I/O side answered, and gives the read of the workloads when it is
    /// needed; an answer for another read than the one in flight is dropped.
    pub(crate) fn apply(
        &mut self,
        input: ReachInput,
        state: &State,
        now: UnixMillis,
    ) -> Option<ReachTask> {
        let id = match &input {
            ReachInput::Read { id, .. } | ReachInput::Workloads { id, .. } => *id,
        };
        let open = self.open.as_mut().filter(|open| open.reading == Some(id))?;
        let (facts, workloads) = match input {
            ReachInput::Read { outcome, .. } => match outcome {
                ReadOutcome::Read(facts) => {
                    open.refused = facts.refused.clone();
                    let namespaces = needs_workloads(&facts, state);
                    if !namespaces.is_empty() {
                        open.waiting = Some(*facts);
                        return Some(ReachTask::Workloads {
                            id,
                            namespaces,
                            refused: open.refused.clone(),
                        });
                    }
                    (*facts, None)
                }
                ReadOutcome::Gone => {
                    open.reading = None;
                    open.shown = None;
                    self.say(ReachState::Gone);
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
                    self.say(ReachState::Unread { read });
                    return None;
                }
            },
            ReachInput::Workloads { workloads, .. } => {
                open.refused = workloads.refused.clone();
                (open.waiting.take()?, Some(workloads))
            }
        };
        open.reading = None;
        let reach = open.explain(facts, workloads, now, state, now);
        open.again_at = unsettled(&reach).then(|| now.saturating_add(AGAIN_MS));
        self.say(ReachState::Read {
            reach: Box::new(reach),
        });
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

/// Looks at the Pods of the way on screen: when they changed, it is to be read again, and
/// what was read is explained with them meanwhile.
fn follow_pods(open: &mut Open, state: &State, now: UnixMillis) -> Option<Reach> {
    if !has_come(open.pods_at, now, PODS_CHECK_MS) {
        return None;
    }
    open.pods_at = now.saturating_add(PODS_CHECK_MS);
    let held = open.shown.as_ref()?;
    let mark = pods_mark(&held.facts, state);
    if mark == held.mark {
        return None;
    }
    let mut shown = open.shown.take()?;
    open.changed(now);
    // The last Pod went: whether somebody scaled its workload to 0 has to be read before
    // anything is said.
    let known = |namespace: &String| {
        let workloads = shown.workloads.as_ref();
        workloads.is_some_and(|workloads| workloads.holds(namespace))
    };
    if !needs_workloads(&shown.facts, state).iter().all(known) {
        shown.mark = mark;
        open.shown = Some(shown);
        return None;
    }
    Some(open.explain(shown.facts, shown.workloads, shown.read_at, state, now))
}

#[cfg(test)]
mod tests;
