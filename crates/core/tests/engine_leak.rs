//! Leak test of the whole path: raw deltas
//! carrying witness values go through the decoders and the engine into the store; the
//! witness, plain or base64, never appears in the state, the chain JSON, the events sent
//! to the UI (the overview summary and series included) or the bytes of any store file
//! (`-wal` and `-shm` included, with the overview samples written).

mod common;
mod engine_support;

use std::path::Path;

use kd_api::{Command, CommandMessage, Kind, ObjectKey, UnixMillis};
use kd_core::engine::{Engine, EngineConfig};
use kd_core::model::{Delta, DeltaOp};
use serde_json::{Value, json};

use engine_support::{session_start, time_at, uid};

const WITNESS: &str = "kd-witness";
const WITNESS_BASE64: &str = "a2Qtd2l0bmVzcw==";

fn delta(
    seq: u64,
    kind: Kind,
    namespace: Option<&str>,
    op: DeltaOp,
    object: Option<Value>,
) -> Delta {
    Delta {
        seq,
        at_ms: session_start() + i64::try_from(seq).expect("small seq"),
        kind,
        namespace: namespace.map(str::to_string),
        op,
        object: object.map(|value| serde_json::value::to_raw_value(&value).expect("JSON")),
        error: None,
    }
}

/// One complete list of one watch, numbered from `first_seq`.
fn list(first_seq: u64, kind: Kind, namespace: Option<&str>, objects: Vec<Value>) -> Vec<Delta> {
    let mut deltas = vec![delta(
        first_seq,
        kind,
        namespace,
        DeltaOp::InitStarted,
        None,
    )];
    for object in objects {
        let seq = first_seq + u64::try_from(deltas.len()).expect("small list");
        deltas.push(delta(
            seq,
            kind,
            namespace,
            DeltaOp::InitApplied,
            Some(object),
        ));
    }
    let seq = first_seq + u64::try_from(deltas.len()).expect("small list");
    deltas.push(delta(seq, kind, namespace, DeltaOp::InitDone, None));
    deltas
}

fn last_applied() -> String {
    format!(r#"{{"apiVersion":"v1","kind":"Secret","data":{{"password":"{WITNESS_BASE64}"}}}}"#)
}

fn witness_pod() -> Value {
    json!({
        "apiVersion": "v1",
        "kind": "Pod",
        "metadata": {
            "name": "api-0", "namespace": "payments", "uid": uid(1),
            "creationTimestamp": time_at(-60),
            "annotations": {
                "kubectl.kubernetes.io/last-applied-configuration": last_applied(),
                "example.com/token": WITNESS,
            },
        },
        "spec": {
            "nodeName": "kwok-node-0",
            "containers": [{
                "name": "app",
                // Images are kept since the generic browser.
                "image": "registry.example/app:1",
                "command": ["/bin/app", format!("--token={WITNESS}")],
                "env": [
                    {"name": "PLAIN", "value": WITNESS},
                    {"name": "DB_PASSWORD", "valueFrom": {"secretKeyRef": {"name": "db", "key": "password"}}},
                ],
            }],
        },
        "status": {
            "phase": "Pending",
            // Kept, sanitized: see `witness_store`.
            "message": format!("The node was low on resource: memory. Bearer {WITNESS}"),
            "conditions": [{"type": "Ready", "status": "False", "reason": "ContainersNotReady",
                "message": format!("Bearer {WITNESS}")}],
            "containerStatuses": [{
                "name": "app", "ready": false, "restartCount": 0,
                "state": {"waiting": {"reason": "CreateContainerConfigError",
                    "message": "couldn't find key password in Secret payments/db"}},
                "lastState": {"terminated": {"reason": "Error", "exitCode": 1,
                    "message": WITNESS, "finishedAt": time_at(-30)}},
            }],
        },
    })
}

fn witness_store() -> Value {
    json!({
        "apiVersion": "external-secrets.io/v1",
        "kind": "SecretStore",
        "metadata": {"name": "source", "namespace": "payments", "uid": uid(2),
            "annotations": {"kubectl.kubernetes.io/last-applied-configuration": last_applied()}},
        "spec": {"provider": {"fake": {"data": [{"key": "db", "value": WITNESS}]}}},
        // Raw cluster messages are kept (sanitized): a witness in a message is planted as
        // a token form that the sanitizer redacts.
        "status": {"conditions": [{"type": "Ready", "status": "False", "reason": "ValidationFailed",
            "message": format!("denied for Bearer {WITNESS_BASE64}"),
            "lastTransitionTime": time_at(-120)}]},
    })
}

fn witness_external_secret() -> Value {
    json!({
        "apiVersion": "external-secrets.io/v1",
        "kind": "ExternalSecret",
        "metadata": {"name": "db", "namespace": "payments", "uid": uid(3)},
        "spec": {
            "secretStoreRef": {"kind": "SecretStore", "name": "source"},
            "target": {"name": "db", "template": {"data": {"password": format!("{{{{ .x }}}}{WITNESS}")}}},
            "data": [{"secretKey": "password", "remoteRef": {"key": "db", "property": "password"}}],
        },
        "status": {"conditions": [{"type": "Ready", "status": "False", "reason": "SecretSyncedError",
            "message": "could not get secret data from provider",
            "lastTransitionTime": time_at(-100)}]},
    })
}

fn witness_secret() -> Value {
    json!({
        "apiVersion": "meta.k8s.io/v1",
        "kind": "PartialObjectMetadata",
        "metadata": {
            "name": "db", "namespace": "payments", "uid": uid(4),
            "annotations": {"kubectl.kubernetes.io/last-applied-configuration": last_applied()},
            "managedFields": [{"manager": "eso", "fieldsV1": {"f:data": {"f:user": {}}}}],
        },
    })
}

fn witness_event() -> Value {
    json!({
        "apiVersion": "v1",
        "kind": "Event",
        "metadata": {"name": "api-0.1", "namespace": "payments", "uid": uid(5)},
        "involvedObject": {"kind": "Pod", "namespace": "payments", "name": "api-0"},
        "type": "Warning",
        "reason": "Failed",
        "message": format!("Error: couldn't find key password in Secret payments/db, Bearer {WITNESS}"),
        "lastTimestamp": time_at(-10),
    })
}

/// Asserts that no file of `directory` holds a witness.
fn assert_no_witness_in_files(directory: &Path) {
    let mut scanned = 0;
    for entry in std::fs::read_dir(directory).expect("store directory") {
        let path = entry.expect("entry").path();
        let bytes = std::fs::read(&path).expect("store file");
        for witness in [WITNESS, WITNESS_BASE64] {
            let found = bytes
                .windows(witness.len())
                .any(|window| window == witness.as_bytes());
            assert!(!found, "{witness} found in {}", path.display());
        }
        scanned += 1;
    }
    assert!(scanned >= 1, "no store file scanned");
}

fn assert_no_witness(text: &str, what: &str) {
    for witness in [WITNESS, WITNESS_BASE64] {
        assert!(!text.contains(witness), "{witness} found in {what}");
    }
}

#[test]
fn witness_values_never_reach_the_state_the_chain_the_ui_or_the_store() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("partition.sqlite");
    let config = EngineConfig {
        store_path: Some(path),
        event_capacity: kd_core::engine::DEFAULT_EVENT_CAPACITY,
    };
    let (mut engine, handles) = Engine::new(config, session_start()).expect("engine");

    let mut deltas = Vec::new();
    deltas.extend(list(1, Kind::Pod, None, vec![witness_pod()]));
    deltas.extend(list(10, Kind::SecretStore, None, vec![witness_store()]));
    deltas.extend(list(
        20,
        Kind::ExternalSecret,
        None,
        vec![witness_external_secret()],
    ));
    deltas.extend(list(
        30,
        Kind::Secret,
        Some("payments"),
        vec![witness_secret()],
    ));
    deltas.extend(list(40, Kind::Event, None, vec![witness_event()]));
    engine.replay(&deltas);
    assert_eq!(engine.state().pods.len(), 1);
    assert_eq!(engine.state().secrets.len(), 1);

    let start = ObjectKey::namespaced(Kind::Pod, "payments", "api-0");
    let request = CommandMessage {
        generation: engine.generation(),
        body: Command::RequestChain { start },
    };
    engine.handle_command(&request);
    // The overview samples go to the store too: subscribe and close two minutes.
    let overview = CommandMessage {
        generation: engine.generation(),
        body: Command::SubscribeOverview {
            range: kd_api::OverviewRange::Hour,
        },
    };
    engine.handle_command(&overview);
    let end: UnixMillis = session_start() + 10_000;
    engine.tick(end);
    engine.tick(end + 60_000);
    let end = end + 120_000;
    engine.tick(end);
    engine.publish(end);
    assert!(
        !engine.overview_sampler().history().minutes.is_empty(),
        "minutes sampled"
    );

    let chain = engine.chain_document().expect("a chain");
    assert!(!chain.tracks.is_empty());
    let chain_json = serde_json::to_string(chain).expect("chain JSON");
    assert_no_witness(&chain_json, "the chain JSON");
    assert_no_witness(&format!("{:?}", engine.state()), "the state Debug form");
    assert_no_witness(&format!("{:#?}", engine), "the engine Debug form");
    let mut overview_events = 0;
    for message in handles.events.try_iter() {
        let json = serde_json::to_string(&message).expect("event JSON");
        assert_no_witness(&json, "an event");
        if let kd_api::Event::OverviewUpdated { summary } = &message.body {
            overview_events += 1;
            // The Warning Event is shown, its message cleaned.
            assert_eq!(summary.warnings.latest.len(), 1);
            assert_eq!(summary.warnings.latest[0].reason, "Failed");
        }
    }
    assert!(overview_events >= 1, "the overview summary was sent");
    let views = format!(
        "{:?} {:?}",
        handles.pods.load(),
        handles.external_secrets.load()
    );
    assert_no_witness(&views, "the published views");

    assert_eq!(engine.pending_store_changes(), 0);
    // While the store is open (WAL and shared-memory files present), then after close.
    assert_no_witness_in_files(directory.path());
    drop(engine);
    assert_no_witness_in_files(directory.path());
}
