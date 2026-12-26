//! A wall clock set back by 10 minutes (by hand, by a time server, a virtual machine that
//! resumes): what the engine does at a pace goes on at once, and a watch that falls silent
//! is still found.

mod common;
mod engine_support;

use std::path::PathBuf;

use kd_api::overview::OverviewRange;
use kd_api::rows::EsoSyncState;
use kd_api::{Command, CommandMessage, Event, Freshness, Kind, ObjectKey, Scope, UnixMillis};
use kd_core::engine::{Engine, EngineConfig, UiHandles};
use kd_core::model::{Delta, DeltaOp};
use serde_json::{Value, json};

use engine_support::{PodState, S1_PODS, pod, recorded_s1, session_end, session_start};

const SECOND: i64 = 1_000;
const MINUTE: i64 = 60 * SECOND;

/// The S1 cluster after `commands`, with its events read, and the time its clock reads
/// once it was set back.
fn set_back(
    store_path: Option<PathBuf>,
    commands: Vec<Command>,
) -> (Engine, UiHandles, UnixMillis) {
    let config = EngineConfig {
        store_path,
        event_capacity: 4_096,
    };
    let (mut engine, handles) = Engine::new(config, session_start()).expect("engine");
    engine.replay(&recorded_s1());
    for body in commands {
        engine.handle_command(&CommandMessage {
            generation: engine.generation(),
            body,
        });
    }
    let now = session_end() + SECOND;
    engine.tick(now);
    handles.events.try_iter().for_each(drop);
    (engine, handles, now - 10 * MINUTE)
}

fn s1_pod() -> ObjectKey {
    ObjectKey::namespaced(Kind::Pod, "payments", S1_PODS[0])
}

fn give(engine: &mut Engine, kind: Kind, op: DeltaOp, object: Option<Value>, now: UnixMillis) {
    let delta = Delta {
        seq: 10_000,
        at_ms: now,
        kind,
        namespace: None,
        op,
        object: object.map(|value| serde_json::value::to_raw_value(&value).expect("JSON")),
        error: None,
    };
    engine.apply_delta(&delta, now);
}

/// The first Pod of S1 runs at last.
fn pod_runs(engine: &mut Engine, now: UnixMillis) {
    let owner = Some("api-7d9f8");
    let object = pod("payments", S1_PODS[0], owner, -3_600, PodState::Running);
    give(engine, Kind::Pod, DeltaOp::Applied, Some(object), now);
}

/// `web/frontend-config`, refreshed every hour, last synced at `refreshed`.
fn synced(refreshed: UnixMillis) -> Value {
    let recorded = recorded_s1();
    let object = recorded
        .iter()
        .filter(|delta| delta.kind == Kind::ExternalSecret)
        .filter_map(Delta::object_json)
        .find(|json| json.contains("frontend-config"))
        .expect("the ExternalSecret of the session");
    let mut object: Value = serde_json::from_str(object).expect("JSON");
    let time = jiff::Timestamp::from_millisecond(refreshed).expect("a time");
    object["status"]["refreshTime"] = json!(time.strftime("%Y-%m-%dT%H:%M:%SZ").to_string());
    object
}

fn events(handles: &UiHandles) -> Vec<Event> {
    handles
        .events
        .try_iter()
        .map(|message| message.body)
        .collect()
}

#[test]
fn the_tables_go_on() {
    let (mut engine, handles, back) = set_back(None, Vec::new());
    let shown = handles.pods.load().view_gen;
    pod_runs(&mut engine, back);
    engine.tick(back);
    assert!(handles.pods.load().view_gen > shown);
}

#[test]
fn a_sync_still_becomes_late() {
    let (mut engine, _handles, back) = set_back(None, Vec::new());
    let object = synced(back - 115 * MINUTE);
    give(
        &mut engine,
        Kind::ExternalSecret,
        DeltaOp::Applied,
        Some(object),
        back,
    );
    let state = |engine: &Engine| {
        engine
            .external_secret_table_rows()
            .find(|row| row.key.name == "frontend-config")
            .map(|row| row.state)
    };
    engine.tick(back);
    assert_eq!(state(&engine), Some(EsoSyncState::Synced));
    engine.tick(back + 6 * MINUTE);
    assert_eq!(state(&engine), Some(EsoSyncState::Late));
}

#[test]
fn the_saves_go_on() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("partition.sqlite");
    let (mut engine, _handles, back) = set_back(Some(path), Vec::new());
    pod_runs(&mut engine, back);
    assert!(engine.pending_store_changes() > 0);
    engine.tick(back);
    assert_eq!(engine.pending_store_changes(), 0);
}

#[test]
fn the_chain_and_the_detail_go_on() {
    let start = s1_pod();
    let commands = vec![
        Command::RequestChain { start },
        Command::OpenDetail { key: s1_pod() },
    ];
    let (mut engine, handles, back) = set_back(None, commands);
    pod_runs(&mut engine, back);
    engine.tick(back);
    let events = events(&handles);
    let has = |wanted: fn(&Event) -> bool| events.iter().any(wanted);
    assert!(has(|event| matches!(event, Event::ChainUpdated { .. })));
    assert!(has(|event| matches!(event, Event::DetailUpdated { .. })));
}

#[test]
fn the_problems_go_on() {
    let (mut engine, handles, back) = set_back(None, vec![Command::SubscribeIssues]);
    let computed = engine.issues_revision();
    for name in S1_PODS {
        let object = pod(
            "payments",
            name,
            Some("api-7d9f8"),
            -3_600,
            PodState::Running,
        );
        give(&mut engine, Kind::Pod, DeltaOp::Applied, Some(object), back);
    }
    engine.tick(back);
    assert!(engine.issues_revision() > computed);
    assert!(
        events(&handles)
            .iter()
            .any(|event| matches!(event, Event::IssuesUpdated { .. }))
    );
}

#[test]
fn the_overview_goes_on() {
    let range = OverviewRange::Hour;
    let (mut engine, handles, back) = set_back(None, vec![Command::SubscribeOverview { range }]);
    pod_runs(&mut engine, back);
    engine.tick(back);
    assert!(
        events(&handles)
            .iter()
            .any(|event| matches!(event, Event::OverviewUpdated { .. }))
    );
}

/// A new minute sends the history whatever the clock did: here it goes back by a few
/// seconds only.
#[test]
fn the_history_of_the_syncs_goes_on() {
    let (mut engine, handles, _) = set_back(None, Vec::new());
    let back = session_end() - 5 * SECOND;
    let minute = |at: UnixMillis| at.div_euclid(MINUTE);
    assert_eq!(minute(back), minute(session_end() + SECOND));
    give(
        &mut engine,
        Kind::ExternalSecret,
        DeltaOp::Applied,
        Some(synced(back - SECOND)),
        back,
    );
    engine.tick(back);
    assert!(
        events(&handles)
            .iter()
            .any(|event| matches!(event, Event::EsoHistoryUpdated { .. }))
    );
}

#[test]
fn a_watch_that_falls_silent_is_still_found() {
    let (mut engine, _handles, back) = set_back(None, Vec::new());
    let pods = Scope {
        kind: Kind::Pod,
        namespace: None,
    };
    let woken = back + 3 * SECOND;
    engine.note_wake(woken);
    assert_eq!(
        engine.state().freshness[&pods],
        Freshness::PossiblyStale { last_proof: woken },
        "never dated in the future"
    );
    let last_proof = woken + SECOND;
    give(&mut engine, Kind::Pod, DeltaOp::Heartbeat, None, last_proof);
    assert_eq!(engine.state().freshness[&pods], Freshness::Live);
    engine.tick(last_proof + 4 * MINUTE);
    assert_eq!(
        engine.state().freshness[&pods],
        Freshness::PossiblyStale { last_proof }
    );
}
