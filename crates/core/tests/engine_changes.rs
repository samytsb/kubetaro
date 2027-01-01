//! What changed, through the engine: the watches feed the page, the page is sent when it
//! moves, and the store gives it back after a restart, without a word of a message or a
//! value.

mod common;
mod engine_support;

use kd_api::changes::{Change, ChangeList, ChangeQuery, ChangeWhat};
use kd_api::{Code, Command, CommandMessage, Event, Kind, ObjectKey, Scope, UnixMillis};
use kd_core::engine::{Engine, EngineConfig, UiHandles, WarningList};
use kd_core::model::{Delta, DeltaOp};
use serde_json::{Value, json};

use engine_support::{session_start, time_at, uid};

const SECOND: i64 = 1_000;
const MINUTE: i64 = 60 * SECOND;

fn engine(path: &std::path::Path, now: UnixMillis) -> (Engine, UiHandles) {
    let config = EngineConfig {
        store_path: Some(path.to_path_buf()),
        event_capacity: 1_024,
    };
    let (mut engine, handles) = Engine::new(config, now).expect("engine");
    engine.load_snapshot(now).expect("snapshot");
    (engine, handles)
}

fn give(engine: &mut Engine, kind: Kind, op: DeltaOp, object: Option<Value>, now: UnixMillis) {
    let object = object.map(|value| serde_json::value::to_raw_value(&value).expect("JSON"));
    let delta = Delta {
        seq: 0,
        at_ms: now,
        kind,
        namespace: None,
        op,
        object,
        error: None,
    };
    engine.apply_delta(&delta, now);
}

fn list(engine: &mut Engine, kind: Kind, objects: Vec<Value>, now: UnixMillis) {
    give(engine, kind, DeltaOp::InitStarted, None, now);
    for object in objects {
        give(engine, kind, DeltaOp::InitApplied, Some(object), now);
    }
    give(engine, kind, DeltaOp::InitDone, None, now);
}

fn metadata(name: &str, number: u64, version: &str, created: i64) -> Value {
    json!({"name": name, "namespace": "shop", "uid": uid(number), "resourceVersion": version,
        "creationTimestamp": time_at(created)})
}

fn pod(name: &str, number: u64, hash: &str, created: i64) -> Value {
    let mut meta = metadata(name, number, "1", created);
    meta["labels"] = json!({"pod-template-hash": hash});
    meta["ownerReferences"] = json!([{"apiVersion": "apps/v1", "kind": "ReplicaSet",
        "name": format!("api-{hash}"), "uid": uid(900), "controller": true}]);
    json!({"apiVersion": "v1", "kind": "Pod", "metadata": meta,
        "spec": {"containers": [{"name": "api", "image": format!("api:{hash}"),
            "env": [{"name": "TOKEN", "value": "KDCANARY-env"}]}]},
        "status": {"phase": "Running", "conditions": [
            {"type": "Ready", "status": "True", "lastTransitionTime": time_at(created)}]}})
}

fn external_secret(ready: bool, since: i64) -> Value {
    let status = if ready { "True" } else { "False" };
    let reason = if ready {
        "SecretSynced"
    } else {
        "SecretSyncedError"
    };
    json!({"apiVersion": "external-secrets.io/v1", "kind": "ExternalSecret",
        "metadata": metadata("db", 20, "1", -9_000),
        "spec": {"secretStoreRef": {"name": "vault"}, "data": []},
        "status": {"conditions": [{"type": "Ready", "status": status, "reason": reason,
            "message": "could not get KDCANARY-message", "lastTransitionTime": time_at(since)}]}})
}

fn partial(name: &str, number: u64, version: &str) -> Value {
    json!({"apiVersion": "meta.k8s.io/v1", "kind": "PartialObjectMetadata",
        "metadata": metadata(name, number, version, -9_000)})
}

/// Everything the engine lists, as it is when the app opens.
fn lists(engine: &mut Engine, now: UnixMillis) {
    list(engine, Kind::Pod, vec![pod("api-1", 1, "a1", -9_000)], now);
    list(
        engine,
        Kind::ExternalSecret,
        vec![external_secret(true, -8_000)],
        now,
    );
    list(engine, Kind::Secret, vec![partial("db", 30, "5")], now);
    list(
        engine,
        Kind::ConfigMap,
        vec![partial("flags", 40, "6")],
        now,
    );
    list(engine, Kind::Event, vec![], now);
}

fn pages(handles: &UiHandles) -> Vec<ChangeList> {
    handles
        .events
        .try_iter()
        .filter_map(|message| match message.body {
            Event::ChangesUpdated { changes } => Some(*changes),
            _ => None,
        })
        .collect()
}

fn told(page: &ChangeList) -> Vec<(&str, &ChangeWhat)> {
    page.changes()
        .map(|change: &Change| (change.object.name.as_str(), &change.what))
        .collect()
}

#[test]
fn the_watches_feed_the_page_and_the_store_gives_it_back() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("partition.sqlite");
    let start = session_start();
    let (mut engine, handles) = engine(&path, start);
    let subscribe = Command::SubscribeChanges {
        query: ChangeQuery::default(),
    };
    engine.handle_command(&CommandMessage {
        generation: engine.generation(),
        body: subscribe,
    });
    lists(&mut engine, start);
    engine.tick(start);
    let first = pages(&handles);
    assert_eq!(first.len(), 1, "sent at once");
    assert_eq!(told(&first[0]), []);

    let now = start + 10 * SECOND;
    let applied = DeltaOp::Applied;
    give(
        &mut engine,
        Kind::Pod,
        applied,
        Some(pod("api-2", 2, "b2", 10)),
        now,
    );
    give(
        &mut engine,
        Kind::ExternalSecret,
        applied,
        Some(external_secret(false, 11)),
        now + SECOND,
    );
    give(
        &mut engine,
        Kind::Secret,
        applied,
        Some(partial("db", 30, "7")),
        now + 2 * SECOND,
    );
    let gone = Some(partial("flags", 40, "8"));
    give(
        &mut engine,
        Kind::ConfigMap,
        DeltaOp::Deleted,
        gone,
        now + 3 * SECOND,
    );
    for second in 4..30 {
        engine.tick(now + second * SECOND);
    }
    let sent = pages(&handles);
    assert_eq!(sent.len(), 1, "once, then nothing moves");
    let expected = [
        (
            "flags",
            ChangeWhat::Deleted {
                count: 1,
                names: vec!["flags".to_string()],
            },
        ),
        ("db", ChangeWhat::Written { times: 1 }),
        (
            "db",
            ChangeWhat::NotReady {
                reason: Some("SecretSyncedError".to_string()),
                lasted: None,
            },
        ),
        (
            "api",
            ChangeWhat::Version {
                number: None,
                image: Some("api:b2".to_string()),
                before: Some("api:a1".to_string()),
            },
        ),
    ];
    let expected: Vec<(&str, &ChangeWhat)> =
        expected.iter().map(|(name, what)| (*name, what)).collect();
    assert_eq!(told(&sent[0]), expected);

    engine.handle_command(&CommandMessage {
        generation: engine.generation(),
        body: Command::UnsubscribeChanges,
    });
    let secret = ObjectKey::namespaced(Kind::Secret, "shop", "db");
    assert!(engine.state().secrets.contains_key(&secret));
    let closed = now + MINUTE;
    engine.tick(closed);
    assert!(pages(&handles).is_empty());
    engine.publish(closed);
    drop(engine);

    // An hour later, what the list says again is not a change.
    let again = closed + 60 * MINUTE;
    let (mut engine, _handles) = self::engine(&path, again);
    let page = engine.change_page(&ChangeQuery::default(), again);
    assert_eq!(told(&page), expected);
    list(
        &mut engine,
        Kind::Pod,
        vec![pod("api-1", 1, "a1", -9_000), pod("api-2", 2, "b2", 10)],
        again,
    );
    list(
        &mut engine,
        Kind::ExternalSecret,
        vec![external_secret(true, 40)],
        again,
    );
    list(
        &mut engine,
        Kind::Secret,
        vec![partial("db", 30, "9")],
        again,
    );
    list(&mut engine, Kind::ConfigMap, vec![], again);
    list(&mut engine, Kind::Event, vec![], again);
    engine.tick(again + SECOND);
    let page = engine.change_page(&ChangeQuery::default(), again + SECOND);
    assert_eq!(page.changes().count(), 4, "{page:#?}");
    assert_eq!(page.gaps().count(), 1);
    let ended = page.changes().find_map(|change| match change.what {
        ChangeWhat::NotReady { lasted, .. } => lasted,
        _ => None,
    });
    assert_eq!(ended, Some(29 * SECOND), "the time its condition gives");
    engine.publish(again + SECOND);
    let kept: String = engine
        .store()
        .expect("a store")
        .connection()
        .query_row(
            "SELECT group_concat(record) || (SELECT group_concat(value) FROM change_state)
             FROM change_record",
            [],
            |row| row.get(0),
        )
        .unwrap_or_default();
    assert!(
        !kept.contains("KDCANARY") && !kept.contains("could not"),
        "{kept}"
    );
}

#[test]
fn a_save_that_fails_once_loses_no_change() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("partition.sqlite");
    let start = session_start();
    let (mut engine, _handles) = engine(&path, start);
    lists(&mut engine, start);
    engine.tick(start);
    let run = |engine: &Engine, sql: &str| {
        let store = engine.store().expect("a store");
        store.connection().execute_batch(sql).expect("SQL");
    };
    run(
        &engine,
        "CREATE TEMP TRIGGER refuse BEFORE INSERT ON change_record
         BEGIN SELECT RAISE(ABORT, 'refused'); END",
    );
    let failed = start + 10 * SECOND;
    give(
        &mut engine,
        Kind::ExternalSecret,
        DeltaOp::Applied,
        Some(external_secret(false, 10)),
        failed,
    );
    engine.tick(failed);
    run(&engine, "DROP TRIGGER refuse");
    engine.tick(failed + 2 * SECOND);
    drop(engine);

    let again = failed + MINUTE;
    let (engine, _handles) = self::engine(&path, again);
    let page = engine.change_page(&ChangeQuery::default(), again);
    let names: Vec<&str> = told(&page).into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["db"]);
}

/// The last save, as the app closes, is the one that finds the damage: no other comes after it.
#[test]
fn a_file_found_damaged_as_the_app_closes_keeps_the_changes() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("partition.sqlite");
    let start = session_start();
    let (mut engine, handles) = engine(&path, start);
    lists(&mut engine, start);
    engine.tick(start);
    let failed = start + 10 * SECOND;
    give(
        &mut engine,
        Kind::ExternalSecret,
        DeltaOp::Applied,
        Some(external_secret(false, 10)),
        failed,
    );
    engine.tick(failed);
    handles.events.try_iter().for_each(drop);

    // Every page but the first one is damaged while the file is open.
    let connection = engine.store().expect("a store").connection();
    connection
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
        .expect("checkpoint");
    connection
        .execute_batch("PRAGMA shrink_memory")
        .expect("no page in memory");
    let mut bytes = std::fs::read(&path).expect("the file");
    bytes[4_096..].fill(0xff);
    std::fs::write(&path, bytes).expect("write");
    assert_eq!(
        engine.pending_store_changes(),
        0,
        "only the changes are left"
    );
    engine.publish(failed + SECOND);
    let rebuilt = handles.events.try_iter().any(|message| {
        matches!(message.body, Event::Notice { code, .. }
            if code == kd_api::Code::StoreCorruptRebuilt)
    });
    assert!(rebuilt);
    drop(engine);

    let again = failed + MINUTE;
    let (engine, _handles) = self::engine(&path, again);
    let page = engine.change_page(&ChangeQuery::default(), again);
    let names: Vec<&str> = told(&page).into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["db"]);
}

#[test]
fn a_namespace_that_is_not_watched_any_more_deleted_nothing() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("partition.sqlite");
    let start = session_start();
    let (mut engine, _handles) = engine(&path, start);
    list(&mut engine, Kind::Pod, vec![], start);
    let scope = kd_api::Scope {
        kind: Kind::ConfigMap,
        namespace: Some("shop".to_string()),
    };
    for (op, object) in [
        (DeltaOp::InitStarted, None),
        (DeltaOp::InitApplied, Some(partial("flags", 40, "6"))),
        (DeltaOp::InitDone, None),
    ] {
        let object = object.map(|value| serde_json::value::to_raw_value(&value).expect("JSON"));
        let delta = Delta {
            seq: 0,
            at_ms: start,
            kind: Kind::ConfigMap,
            namespace: Some("shop".to_string()),
            op,
            object,
            error: None,
        };
        engine.apply_delta(&delta, start);
    }
    engine.unwatch(&scope, false, start + SECOND);
    engine.tick(start + SECOND);
    let page = engine.change_page(&ChangeQuery::default(), start + SECOND);
    assert_eq!(told(&page), []);
}

/// The Pods are listed before the Events: a container that ended with its Node reads as one that
/// crashed until the Event of the kubelet is there. What does loop is found where it began.
#[test]
fn a_node_that_restarted_is_no_crash_loop_while_its_events_are_read() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("partition.sqlite");
    let all = Scope {
        kind: Kind::Event,
        namespace: None,
    };
    // Its last run ended in error `ago` seconds before the start.
    let ran = |name: &str, number: u64, node: &str, ago: i64| {
        let mut pod = pod(name, number, "a1", -9_000);
        let meta = pod["metadata"].as_object_mut().expect("an object");
        meta.remove("ownerReferences");
        pod["spec"]["nodeName"] = json!(node);
        pod["status"]["containerStatuses"] = json!([{"name": "api", "ready": true,
            "restartCount": 3, "state": {"running": {"startedAt": time_at(30 - ago)}},
            "lastState": {"terminated": {"exitCode": 255, "reason": "Error",
                "finishedAt": time_at(-ago)}}}]);
        pod
    };
    let rebooted = json!({"apiVersion": "v1", "kind": "Event", "type": "Warning",
        "metadata": {"name": "worker-1.1", "namespace": "default", "uid": uid(70),
            "resourceVersion": "9", "creationTimestamp": time_at(-90)},
        "involvedObject": {"kind": "Node", "name": "worker-1"},
        "reason": "Rebooted", "firstTimestamp": time_at(-90), "lastTimestamp": time_at(-90)});
    // What the page of the problems and the one of the changes say.
    let looping = |engine: &Engine, now: UnixMillis| {
        let open = engine.issue_list().open.iter();
        let open: Vec<String> = open.map(|issue| issue.cause.key.name.clone()).collect();
        let page = engine.change_page(&ChangeQuery::default(), now);
        let failing = |change: &&Change| matches!(change.what, ChangeWhat::Failing { .. });
        let failing = page.changes().filter(failing);
        let failing: Vec<(String, UnixMillis)> = failing
            .map(|change| (change.object.name.clone(), change.at))
            .collect();
        (open, failing)
    };
    let start = session_start();
    let quiet = (Vec::new(), Vec::new());
    // The first launch, then one with the cache that it left.
    for launch in 0..2 {
        let now = start + launch * MINUTE;
        let (mut engine, _handles) = engine(&path, now);
        engine.note_watched(&all);
        let web = ran("web", 1, "worker-1", 120);
        let api = ran("api", 2, "worker-2", 120);
        let pods = if launch == 0 {
            vec![web]
        } else {
            vec![web, api]
        };
        list(&mut engine, Kind::Pod, pods, now);
        engine.tick(now + SECOND);
        assert_eq!(looping(&engine, now), quiet, "{launch}: no Event yet");
        list(&mut engine, Kind::Event, Vec::new(), now);
        engine.tick(now + 7 * SECOND);
        assert_eq!(looping(&engine, now), quiet, "{launch}: the first list");
        let event = Some(rebooted.clone());
        give(&mut engine, Kind::Event, DeltaOp::Applied, event, now);
        engine.note_warnings(WarningList::Read, now);
        engine.tick(now + 8 * SECOND);
        let told = if launch == 0 {
            quiet.clone()
        } else {
            let name = "api".to_string();
            (vec![name.clone()], vec![(name, start - 120 * SECOND)])
        };
        assert_eq!(looping(&engine, now), told, "{launch}: both lists");
        engine.publish(now + 9 * SECOND);
    }

    // A cluster that is near answers before the first tick.
    let (mut near, _handles) = engine(&directory.path().join("near.sqlite"), start);
    near.note_watched(&all);
    let api = ran("api", 2, "worker-2", 120);
    list(&mut near, Kind::Pod, vec![api], start);
    list(&mut near, Kind::Event, Vec::new(), start);
    near.note_warnings(WarningList::Read, start);
    near.tick(start + SECOND);
    let name = "api".to_string();
    let told = (vec![name.clone()], vec![(name, start - 120 * SECOND)]);
    assert_eq!(looping(&near, start), told, "between two ticks");

    // Refused, no Event will come: it is said at once, as it is without that right.
    let (mut engine, _handles) = engine(&directory.path().join("refused.sqlite"), start);
    engine.note_watched(&all);
    let web = ran("web", 1, "worker-1", 120);
    list(&mut engine, Kind::Pod, vec![web], start);
    let refused = Delta {
        seq: 0,
        at_ms: start,
        kind: Kind::Event,
        namespace: None,
        op: DeltaOp::WatchError,
        object: None,
        error: Some(Code::RbacForbidden),
    };
    engine.apply_delta(&refused, start);
    engine.tick(start + SECOND);
    assert_eq!(looping(&engine, start).0, ["web"]);
}
