//! Events decoder: an Event is attached to its object.
//! Also: deduplication of the two Event watches, the 20-per-object cap, the global cap
//! and the sanitizers.

mod common;

use kd_api::{Code, Kind, ObjectKey};
use kd_core::decode_meta::{
    EventInsertOutcome, RecentEvents, decode_event, decode_event_list, display_safe,
};
use kd_core::model::event::{EVENTS_PER_OBJECT, EventType};
use kd_core::model::time::parse_rfc3339_millis;
use kd_core::model::{EventCompact, Interner, State, Uid};

fn millis(text: &str) -> i64 {
    parse_rfc3339_millis(text).expect("RFC 3339 time")
}

fn decode_fixture(relative: &str, interner: &mut Interner) -> EventCompact {
    decode_event(&common::fixture_as_json(relative), interner).expect("Event fixture decodes")
}

fn pod_key() -> ObjectKey {
    ObjectKey::namespaced(Kind::Pod, "payments", "api-0")
}

fn external_secret_key() -> ObjectKey {
    ObjectKey::namespaced(Kind::ExternalSecret, "payments", "db")
}

#[test]
fn decoded_event_is_attached_to_its_object() {
    let mut interner = Interner::new();
    let failed_mount = decode_fixture("events/pod-failedmount.yaml", &mut interner);
    let scheduled = decode_fixture("events/pod-scheduled.yaml", &mut interner);
    let update_failed = decode_fixture("events/externalsecret-updatefailed.yaml", &mut interner);

    assert_eq!(failed_mount.involved_key(), Some(pod_key()));
    assert_eq!(update_failed.involved_key(), Some(external_secret_key()));
    assert_eq!(
        failed_mount.involved.uid,
        Some(Uid::parse("0f8e6a1c-3b2d-4c5e-9f10-a1b2c3d4e5f6").unwrap())
    );

    let mut state = State::new();
    let failed_mount_key = state.upsert_event(failed_mount);
    let scheduled_key = state.upsert_event(scheduled);
    let update_failed_key = state.upsert_event(update_failed);
    assert_eq!(
        failed_mount_key,
        ObjectKey::namespaced(Kind::Event, "payments", "api-0.187a3c5d9e0f1a2b")
    );

    // Newest first: FailedMount (08:09) before Scheduled (08:00:30).
    let pod_events: Vec<ObjectKey> = state
        .events_for(&pod_key())
        .into_iter()
        .map(|event| event.meta.key(Kind::Event))
        .collect();
    assert_eq!(pod_events, [failed_mount_key, scheduled_key]);

    let secret_events = state.events_for(&external_secret_key());
    assert_eq!(secret_events.len(), 1);
    assert_eq!(secret_events[0].meta.key(Kind::Event), update_failed_key);
}

#[test]
fn old_style_event_fields_are_kept() {
    let mut interner = Interner::new();
    let event = decode_fixture("events/pod-failedmount.yaml", &mut interner);
    assert_eq!(event.event_type, EventType::Warning);
    assert_eq!(event.reason.as_deref(), Some("FailedMount"));
    assert_eq!(
        event.message.as_ref().map(|message| message.as_str()),
        Some("MountVolume.SetUp failed for volume \"db\" : secret \"db\" not found")
    );
    assert_eq!(event.count, 5);
    assert_eq!(event.first_at, Some(millis("2026-11-14T08:01:00Z")));
    assert_eq!(event.last_at, Some(millis("2026-11-14T08:09:00Z")));
    assert_eq!(event.meta.created_at, millis("2026-11-14T08:01:00Z"));
}

#[test]
fn new_style_event_uses_series_and_redacts_tokens() {
    let mut interner = Interner::new();
    let event = decode_fixture("events/externalsecret-updatefailed.yaml", &mut interner);
    assert_eq!(event.count, 12);
    assert_eq!(event.first_at, Some(millis("2026-11-14T07:00:00.250Z")));
    assert_eq!(event.last_at, Some(millis("2026-11-14T08:05:00.500Z")));

    let message = event
        .message
        .as_ref()
        .map(|message| message.as_str())
        .unwrap();
    assert!(message.contains("provider rejected Bearer [redacted] and [redacted]"));
    for text in [format!("{event:?}"), serde_json::to_string(&event).unwrap()] {
        assert!(!text.contains("kd-witness"));
        assert!(!text.contains("a2Qtd2l0bmVzcw"));
    }
}

#[test]
fn event_list_keeps_good_items_and_sanitizes_messages() {
    let json = common::fixture_as_json("events/events.list.yaml");
    let mut interner = Interner::new();
    let list = decode_event_list(&json, &mut interner).unwrap();
    assert_eq!(list.resource_version.as_deref(), Some("70000"));
    assert_eq!(list.items.len(), 3);

    assert_eq!(list.undecoded.len(), 1);
    let undecoded = &list.undecoded[0];
    assert_eq!(undecoded.kind, Kind::Event);
    assert_eq!(undecoded.name.as_deref(), Some("api-0.187a3c5d44444444"));
    assert_eq!(undecoded.code, Code::DecodeInvalidTimestamp);
    assert_eq!(undecoded.json_path, "lastTimestamp");

    let back_off = &list.items[1];
    let message = back_off
        .message
        .as_ref()
        .map(|message| message.as_str())
        .unwrap();
    assert_eq!(
        message,
        "Back-off restarting [31mfailed[0m container ipa in pod api-0"
    );
    assert_eq!(display_safe(message), message);

    // Kubelet writes the node name as the uid of Node Events; the Event still decodes,
    // but the core does not track Nodes.
    let node_event = &list.items[2];
    assert_eq!(node_event.involved.uid, None);
    assert_eq!(node_event.involved_key(), None);
}

#[test]
fn the_same_event_from_both_watches_is_kept_once() {
    let mut interner = Interner::new();
    // The `involvedObject.kind=ExternalSecret` watch delivers the latest version...
    let latest = decode_fixture("events/externalsecret-updatefailed.yaml", &mut interner);
    // ...and the `type=Warning` watch delivers an older copy (series count 11) later.
    let json = common::fixture_as_json("events/events.list.yaml");
    let older_copy = decode_event_list(&json, &mut interner)
        .unwrap()
        .items
        .remove(0);
    assert_eq!(older_copy.meta.uid, latest.meta.uid);

    let mut state = State::new();
    let mut events = RecentEvents::new();
    let insertion = events.insert(&mut state, latest);
    assert_eq!(insertion.outcome, EventInsertOutcome::Added);
    assert!(insertion.stored());
    let insertion = events.insert(&mut state, older_copy);
    assert_eq!(insertion.outcome, EventInsertOutcome::OlderCopyIgnored);
    assert!(!insertion.stored());

    // The State holds a single copy: the latest version, not the late one.
    assert_eq!(state.events.len(), 1);
    let kept = events.events_for(&state, &external_secret_key());
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].count, 12);
    assert_eq!(state.events_for(&external_secret_key())[0].count, 12);
}

/// A Warning about `api-0` whose last time is `minute` minutes after midnight.
fn numbered_pod_event(number: usize, minute: usize, interner: &mut Interner) -> EventCompact {
    let json = format!(
        r#"{{"kind":"Event","apiVersion":"v1",
            "metadata":{{"name":"api-0.{number:04}","namespace":"payments",
                "uid":"00000000-0000-4000-8000-{number:012}"}},
            "involvedObject":{{"kind":"Pod","namespace":"payments","name":"api-0"}},
            "type":"Warning","reason":"BackOff","count":1,
            "lastTimestamp":"2026-11-14T00:{minute:02}:00Z"}}"#
    );
    decode_event(&json, interner).expect("generated Event decodes")
}

#[test]
fn only_the_latest_twenty_events_per_object_are_kept() {
    let mut interner = Interner::new();
    let mut state = State::new();
    let mut events = RecentEvents::new();
    let mut evicted = Vec::new();
    let mut ignored = Vec::new();
    // 25 Events, delivered out of order: minute 24 first, then 0, 1, ..., 23.
    let minutes = std::iter::once(24).chain(0..24);
    for (number, minute) in minutes.enumerate() {
        let event = numbered_pod_event(number, minute, &mut interner);
        let key = event.meta.key(Kind::Event);
        let insertion = events.insert(&mut state, event);
        if !insertion.stored() {
            ignored.push(key);
        }
        evicted.extend(insertion.evicted);
    }

    // The five oldest (minutes 0 to 4) were stored, then evicted as newer ones came.
    assert!(ignored.is_empty());
    assert_eq!(evicted.len(), 5);
    assert_eq!(events.len(), EVENTS_PER_OBJECT);
    let kept = events.events_for(&state, &pod_key());
    assert_eq!(kept.len(), EVENTS_PER_OBJECT);
    // Newest first, and the five oldest are gone.
    assert_eq!(kept[0].last_at, Some(millis("2026-11-14T00:24:00Z")));
    assert_eq!(kept[19].last_at, Some(millis("2026-11-14T00:05:00Z")));

    // The State was kept in step by `insert` itself: one copy, the same cap.
    assert_eq!(state.events.len(), EVENTS_PER_OBJECT);
    for key in &evicted {
        assert!(!state.contains(key));
    }
    assert_eq!(state.events_for(&pod_key()), kept);

    // A 26th Event older than all twenty is not stored at all.
    let too_old = numbered_pod_event(99, 1, &mut interner);
    let too_old_key = too_old.meta.key(Kind::Event);
    let insertion = events.insert(&mut state, too_old);
    assert_eq!(insertion.outcome, EventInsertOutcome::BeyondObjectCap);
    assert!(insertion.evicted.is_empty());
    assert!(!state.contains(&too_old_key));
    assert_eq!(state.events.len(), EVENTS_PER_OBJECT);
}

#[test]
fn global_cap_bounds_events_across_objects() {
    let mut interner = Interner::new();
    let mut state = State::new();
    let mut events = RecentEvents::with_capacity(3);
    let failed_mount = decode_fixture("events/pod-failedmount.yaml", &mut interner);
    let scheduled = decode_fixture("events/pod-scheduled.yaml", &mut interner);
    let update_failed = decode_fixture("events/externalsecret-updatefailed.yaml", &mut interner);
    let json = common::fixture_as_json("events/events.list.yaml");
    let node_event = decode_event_list(&json, &mut interner)
        .unwrap()
        .items
        .remove(2);

    events.insert(&mut state, failed_mount);
    events.insert(&mut state, scheduled);
    events.insert(&mut state, update_failed);
    let insertion = events.insert(&mut state, node_event);

    let failed_mount_key = ObjectKey::namespaced(Kind::Event, "payments", "api-0.187a3c5d9e0f1a2b");
    assert_eq!(events.len(), 3);
    assert_eq!(state.events.len(), 3);
    assert!(!state.contains(&failed_mount_key));
    assert_eq!(events.events_for(&state, &pod_key()).len(), 1);
    assert_eq!(state.events_for(&pod_key()).len(), 1);
    assert_eq!(insertion.evicted, [failed_mount_key]);
}

#[test]
fn a_loaded_snapshot_is_indexed_and_capped() {
    let mut interner = Interner::new();
    // A store snapshot writes Events straight into the State.
    let mut state = State::new();
    for number in 0..25 {
        state.upsert_event(numbered_pod_event(number, number, &mut interner));
    }
    let mut events = RecentEvents::new();
    let dropped = events.rebuild(&mut state);

    assert_eq!(dropped.len(), 5);
    assert_eq!(events.len(), EVENTS_PER_OBJECT);
    assert_eq!(state.events.len(), EVENTS_PER_OBJECT);
    for key in &dropped {
        assert!(!state.contains(key));
    }
    let kept = events.events_for(&state, &pod_key());
    assert_eq!(kept[19].last_at, Some(millis("2026-11-14T00:05:00Z")));
}
