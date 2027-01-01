//! The host side of the "Versions" of a Deployment: the history of the Deployment open in
//! the detail. Private: it uses kd-core.
//!
//! The live host owns one [`RolloutHost`] on its engine thread. The UI asks for nothing:
//! - opening the detail of a Deployment reads its versions once
//!   ([`RolloutTask::Read`]), and [`Event::RolloutUpdated`] says so, then gives them;
//! - they are read again when the row of the Deployment changes in its list (a new
//!   version, a Pod more or less) and after a confirmed action, never less than
//!   [`READ_INTERVAL_MS`] after the last read, one read at a time;
//! - nothing is read once the detail shows another object or closes: the read in flight is
//!   cancelled and its answer dropped;
//! - offline, the versions read stay on screen; they are read again when the connection is
//!   back.

use std::collections::VecDeque;

use kd_api::protected::is_deployment;
use kd_api::rollout::{RolloutHistory, RolloutState};
use kd_api::time::has_come;
use kd_api::{Code, Event, EventMessage, Generation, ObjectKey, Params, UnixMillis};
use kd_core::confirmed::WriteObject;
use kd_core::resources::KindFeed;

use crate::detail::EventSink;
use crate::kinds::KindHost;

/// The least time between the starts of two reads.
pub(crate) const READ_INTERVAL_MS: UnixMillis = 3_000;

/// How long after a confirmed action the versions are read again: the Deployment
/// controller first has to number the new one.
const SETTLE_MS: UnixMillis = 1_500;

/// How long after a read that the network cut they are read again.
const AGAIN_MS: UnixMillis = 30_000;

/// What the I/O side must do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RolloutTask {
    /// Read the versions of `deployment`; answer [`RolloutInput`] with `id`.
    Read {
        /// Number of the read.
        id: u64,
        /// The Deployment (its uid is empty: the history says it).
        deployment: WriteObject,
    },
    /// Forget the read in flight.
    Cancel,
}

/// What the I/O side answered for read `id`.
#[derive(Debug)]
pub(crate) struct RolloutInput {
    /// Number of the read.
    pub(crate) id: u64,
    /// The versions, or why they cannot be read.
    pub(crate) result: Result<RolloutHistory, (Code, Params)>,
}

/// The Deployment open in the detail.
#[derive(Debug)]
struct Open {
    key: ObjectKey,
    /// Whether its versions must be read again.
    dirty: bool,
    /// The number of the read in flight.
    reading: Option<u64>,
    /// No read starts before.
    not_before: UnixMillis,
    /// An answer is on screen.
    read: bool,
}

/// The versions of the Deployment of the open detail.
#[derive(Debug, Default)]
pub(crate) struct RolloutHost {
    last_id: u64,
    open: Option<Open>,
    outbox: VecDeque<Event>,
}

crate::host::forgets!(RolloutHost);

impl RolloutHost {
    /// No detail open.
    pub(crate) fn new() -> Self {
        RolloutHost::default()
    }

    /// The detail moved: `open` is the object now open (`None`: closed).
    pub(crate) fn navigated(&mut self, open: Option<&ObjectKey>) -> Option<RolloutTask> {
        if self.open.as_ref().map(|held| &held.key) == open && open.is_some() {
            return None;
        }
        let left = self.open.take();
        if let Some(key) = open.filter(|key| is_deployment(key.kind)) {
            self.outbox.push_back(Event::RolloutUpdated {
                deployment: key.clone(),
                state: RolloutState::Reading,
            });
            self.open = Some(Open {
                key: key.clone(),
                dirty: true,
                reading: None,
                not_before: 0,
                read: false,
            });
        }
        left.and_then(|left| left.reading)
            .map(|_| RolloutTask::Cancel)
    }

    /// A list changed: the versions are read again when the row of the Deployment did.
    pub(crate) fn kind_feed(&mut self, feed: &KindFeed) {
        if let (KindFeed::Upsert(row), Some(open)) = (feed, &mut self.open)
            && row.key == open.key
        {
            open.dirty = true;
        }
    }

    /// A confirmed action was answered: it may have made a new version.
    pub(crate) fn acted(&mut self, now: UnixMillis) {
        if let Some(open) = &mut self.open {
            open.dirty = true;
            open.not_before = open.not_before.max(now.saturating_add(SETTLE_MS));
        }
    }

    /// Takes a read that the network cut: it says nothing of the versions. The answer on
    /// screen stays, and they are read again.
    pub(crate) fn cut(&mut self, input: RolloutInput, now: UnixMillis) {
        let Some(open) = (self.open.as_mut()).filter(|open| open.reading == Some(input.id)) else {
            return;
        };
        open.dirty = true;
        open.not_before = open.not_before.max(now.saturating_add(AGAIN_MS));
        if open.read {
            open.reading = None;
        } else {
            self.apply(input);
        }
    }

    /// The session ended: its read in flight is over, and the next session reads again.
    pub(crate) fn session_ended(&mut self) {
        if let Some(open) = &mut self.open {
            open.reading = None;
            open.dirty = true;
        }
    }

    /// Whether an answer is on screen, that a read would replace.
    pub(crate) fn holds(&self) -> bool {
        self.open.as_ref().is_some_and(|open| open.read)
    }

    /// The read to start now, when one is due and the host is `connected`.
    pub(crate) fn tick(
        &mut self,
        now: UnixMillis,
        connected: bool,
        kinds: &KindHost,
    ) -> Option<RolloutTask> {
        let open = self.open.as_mut().filter(|open| {
            connected
                && open.dirty
                && open.reading.is_none()
                && has_come(open.not_before, now, AGAIN_MS)
        })?;
        // Before discovery answered, the built-in kinds hold the Deployments.
        let kind = kinds.kind_of_key(&open.key)?;
        self.last_id += 1;
        open.dirty = false;
        open.reading = Some(self.last_id);
        open.not_before = now.saturating_add(READ_INTERVAL_MS);
        Some(RolloutTask::Read {
            id: self.last_id,
            deployment: WriteObject {
                group: kind.group.clone(),
                version: kind.version.clone(),
                plural: kind.plural.clone(),
                namespace: open.key.namespace.clone(),
                name: open.key.name.clone(),
                uid: String::new(),
                kind_name: kind.name.clone(),
            },
        })
    }

    /// Takes what the I/O side answered; an answer for another read than the one in flight
    /// is dropped.
    pub(crate) fn apply(&mut self, input: RolloutInput) {
        let Some(open) = self
            .open
            .as_mut()
            .filter(|open| open.reading == Some(input.id))
        else {
            return;
        };
        open.reading = None;
        open.read = true;
        self.outbox.push_back(Event::RolloutUpdated {
            deployment: open.key.clone(),
            state: match input.result {
                Ok(history) => RolloutState::Read { history },
                Err((code, params)) => RolloutState::Failed { code, params },
            },
        });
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

#[cfg(test)]
mod tests;
