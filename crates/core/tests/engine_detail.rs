//! The detail view the engine keeps up to date: `OpenDetail` gives a view
//! built from the state, a change of the object or of an Event about it gives a new
//! one, a deletion keeps the last view greyed, and `CloseDetail` stops the updates.

mod common;
mod engine_support;

use kd_api::detail::{
    ContainerRole, ContainerStateView, DetailPresence, DetailStatus, DetailSummary, DetailView,
    EventsRead,
};
use kd_api::{Code, Command, CommandMessage, Event, Kind, ObjectKey, UnixMillis};
use kd_core::chain::RECOMPUTE_INTERVAL_MS;
use kd_core::decode_meta::decode_event_list;
use kd_core::engine::{DETAIL_READ_AGAIN_MS, DETAIL_REST_MS, Engine, UiHandles};
use kd_core::model::{Delta, DeltaOp, Interner};
use kd_core::resources::ObjectEvents;

use engine_support::{
    PodState, S1_PODS, memory_engine, pod, recorded_s1, session_end, time_at, uid,
};

/// An engine that replayed the recorded S1 session.
fn s1_engine() -> (Engine, UiHandles, UnixMillis) {
    let (mut engine, handles) = memory_engine(1_024);
    engine.replay(&recorded_s1());
    handles.events.try_iter().for_each(drop);
    (engine, handles, session_end())
}

fn send(engine: &mut Engine, body: Command) {
    let message = CommandMessage {
        generation: engine.generation(),
        body,
    };
    engine.handle_command(&message);
}

/// The detail views waiting in the channel.
fn details(handles: &UiHandles) -> Vec<DetailView> {
    handles
        .events
        .try_iter()
        .filter_map(|message| match message.body {
            Event::DetailUpdated { detail } => Some(*detail),
            _ => None,
        })
        .collect()
}

fn s1_pod() -> ObjectKey {
    ObjectKey::namespaced(Kind::Pod, "payments", S1_PODS[0])
}

/// A delta that replaces the S1 Pod with a Pod in `state`.
fn change_pod(at: UnixMillis, state: PodState) -> Delta {
    let object = pod("payments", S1_PODS[0], Some("api-7d9f8"), -3_600, state);
    applied(at, Kind::Pod, &object)
}

/// A delta that adds or changes `object`.
fn applied(at: UnixMillis, kind: Kind, object: &serde_json::Value) -> Delta {
    Delta {
        seq: 10_000,
        at_ms: at,
        kind,
        namespace: None,
        op: DeltaOp::Applied,
        object: serde_json::value::to_raw_value(object).ok(),
        error: None,
    }
}

#[test]
fn an_open_detail_is_sent_from_the_state_then_kept_up_to_date() {
    let (mut engine, handles, mut now) = s1_engine();
    send(&mut engine, Command::OpenDetail { key: s1_pod() });
    assert_eq!(engine.detail_key(), Some(&s1_pod()));
    engine.tick(now);
    let first = details(&handles);
    assert_eq!(first.len(), 1, "one view at the first tick");
    let view = &first[0];
    assert_eq!(view.presence, DetailPresence::Present);
    let DetailStatus::Pod { status, .. } = &view.header.status else {
        panic!("a Pod status");
    };
    assert_eq!(status, "CreateContainerConfigError");
    let DetailSummary::Pod(summary) = &view.summary else {
        panic!("a Pod summary");
    };
    assert_eq!(summary.default_container.as_deref(), Some("app"));
    assert_eq!(summary.containers[0].role, ContainerRole::Regular);
    assert!(matches!(
        &summary.containers[0].state,
        ContainerStateView::Waiting { reason: Some(reason), message: Some(_) }
            if reason == "CreateContainerConfigError"
    ));
    assert!(!summary.containers[0].previous_by_default);

    // Nothing changed: nothing more is sent.
    now += RECOMPUTE_INTERVAL_MS;
    engine.tick(now);
    assert!(details(&handles).is_empty());

    // The Pod starts crash-looping: a new view, with --previous by default.
    now += RECOMPUTE_INTERVAL_MS;
    engine.apply_delta(&change_pod(now, PodState::CrashLoop { restarts: 3 }), now);
    engine.tick(now);
    let updated = details(&handles);
    assert_eq!(updated.len(), 1);
    let DetailSummary::Pod(summary) = &updated[0].summary else {
        panic!("a Pod summary");
    };
    assert!(summary.containers[0].previous_by_default);
    assert_eq!(summary.containers[0].restart_count, 3);
}

#[test]
fn a_deleted_object_keeps_its_last_view_and_close_stops_the_updates() {
    let (mut engine, handles, mut now) = s1_engine();
    send(&mut engine, Command::OpenDetail { key: s1_pod() });
    engine.tick(now);
    let before = details(&handles);
    assert_eq!(before.len(), 1);

    now += RECOMPUTE_INTERVAL_MS;
    let mut deletion = change_pod(now, PodState::Running);
    deletion.op = DeltaOp::Deleted;
    engine.apply_delta(&deletion, now);
    engine.tick(now);
    let deleted = details(&handles);
    assert_eq!(deleted.len(), 1);
    assert_eq!(deleted[0].presence, DetailPresence::Deleted { at: now });
    assert_eq!(deleted[0].summary, before[0].summary, "the last view stays");

    send(&mut engine, Command::CloseDetail);
    assert_eq!(engine.detail_key(), None);
    now += RECOMPUTE_INTERVAL_MS;
    engine.apply_delta(&change_pod(now, PodState::Running), now);
    engine.tick(now);
    assert!(details(&handles).is_empty(), "no update after CloseDetail");
}

#[test]
fn a_stale_open_detail_is_ignored_and_an_unknown_object_is_not_found() {
    let (mut engine, handles, now) = s1_engine();
    let mut generation = engine.generation();
    generation.context_gen += 1;
    engine.handle_command(&CommandMessage {
        generation,
        body: Command::OpenDetail { key: s1_pod() },
    });
    assert_eq!(engine.detail_key(), None, "another context: ignored");

    let gone = ObjectKey::namespaced(Kind::Secret, "payments", "never-seen");
    send(&mut engine, Command::OpenDetail { key: gone });
    engine.tick(now);
    let views = details(&handles);
    assert_eq!(views.len(), 1);
    assert_eq!(views[0].presence, DetailPresence::NotFound);
    assert_eq!(views[0].summary, DetailSummary::Empty);
}

/// The Pods that use the Secret of an ExternalSecret come and go while it is open.
#[test]
fn an_open_external_secret_follows_the_pods_that_use_its_secret() {
    let (mut engine, handles, mut now) = s1_engine();
    let key = ObjectKey::namespaced(Kind::ExternalSecret, "payments", "db-credentials");
    send(&mut engine, Command::OpenDetail { key });
    engine.tick(now);
    let consumers = |handles: &UiHandles| -> Vec<Vec<String>> {
        let views = details(handles).into_iter();
        views
            .map(|view| match view.summary {
                DetailSummary::ExternalSecret(summary) => summary.consumers,
                other => panic!("an ExternalSecret: {other:?}"),
            })
            .collect()
    };
    let before = S1_PODS.map(str::to_string).to_vec();
    assert_eq!(consumers(&handles), std::slice::from_ref(&before));

    let mut say = |engine: &mut Engine, state: PodState, op: DeltaOp| {
        now += RECOMPUTE_INTERVAL_MS;
        let worker = pod("payments", "worker-0", None, -60, state);
        let mut delta = applied(now, Kind::Pod, &worker);
        delta.op = op;
        engine.apply_delta(&delta, now);
        engine.tick(now);
        consumers(&handles)
    };
    let with_worker = [before.clone(), vec!["worker-0".to_string()]].concat();
    let come = say(&mut engine, PodState::MissingKey, DeltaOp::Applied);
    assert_eq!(come, std::slice::from_ref(&with_worker));
    // It is replaced by one that uses it no more, then uses it again, then goes.
    let left = say(&mut engine, PodState::Running, DeltaOp::Applied);
    assert_eq!(left, std::slice::from_ref(&before));
    let back = say(&mut engine, PodState::MissingKey, DeltaOp::Applied);
    assert_eq!(back, [with_worker]);
    let gone = say(&mut engine, PodState::MissingKey, DeltaOp::Deleted);
    assert_eq!(gone, [before]);
}

/// The Pod names the ExternalSecret that writes a Secret it uses.
#[test]
fn an_open_pod_follows_the_external_secret_of_a_secret_it_uses() {
    let (mut engine, handles, mut now) = s1_engine();
    send(&mut engine, Command::OpenDetail { key: s1_pod() });
    engine.tick(now);
    let writers = |handles: &UiHandles| -> Vec<Option<String>> {
        let views = details(handles).into_iter();
        views
            .map(|view| match view.summary {
                DetailSummary::Pod(summary) => summary.references[0].produced_by.clone(),
                other => panic!("a Pod: {other:?}"),
            })
            .collect()
    };
    assert_eq!(writers(&handles), [Some("db-credentials".to_string())]);

    now += RECOMPUTE_INTERVAL_MS;
    let gone = serde_json::json!({"apiVersion": "external-secrets.io/v1", "kind": "ExternalSecret",
        "metadata": {"name": "db-credentials", "namespace": "payments"}});
    let mut delta = applied(now, Kind::ExternalSecret, &gone);
    delta.op = DeltaOp::Deleted;
    engine.apply_delta(&delta, now);
    engine.tick(now);
    assert_eq!(writers(&handles), [None]);
}

/// What the watch of the Events says, in every namespace or in one.
fn events_watch(at: UnixMillis, namespace: Option<&str>, op: DeltaOp) -> Delta {
    Delta {
        seq: 20_000,
        at_ms: at,
        kind: Kind::Event,
        namespace: namespace.map(str::to_string),
        op,
        object: None,
        error: (op == DeltaOp::WatchError).then_some(Code::RbacForbidden),
    }
}

/// A Pod without an Event, and an account that may not read them: the view does not leave it to
/// be guessed. One that may read those of its namespace has them all.
#[test]
fn a_detail_says_that_the_events_are_refused_until_they_are_read() {
    let (mut engine, handles) = memory_engine(1_024);
    let mut now = session_end();
    engine.apply_delta(&change_pod(now, PodState::Running), now);
    send(&mut engine, Command::OpenDetail { key: s1_pod() });
    engine.tick(now);
    let read = |handles: &UiHandles| -> Vec<EventsRead> {
        details(handles)
            .iter()
            .map(|view| view.events_read)
            .collect()
    };
    assert_eq!(read(&handles), [EventsRead::NotYet]);

    now += RECOMPUTE_INTERVAL_MS;
    engine.apply_delta(&events_watch(now, None, DeltaOp::WatchError), now);
    engine.tick(now);
    assert_eq!(read(&handles), [REFUSED]);

    now += RECOMPUTE_INTERVAL_MS;
    engine.apply_delta(
        &events_watch(now, Some("payments"), DeltaOp::InitStarted),
        now,
    );
    engine.apply_delta(&events_watch(now, Some("payments"), DeltaOp::InitDone), now);
    engine.tick(now);
    assert_eq!(read(&handles), [EventsRead::NotYet]);
}

const REFUSED: EventsRead = EventsRead::Failed {
    code: Code::RbacForbidden,
};

/// An Event `name` of the S1 Pod, `seconds` after its creation, as the API server gives it.
fn pod_event(name: &str, event_type: &str, seconds: i64) -> serde_json::Value {
    serde_json::json!({"apiVersion": "v1", "kind": "Event",
        "metadata": {"name": name, "namespace": "payments", "uid": uid(name.bytes().map(u64::from).sum())},
        "involvedObject": {"kind": "Pod", "namespace": "payments", "name": S1_PODS[0]},
        "type": event_type, "reason": name, "message": "said", "count": 1,
        "lastTimestamp": time_at(-3_600 + seconds)})
}

/// What a read of `events` gives.
fn read_of(events: &[serde_json::Value], failed: Option<Code>) -> ObjectEvents {
    let list = serde_json::json!({"kind": "EventList", "apiVersion": "v1", "metadata": {},
        "items": events});
    let mut events = decode_event_list(&list.to_string(), &mut Interner::new())
        .expect("a list of Events")
        .items;
    events.sort_by_key(|event| std::cmp::Reverse(event.sort_time()));
    ObjectEvents { events, failed }
}

/// The watches bring the warnings only. The open detail asks for all the Events of its Pod, shows
/// them with the newer ones of the watches, and asks again when a watch brings one.
#[test]
fn an_open_pod_shows_the_events_read_with_the_newer_ones_of_the_watch() {
    let (mut engine, handles) = memory_engine(1_024);
    let mut now = session_end();
    engine.apply_delta(&change_pod(now, PodState::Running), now);
    let seen = |engine: &mut Engine, name: &str, seconds: i64, now: UnixMillis| {
        engine.apply_delta(
            &applied(now, Kind::Event, &pod_event(name, "Warning", seconds)),
            now,
        );
    };
    // One of a Pod of the same name that is gone.
    seen(&mut engine, "Former", -60, now);
    seen(&mut engine, "BackOff", 30, now);
    send(&mut engine, Command::OpenDetail { key: s1_pod() });
    engine.tick(now);
    let shown = |handles: &UiHandles| {
        let view = details(handles).pop().expect("a view");
        let reasons: Vec<String> = (view.events.into_iter())
            .filter_map(|event| event.reason)
            .collect();
        (view.events_read, reasons.join(" "))
    };
    // While they are read, those already known.
    assert_eq!(
        shown(&handles),
        (EventsRead::NotYet, "BackOff Former".to_string())
    );
    assert_eq!(engine.detail_events_to_read(now), None, "just opened");
    now += DETAIL_REST_MS;
    let ask = engine.detail_events_to_read(now).expect("a first read");
    assert_eq!(ask.namespace.as_deref(), Some("payments"));
    assert_eq!(
        Some(ask.uid.clone()),
        (engine.state().meta(&s1_pod())).map(|meta| meta.uid.to_string())
    );
    now += DETAIL_READ_AGAIN_MS;
    assert_eq!(engine.detail_events_to_read(now), None, "one at a time");
    let whole = [
        pod_event("Scheduled", "Normal", 1),
        pod_event("BackOff", "Warning", 30),
    ];
    engine.apply_detail_events(&ask, read_of(&whole, None));
    engine.tick(now);
    assert_eq!(
        shown(&handles),
        (EventsRead::Done, "BackOff Scheduled".to_string())
    );
    assert_eq!(engine.detail_events_to_read(now), None, "nothing new");

    // A new one is there at once, and all are read again.
    now += RECOMPUTE_INTERVAL_MS;
    seen(&mut engine, "Failed", 40, now);
    engine.tick(now);
    let with_failed = "Failed BackOff Scheduled".to_string();
    assert_eq!(shown(&handles), (EventsRead::Done, with_failed.clone()));
    let again = engine.detail_events_to_read(now).expect("a second read");
    // Not again before some time.
    seen(&mut engine, "Failed", 41, now);
    now += RECOMPUTE_INTERVAL_MS;
    // The answer of the first one, once more: nobody waits for it.
    engine.apply_detail_events(&ask, read_of(&[], None));
    engine.apply_detail_events(&again, read_of(&[], Some(Code::RbacForbidden)));
    engine.tick(now);
    assert_eq!(shown(&handles), (REFUSED, with_failed));
    assert_eq!(engine.detail_events_to_read(now), None, "too soon");
    now += DETAIL_READ_AGAIN_MS;
    assert!(engine.detail_events_to_read(now).is_some());
}

/// The reasons of the Events of a Pod, as its detail shows `whole`.
fn shown_order(whole: &[serde_json::Value]) -> Vec<String> {
    let (mut engine, handles) = memory_engine(1_024);
    let mut now = session_end();
    engine.apply_delta(&change_pod(now, PodState::Running), now);
    send(&mut engine, Command::OpenDetail { key: s1_pod() });
    engine.tick(now);
    assert_eq!(engine.detail_events_to_read(now), None, "just opened");
    now += DETAIL_REST_MS;
    let ask = engine.detail_events_to_read(now).expect("a read");
    engine.apply_detail_events(&ask, read_of(whole, None));
    engine.tick(now);
    let view = details(&handles).pop().expect("a view");
    (view.events.into_iter())
        .filter_map(|event| event.reason)
        .collect()
}

/// The kubelet writes whole seconds and the scheduler a fraction. Within one second the last one
/// written comes first; without its version, the name decides, which ends with the time the Event
/// was made at.
#[test]
fn the_events_of_one_second_are_the_newest_first_too() {
    let event = |reason: &str, made_at: &str, seconds: i64| {
        let mut event = pod_event(reason, "Normal", seconds);
        event["metadata"]["name"] = format!("{}.{made_at}", S1_PODS[0]).into();
        event
    };
    let mut scheduled = event("Scheduled", "18a1f0b2c3d40001", 4);
    let at = scheduled["lastTimestamp"].take();
    let at = at.as_str().expect("a time").replace('Z', ".400000Z");
    scheduled["eventTime"] = at.into();
    let mut whole = vec![
        scheduled,
        event("Pulled", "18a1f0b2c3d40002", 4),
        event("Created", "18a1f0b2c3d40003", 4),
        event("Started", "18a1f0b2c3d40004", 5),
    ];
    let order = ["Started", "Created", "Pulled", "Scheduled"];
    assert_eq!(shown_order(&whole), order);

    // One that happens again keeps its name, and is written again. Its count says nothing of
    // when: "Issuing" came last, "Paused" before the two made in that second.
    whole = vec![
        event("Issuing", "18a1f0b2c3d40001", 4),
        event("Paused", "18a1f0b2c3d40002", 4),
        event("Generated", "18a1f0b2c3d40003", 4),
        event("Requested", "18a1f0b2c3d40004", 4),
    ];
    let written = [("1003", 2), ("998", 3), ("999", 1), ("1002", 1)];
    for (event, (version, count)) in whole.iter_mut().zip(written) {
        event["metadata"]["resourceVersion"] = version.into();
        event["count"] = count.into();
    }
    let order = ["Issuing", "Requested", "Generated", "Paused"];
    assert_eq!(shown_order(&whole), order);
}

/// The kubelet names a static Pod by the hash of its file in the Events about it, as its mirror
/// says in an annotation: the uid of the mirror finds none of them.
#[test]
fn the_events_of_a_static_pod_are_asked_by_the_name_the_kubelet_gives_it() {
    let hash = "3b1f0c7e2d5a49688f0e1d2c3b4a5968";
    let asked = |annotation: Option<&str>| {
        let (mut engine, _handles) = memory_engine(1_024);
        let now = session_end();
        let mut object = pod("payments", S1_PODS[0], None, -3_600, PodState::Running);
        if let Some(value) = annotation {
            object["metadata"]["annotations"] =
                serde_json::json!({"kubernetes.io/config.mirror": value});
        }
        let uid = object["metadata"]["uid"].as_str().map(str::to_string);
        engine.apply_delta(&applied(now, Kind::Pod, &object), now);
        send(&mut engine, Command::OpenDetail { key: s1_pod() });
        assert_eq!(engine.detail_events_to_read(now), None, "just opened");
        let ask = engine.detail_events_to_read(now + DETAIL_REST_MS);
        (ask.expect("a read").uid, uid.expect("a uid"))
    };
    assert_eq!(asked(Some(hash)).0, hash);
    // It goes in a selector: a value that is no hash is not the name of anything.
    for other in [None, Some(""), Some("a,involvedObject.name=b")] {
        let (asked, uid) = asked(other);
        assert_eq!(asked, uid, "{other:?}");
    }
}
