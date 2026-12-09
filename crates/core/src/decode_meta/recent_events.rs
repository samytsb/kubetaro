//! The Events kept in memory.
//!
//! Two server-side filtered watches feed Events (`involvedObject.kind=ExternalSecret` and
//! `type=Warning`), so the same Event can arrive twice. [`RecentEvents`] is the single
//! gate through which Events enter and leave [`State::events`]:
//! - an Event that arrives again is kept once, and a late copy never replaces a newer
//!   version;
//! - the latest [`EVENTS_PER_OBJECT`] Events of each involved object are kept;
//! - at most a global number of Events are kept, the least recently updated one being
//!   evicted first (LRU), because Events count in the memory budget.
//!
//! # One copy, one cap
//!
//! The Events themselves live only in the [`State`]. `RecentEvents` keeps a small index
//! entry per stored Event (its name, involved object, time, count and uid, never its
//! message), and each method that changes the index changes the `State` in the same
//! call, so the two cannot drift apart. [`State::events`] must therefore be changed only
//! through `RecentEvents`; after a snapshot was loaded into the `State`,
//! [`RecentEvents::rebuild`] indexes the Events it holds.
//!
//! # Identity
//!
//! An Event is identified by its namespace and name, the key of [`State::events`]. Two
//! copies with the same uid always share that key (the name of an object never changes),
//! so this also deduplicates by uid. An Event recreated under the same name (with
//! another uid) replaces the old one, as it does in the `State`.

use std::cmp::Reverse;
use std::collections::BTreeMap;

use kd_api::{Kind, ObjectKey, UnixMillis};

use crate::model::event::EVENTS_PER_OBJECT;
use crate::model::{EventCompact, State, Sym, Uid};

/// Default global cap on kept Events.
pub const MAX_EVENTS_KEPT: usize = 5_000;

/// What [`RecentEvents::insert`] did with the Event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventInsertOutcome {
    /// The Event was new; it is stored.
    Added,
    /// An Event with the same key was kept; this version replaced it.
    Replaced,
    /// An Event with the same key and a later time (or the same time and a higher count)
    /// is kept; the incoming copy, a late delivery from the other watch, was ignored.
    OlderCopyIgnored,
    /// Its object already has [`EVENTS_PER_OBJECT`] newer Events: the Event was ignored.
    BeyondObjectCap,
}

/// The result of [`RecentEvents::insert`].
///
/// The `State` is already up to date when this is returned: the caller does not write
/// the Event, nor remove the evicted ones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventInsertion {
    /// What happened to the inserted Event.
    pub outcome: EventInsertOutcome,
    /// Keys (kind [`Kind::Event`]) of the other Events dropped to respect the caps. They
    /// are already removed from the [`State`]; the caller may use them to refresh what
    /// showed them. Never holds the inserted Event.
    pub evicted: Vec<ObjectKey>,
}

impl EventInsertion {
    /// Whether the `State` now holds the inserted Event.
    pub fn stored(&self) -> bool {
        match self.outcome {
            EventInsertOutcome::Added | EventInsertOutcome::Replaced => true,
            EventInsertOutcome::OlderCopyIgnored | EventInsertOutcome::BeyondObjectCap => false,
        }
    }

    /// An insertion that changed nothing.
    fn ignored(outcome: EventInsertOutcome) -> EventInsertion {
        EventInsertion {
            outcome,
            evicted: Vec::new(),
        }
    }
}

/// The namespace and name of an Event: its key in [`State::events`], held as symbols
/// shared with the stored Event.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct EventName {
    namespace: Option<Sym>,
    name: Sym,
}

impl EventName {
    fn of(event: &EventCompact) -> EventName {
        EventName {
            namespace: event.meta.namespace.clone(),
            name: event.meta.name.clone(),
        }
    }

    /// The key of the Event in [`State::events`].
    fn to_key(&self) -> ObjectKey {
        ObjectKey {
            kind: Kind::Event,
            namespace: self
                .namespace
                .as_ref()
                .map(|namespace| namespace.to_string()),
            name: self.name.to_string(),
        }
    }
}

/// The object an Event is about, as written in `involvedObject`. Any kind is grouped,
/// tracked or not, so that the per-object cap also bounds Events about Nodes or
/// ReplicaSets.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct InvolvedKey {
    kind: Sym,
    namespace: Option<Sym>,
    name: Sym,
}

impl InvolvedKey {
    fn of(event: &EventCompact) -> InvolvedKey {
        InvolvedKey {
            kind: event.involved.kind.clone(),
            namespace: event.involved.namespace.clone(),
            name: event.involved.name.clone(),
        }
    }

    fn from_object_key(key: &ObjectKey) -> InvolvedKey {
        InvolvedKey {
            kind: Sym::new(key.kind.as_str()),
            namespace: key.namespace.as_deref().map(Sym::new),
            name: Sym::new(&key.name),
        }
    }
}

/// What the index keeps about one Event stored in the [`State`]: enough to deduplicate,
/// to apply both caps and to remove it, and nothing of its content.
#[derive(Debug, Clone, PartialEq, Eq)]
struct IndexEntry {
    uid: Uid,
    involved: InvolvedKey,
    sort_time: UnixMillis,
    count: u32,
    /// When the Event was last inserted (a counter, for the LRU).
    touch: u64,
}

/// The index of the Events stored in a [`State`], which keeps them deduplicated and
/// bounded.
///
/// Three maps stay in step: `entries` (by Event name), `by_object` (Event names per
/// involved object) and `by_touch` (Event names by insertion order, oldest first, for
/// the LRU eviction).
#[derive(Debug, Clone)]
pub struct RecentEvents {
    capacity: usize,
    entries: BTreeMap<EventName, IndexEntry>,
    by_object: BTreeMap<InvolvedKey, Vec<EventName>>,
    by_touch: BTreeMap<u64, EventName>,
    next_touch: u64,
}

impl Default for RecentEvents {
    fn default() -> Self {
        RecentEvents::new()
    }
}

impl RecentEvents {
    /// An empty index capped at [`MAX_EVENTS_KEPT`] Events.
    pub fn new() -> Self {
        RecentEvents::with_capacity(MAX_EVENTS_KEPT)
    }

    /// An empty index capped at `capacity` Events (at least one).
    pub fn with_capacity(capacity: usize) -> Self {
        RecentEvents {
            capacity: capacity.max(1),
            entries: BTreeMap::new(),
            by_object: BTreeMap::new(),
            by_touch: BTreeMap::new(),
            next_touch: 0,
        }
    }

    /// Number of indexed (stored) Events.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no Event is indexed.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The global cap.
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Whether the Event with this key (kind [`Kind::Event`]) is indexed.
    pub fn contains(&self, key: &ObjectKey) -> bool {
        key.kind == Kind::Event
            && self.entries.contains_key(&EventName {
                namespace: key.namespace.as_deref().map(Sym::new),
                name: Sym::new(&key.name),
            })
    }

    /// Inserts an Event received from a list or a watch into `state`, then applies both
    /// caps, removing the evicted Events from `state`.
    ///
    /// The Event is not stored when a later version of it is kept
    /// ([`EventInsertOutcome::OlderCopyIgnored`]) or when its object already has
    /// [`EVENTS_PER_OBJECT`] newer Events ([`EventInsertOutcome::BeyondObjectCap`]); the
    /// `state` is then left unchanged.
    pub fn insert(&mut self, state: &mut State, event: EventCompact) -> EventInsertion {
        let name = EventName::of(&event);
        let kept = self.entries.get(&name);
        if kept.is_some_and(|kept| is_older_copy(&event, kept)) {
            return EventInsertion::ignored(EventInsertOutcome::OlderCopyIgnored);
        }
        let involved = InvolvedKey::of(&event);
        if self.is_older_than_a_full_object(&name, &involved, event.sort_time()) {
            return EventInsertion::ignored(EventInsertOutcome::BeyondObjectCap);
        }
        let outcome = match self.detach(&name) {
            Some(_) => EventInsertOutcome::Replaced,
            None => EventInsertOutcome::Added,
        };
        self.attach(name.clone(), &event);
        let mut evicted = self.enforce_object_cap(&involved, &name);
        evicted.extend(self.enforce_global_cap(&name));
        state.upsert_event(event);
        for key in &evicted {
            state.remove(key);
        }
        EventInsertion { outcome, evicted }
    }

    /// Removes an Event deleted by a watch, from the index and from `state`; returns
    /// whether it was kept.
    ///
    /// A deletion whose uid differs from the uid of the kept Event (a late deletion of
    /// an Event since recreated under the same name) is ignored. A missing uid (fixtures)
    /// matches any uid.
    pub fn remove(&mut self, state: &mut State, event: &EventCompact) -> bool {
        let name = EventName::of(event);
        let Some(kept) = self.entries.get(&name) else {
            return false;
        };
        if !uids_match(kept.uid, event.meta.uid) {
            return false;
        }
        self.detach(&name);
        state.remove(&name.to_key());
        true
    }

    /// Forgets every indexed Event, in the index and in `state` (before a relist).
    pub fn clear(&mut self, state: &mut State) {
        for name in self.entries.keys() {
            state.remove(&name.to_key());
        }
        self.entries.clear();
        self.by_object.clear();
        self.by_touch.clear();
    }

    /// Indexes the Events already in `state` (a snapshot just loaded), oldest first, and
    /// applies both caps. Returns the keys of the Events removed from `state` to respect
    /// them. Any previous index content is forgotten first.
    pub fn rebuild(&mut self, state: &mut State) -> Vec<ObjectKey> {
        self.entries.clear();
        self.by_object.clear();
        self.by_touch.clear();
        let mut events: Vec<EventCompact> =
            std::mem::take(&mut state.events).into_values().collect();
        // Oldest first, so that the LRU order follows the Event times.
        events.sort_by_key(EventCompact::sort_time);
        let mut dropped = Vec::new();
        for event in events {
            let key = EventName::of(&event).to_key();
            let insertion = self.insert(state, event);
            if !insertion.stored() {
                dropped.push(key);
            }
            dropped.extend(insertion.evicted);
        }
        dropped
    }

    /// The latest Events about an object, newest first, at most [`EVENTS_PER_OBJECT`].
    /// `state` is the one this index was kept in step with.
    pub fn events_for<'s>(&self, state: &'s State, key: &ObjectKey) -> Vec<&'s EventCompact> {
        let involved = InvolvedKey::from_object_key(key);
        let Some(names) = self.by_object.get(&involved) else {
            return Vec::new();
        };
        let mut events: Vec<&EventCompact> = names
            .iter()
            .filter_map(|name| state.events.get(&name.to_key()))
            .collect();
        events.sort_by_key(|event| Reverse(event.sort_time()));
        events.truncate(EVENTS_PER_OBJECT);
        events
    }

    /// Whether an Event at `sort_time` would be the oldest of an object that already has
    /// [`EVENTS_PER_OBJECT`] other Events: it would be evicted at once, so it is not
    /// stored. The kept version of the same Event (`name`) does not count.
    fn is_older_than_a_full_object(
        &self,
        name: &EventName,
        involved: &InvolvedKey,
        sort_time: UnixMillis,
    ) -> bool {
        let Some(names) = self.by_object.get(involved) else {
            return false;
        };
        let other_times: Vec<UnixMillis> = names
            .iter()
            .filter(|other| *other != name)
            .filter_map(|other| self.entries.get(other))
            .map(|entry| entry.sort_time)
            .collect();
        // On equal times, the latest insertion is the newest: only a strictly earlier
        // time makes the incoming Event the oldest.
        other_times.len() >= EVENTS_PER_OBJECT
            && other_times.iter().all(|other_time| sort_time < *other_time)
    }

    /// Adds an Event to the three maps, as the most recently inserted.
    fn attach(&mut self, name: EventName, event: &EventCompact) {
        let touch = self.next_touch;
        self.next_touch += 1;
        let entry = IndexEntry {
            uid: event.meta.uid,
            involved: InvolvedKey::of(event),
            sort_time: event.sort_time(),
            count: event.count,
            touch,
        };
        self.by_touch.insert(touch, name.clone());
        self.by_object
            .entry(entry.involved.clone())
            .or_default()
            .push(name.clone());
        self.entries.insert(name, entry);
    }

    /// Removes an Event from the three maps (not from the `State`).
    fn detach(&mut self, name: &EventName) -> Option<IndexEntry> {
        let entry = self.entries.remove(name)?;
        self.by_touch.remove(&entry.touch);
        if let Some(names) = self.by_object.get_mut(&entry.involved) {
            names.retain(|candidate| candidate != name);
            if names.is_empty() {
                self.by_object.remove(&entry.involved);
            }
        }
        Some(entry)
    }

    /// Drops the oldest Events of `involved` beyond [`EVENTS_PER_OBJECT`], never `keep`
    /// (the Event being inserted). Returns their keys.
    fn enforce_object_cap(&mut self, involved: &InvolvedKey, keep: &EventName) -> Vec<ObjectKey> {
        let mut evicted = Vec::new();
        while let Some(oldest) = self.oldest_beyond_object_cap(involved, keep) {
            self.detach(&oldest);
            evicted.push(oldest.to_key());
        }
        evicted
    }

    /// The oldest Event of `involved` other than `keep`, when the object has more than
    /// [`EVENTS_PER_OBJECT`] Events. "Oldest" is the earliest
    /// [`EventCompact::sort_time`], then the earliest insertion.
    fn oldest_beyond_object_cap(
        &self,
        involved: &InvolvedKey,
        keep: &EventName,
    ) -> Option<EventName> {
        let names = self.by_object.get(involved)?;
        if names.len() <= EVENTS_PER_OBJECT {
            return None;
        }
        names
            .iter()
            .filter(|name| *name != keep)
            .filter_map(|name| self.entries.get(name).map(|entry| (name, entry)))
            .min_by_key(|(_, entry)| (entry.sort_time, entry.touch))
            .map(|(name, _)| name.clone())
    }

    /// Drops the least recently inserted Events beyond the global cap, never `keep` (the
    /// Event being inserted, which is the most recent one). Returns their keys.
    fn enforce_global_cap(&mut self, keep: &EventName) -> Vec<ObjectKey> {
        let mut evicted = Vec::new();
        while self.entries.len() > self.capacity {
            let Some(oldest) = self.by_touch.values().next().cloned() else {
                break;
            };
            if oldest == *keep {
                break;
            }
            self.detach(&oldest);
            evicted.push(oldest.to_key());
        }
        evicted
    }
}

/// Whether `incoming` is an older copy of the kept Event: an earlier time, or the same
/// time and a lower count.
fn is_older_copy(incoming: &EventCompact, kept: &IndexEntry) -> bool {
    (incoming.sort_time(), incoming.count) < (kept.sort_time, kept.count)
}

/// Whether two uids may belong to the same Event; a missing uid matches any.
fn uids_match(kept: Uid, incoming: Uid) -> bool {
    kept == Uid::NIL || incoming == Uid::NIL || kept == incoming
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Meta;
    use crate::model::event::InvolvedObject;

    fn uid(number: u8) -> Uid {
        let mut bytes = [0u8; 16];
        bytes[15] = number;
        Uid(bytes)
    }

    fn event(number: u8, pod: &str, last_at: UnixMillis) -> EventCompact {
        EventCompact {
            meta: Meta {
                name: Sym::new(&format!("{pod}.{number}")),
                namespace: Some(Sym::new("payments")),
                uid: uid(number),
                ..Default::default()
            },
            involved: InvolvedObject {
                kind: Sym::new("Pod"),
                namespace: Some(Sym::new("payments")),
                name: Sym::new(pod),
                uid: None,
            },
            count: 1,
            last_at: Some(last_at),
            ..Default::default()
        }
    }

    fn event_key(name: &str) -> ObjectKey {
        ObjectKey::namespaced(Kind::Event, "payments", name)
    }

    #[test]
    fn a_late_copy_never_replaces_a_newer_version() {
        let mut state = State::new();
        let mut events = RecentEvents::new();
        let mut newer = event(1, "api-0", 2_000);
        newer.count = 5;
        let mut older = event(1, "api-0", 1_000);
        older.count = 4;
        let insertion = events.insert(&mut state, newer);
        assert_eq!(insertion.outcome, EventInsertOutcome::Added);
        assert!(insertion.stored());

        let insertion = events.insert(&mut state, older);
        assert_eq!(insertion.outcome, EventInsertOutcome::OlderCopyIgnored);
        assert!(!insertion.stored());
        assert_eq!(events.len(), 1);
        // The State still holds the newer version.
        let kept = state.events.get(&event_key("api-0.1")).unwrap();
        assert_eq!(kept.count, 5);
    }

    #[test]
    fn global_cap_evicts_the_least_recently_inserted() {
        let mut state = State::new();
        let mut events = RecentEvents::with_capacity(2);
        events.insert(&mut state, event(1, "a", 1_000));
        events.insert(&mut state, event(2, "b", 1_000));
        // Event 1 is updated: event 2 becomes the least recently inserted.
        let mut update = event(1, "a", 2_000);
        update.count = 2;
        let insertion = events.insert(&mut state, update);
        assert_eq!(insertion.outcome, EventInsertOutcome::Replaced);
        let insertion = events.insert(&mut state, event(3, "c", 1_000));
        assert_eq!(insertion.evicted, vec![event_key("b.2")]);
        assert_eq!(events.len(), 2);
        assert_eq!(state.events.len(), 2);
        assert!(!state.contains(&event_key("b.2")));
        assert!(!events.contains(&event_key("b.2")));
    }

    #[test]
    fn remove_and_clear_empty_the_index_and_the_state() {
        let mut state = State::new();
        let mut events = RecentEvents::new();
        let first = event(1, "a", 1_000);
        events.insert(&mut state, first.clone());
        events.insert(&mut state, event(2, "a", 1_000));
        assert!(events.remove(&mut state, &first));
        assert!(!events.remove(&mut state, &first));
        assert_eq!(events.len(), 1);
        assert_eq!(state.events.len(), 1);
        events.clear(&mut state);
        assert!(events.is_empty());
        assert!(state.events.is_empty());
        let pod = ObjectKey::namespaced(Kind::Pod, "payments", "a");
        assert!(events.events_for(&state, &pod).is_empty());
    }

    #[test]
    fn a_late_deletion_of_a_recreated_event_is_ignored() {
        let mut state = State::new();
        let mut events = RecentEvents::new();
        let old = event(1, "a", 1_000);
        // Same name, new uid, later time: the Event was recreated.
        let mut recreated = event(1, "a", 5_000);
        recreated.meta.uid = uid(9);
        events.insert(&mut state, old.clone());
        let insertion = events.insert(&mut state, recreated);
        assert_eq!(insertion.outcome, EventInsertOutcome::Replaced);
        assert_eq!(events.len(), 1);

        assert!(!events.remove(&mut state, &old));
        let kept = state.events.get(&event_key("a.1")).unwrap();
        assert_eq!(kept.meta.uid, uid(9));
    }

    #[test]
    fn events_without_uid_are_deduplicated_by_key() {
        let mut state = State::new();
        let mut events = RecentEvents::new();
        let mut first = event(1, "a", 1_000);
        first.meta.uid = Uid::NIL;
        let mut second = first.clone();
        second.count = 3;
        events.insert(&mut state, first);
        let insertion = events.insert(&mut state, second);
        assert_eq!(insertion.outcome, EventInsertOutcome::Replaced);
        assert_eq!(events.len(), 1);
        assert_eq!(state.events.len(), 1);
    }

    #[test]
    fn an_event_older_than_a_full_object_is_not_stored() {
        let mut state = State::new();
        let mut events = RecentEvents::new();
        for number in 0..EVENTS_PER_OBJECT {
            let number = u8::try_from(number).unwrap();
            events.insert(&mut state, event(number, "a", 10_000));
        }
        let insertion = events.insert(&mut state, event(99, "a", 1_000));
        assert_eq!(insertion.outcome, EventInsertOutcome::BeyondObjectCap);
        assert!(insertion.evicted.is_empty());
        assert!(!state.contains(&event_key("a.99")));
        assert_eq!(state.events.len(), EVENTS_PER_OBJECT);

        // At the same time as the oldest kept Event, the incoming one is the newest.
        let insertion = events.insert(&mut state, event(100, "a", 10_000));
        assert_eq!(insertion.outcome, EventInsertOutcome::Added);
        assert_eq!(insertion.evicted, vec![event_key("a.0")]);
        assert_eq!(state.events.len(), EVENTS_PER_OBJECT);
    }

    #[test]
    fn rebuild_indexes_a_loaded_state_and_applies_the_caps() {
        let mut state = State::new();
        for number in 0..3 {
            state.upsert_event(event(number, "a", 1_000 + i64::from(number)));
        }
        let mut events = RecentEvents::with_capacity(2);
        let dropped = events.rebuild(&mut state);
        // The oldest Event is the least recently inserted: the global cap drops it.
        assert_eq!(dropped, vec![event_key("a.0")]);
        assert_eq!(events.len(), 2);
        assert_eq!(state.events.len(), 2);
        let pod = ObjectKey::namespaced(Kind::Pod, "payments", "a");
        let names: Vec<&str> = events
            .events_for(&state, &pod)
            .into_iter()
            .map(|event| event.meta.name.as_str())
            .collect();
        assert_eq!(names, ["a.2", "a.1"]);
    }

    #[test]
    fn capacity_is_at_least_one() {
        assert_eq!(RecentEvents::with_capacity(0).capacity(), 1);
    }
}
