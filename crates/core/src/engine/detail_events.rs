//! The Events of the open detail, read whole. The watches of the engine bring the warnings and
//! the Events of External Secrets only, and [`EVENTS_PER_OBJECT`] of them at most: the host reads
//! all those of the open object when the engine asks ([`EventsAsk`]), once it is open
//! ([`DETAIL_REST_MS`]) and again when a watch brings one about it.
//!
//! [`EVENTS_PER_OBJECT`]: crate::model::event::EVENTS_PER_OBJECT

use std::collections::BTreeMap;

use kd_api::detail::{DetailView, EventsRead};
use kd_api::time::{DurationMillis, is_due};
use kd_api::{Kind, Scope, UnixMillis};

use crate::detail::event_view;
use crate::model::{EventCompact, Meta, State, Sym, Uid};
use crate::resources::ObjectEvents;

/// Time between two reads of the object, or of the Events, of an open detail.
pub const DETAIL_READ_AGAIN_MS: DurationMillis = 2_000;

/// How long a detail is open before its Events are read: a selection that moves with the detail
/// open reads those of the row where it stops, never of each row passed over.
pub const DETAIL_REST_MS: DurationMillis = 250;

/// The Events the host has to read for the open detail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventsAsk {
    /// The engine that asks: the next one may have the rights of another user.
    pub(super) context_gen: u64,
    pub(super) number: u64,
    /// The uid that its Events give the object.
    pub uid: String,
    /// Its namespace.
    pub namespace: Option<String>,
}

/// What was read of the Events of the open detail, and what is to be read.
#[derive(Debug, Clone)]
pub(super) struct DetailEvents {
    /// The object they are about: another one of the same name has its own.
    of: Uid,
    /// `None` until some were read.
    events: Option<Vec<EventCompact>>,
    read: EventsRead,
    /// They are to be read.
    due: bool,
    /// The number of the read in flight.
    asked: Option<u64>,
    asked_at: Option<UnixMillis>,
    /// When a read was first possible.
    opened_at: Option<UnixMillis>,
}

impl DetailEvents {
    pub(super) fn new() -> Self {
        DetailEvents {
            of: Uid::NIL,
            events: None,
            read: EventsRead::NotYet,
            due: true,
            asked: None,
            asked_at: None,
            opened_at: None,
        }
    }

    /// Asks for another read, once the one in flight is over.
    pub(super) fn read_again(&mut self) {
        self.due = true;
    }

    /// The read in flight has no answer to come.
    pub(super) fn lost(&mut self) {
        self.asked = None;
        self.due = true;
    }

    /// The watch of the Events changed its state: a read that failed may succeed.
    pub(super) fn note_scope_change(&mut self, scope: &Scope) {
        if scope.kind == Kind::Event && matches!(self.read, EventsRead::Failed { .. }) {
            self.due = true;
        }
    }

    /// Whether the Events of `object` are to be read at `now`; that read is then the one in
    /// flight, under `number`.
    pub(super) fn ask(&mut self, object: Uid, number: u64, now: UnixMillis) -> bool {
        if object == Uid::NIL {
            return false;
        }
        if object != self.of {
            *self = DetailEvents {
                of: object,
                asked_at: self.asked_at,
                opened_at: self.opened_at,
                ..DetailEvents::new()
            };
        }
        let opened_at = *self.opened_at.get_or_insert(now);
        if !self.due
            || self.asked.is_some()
            || !is_due(Some(opened_at), now, DETAIL_REST_MS)
            || !is_due(self.asked_at, now, DETAIL_READ_AGAIN_MS)
        {
            return false;
        }
        (self.due, self.asked, self.asked_at) = (false, Some(number), Some(now));
        true
    }

    /// The answer to the read `number`; returns whether it was awaited. A failure keeps what was
    /// read before.
    pub(super) fn answer(&mut self, number: u64, read: ObjectEvents) -> bool {
        if self.asked != Some(number) {
            return false;
        }
        self.asked = None;
        self.read = read.state();
        if self.read == EventsRead::Done || (self.events.is_none() && !read.events.is_empty()) {
            self.events = Some(read.events);
        }
        true
    }

    /// Puts what was read in `view`, computed from `state` for the object of `meta`: the Events
    /// read, with those of the watches that are newer.
    pub(super) fn complete(&self, view: &mut DetailView, state: &State, meta: &Meta) {
        if meta.uid != self.of || self.read == EventsRead::NotYet {
            return;
        }
        view.events_read = self.read;
        let Some(read) = &self.events else {
            return;
        };
        let version = |event: &EventCompact| (event.sort_time(), event.count);
        let mut by_name: BTreeMap<&Sym, &EventCompact> = (read.iter())
            .map(|event| (&event.meta.name, event))
            .collect();
        for held in state.events_for(&view.key) {
            let is_newer = match by_name.get(&held.meta.name) {
                Some(read) => version(held) > version(read),
                // Those of an object of the same name that is gone are older.
                None => held.sort_time() >= meta.created_at,
            };
            if is_newer {
                by_name.insert(&held.meta.name, held);
            }
        }
        let mut events: Vec<&EventCompact> = by_name.into_values().collect();
        events.sort_by_key(|event| std::cmp::Reverse(event.sort_time()));
        view.events = events.into_iter().map(event_view).collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{Engine, EngineConfig};
    use crate::model::Pod;

    /// Another engine may have the rights of another user; and an answer that is lost with its
    /// session is asked for again.
    #[test]
    fn an_answer_is_the_one_of_this_engine_and_of_this_session() {
        let config = EngineConfig {
            store_path: None,
            event_capacity: 16,
        };
        let (mut engine, _ui) = Engine::new(config, 0).expect("memory engine");
        let pod = engine.state.upsert_pod(Pod {
            meta: Meta {
                name: Sym::new("api-0"),
                namespace: Some(Sym::new("payments")),
                uid: Uid([1; 16]),
                ..Meta::default()
            },
            ..Pod::default()
        });
        engine.open_detail(&pod);
        assert_eq!(engine.detail_events_to_read(0), None, "passed over, maybe");
        let ask = engine.detail_events_to_read(DETAIL_REST_MS);
        let ask = ask.expect("a read");
        let of_another = EventsAsk {
            context_gen: ask.context_gen + 1,
            ..ask.clone()
        };
        let later = DETAIL_REST_MS + DETAIL_READ_AGAIN_MS;
        engine.apply_detail_events(&of_another, ObjectEvents::default());
        assert_eq!(engine.detail_events_to_read(later), None, "still awaited");
        engine.detail_events_lost();
        assert!(engine.detail_events_to_read(later).is_some());
    }
}
