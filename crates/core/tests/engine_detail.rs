//! The detail view the engine keeps up to date: `OpenDetail` gives a view
//! built from the state, a change of the object or of an Event about it gives a new
//! one, a deletion keeps the last view greyed, and `CloseDetail` stops the updates.

mod common;
mod engine_support;

use kd_api::detail::{
    ContainerRole, ContainerStateView, DetailPresence, DetailStatus, DetailSummary, DetailView,
};
use kd_api::{Code, Command, CommandMessage, Event, Kind, ObjectKey, UnixMillis};
use kd_core::chain::RECOMPUTE_INTERVAL_MS;
use kd_core::engine::{Engine, UiHandles};
use kd_core::model::{Delta, DeltaOp};

use engine_support::{PodState, S1_PODS, memory_engine, pod, recorded_s1, session_end};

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
    Delta {
        seq: 10_000,
        at_ms: at,
        kind: Kind::Pod,
        namespace: None,
        op: DeltaOp::Applied,
        object: serde_json::value::to_raw_value(&object).ok(),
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
    let refused = |handles: &UiHandles| -> Vec<bool> {
        details(handles)
            .iter()
            .map(|view| view.events_refused)
            .collect()
    };
    assert_eq!(refused(&handles), [false]);

    now += RECOMPUTE_INTERVAL_MS;
    engine.apply_delta(&events_watch(now, None, DeltaOp::WatchError), now);
    engine.tick(now);
    assert_eq!(refused(&handles), [true]);

    now += RECOMPUTE_INTERVAL_MS;
    engine.apply_delta(
        &events_watch(now, Some("payments"), DeltaOp::InitStarted),
        now,
    );
    engine.apply_delta(&events_watch(now, Some("payments"), DeltaOp::InitDone), now);
    engine.tick(now);
    assert_eq!(refused(&handles), [false]);
}
