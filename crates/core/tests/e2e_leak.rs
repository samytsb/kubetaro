//! Crate-wide leak test (release blocking).
//!
//! The raw fixture `tests/fixtures/e2e/leak-witness.yaml` plants the witness `kd-witness`
//! in every value the core must never keep (Secret data, `last-applied-configuration`,
//! provider fake data values, template bodies, env literals, ...). The objects go
//! through each public decoder alone, then through the engine into a SQLite store in a
//! temporary directory. The witness, plain or base64 at any alignment, must appear in no
//! `Debug` output, no serde JSON (state, chain, events, views), not in the chain as
//! "Copier la chaîne" copies it (Markdown and JSON), and in no byte of the
//! store files, while the store is open, after it is closed, and after a restart from it.

mod common;
mod e2e_support;

use std::path::Path;

use kd_api::{ChainDocument, Command, CommandMessage, Kind, ObjectKey};
use kd_core::decode_eso::{decode_external_secret, decode_secret_store};
use kd_core::decode_meta::{decode_config_map_meta, decode_event, decode_secret_meta};
use kd_core::decode_pod::decode_pod;
use kd_core::engine::{DEFAULT_EVENT_CAPACITY, Engine, EngineConfig, UiHandles};
use kd_core::model::Interner;
use kd_core::store::SnapshotStore;

use e2e_support::{RawCluster, SETTLE_MS, raw_cluster, request_chain};

const FIXTURE: &str = "e2e/leak-witness.yaml";

/// The witness in plain text.
const WITNESS: &str = "kd-witness";

/// Every form of the witness to look for: the plain text, its base64 form, and the part
/// of its base64 form that does not depend on the bytes around it, for each of the three
/// alignments a value inside a larger base64 payload can have (computed with
/// `base64("kd-witness")`, `base64("x" + "kd-witness")` and `base64("xx" + "kd-witness")`).
const WITNESS_FORMS: [&str; 5] = [
    WITNESS,
    "a2Qtd2l0bmVzcw==",
    "a2Qtd2l0bmVz",
    "LXdpdG5lc3",
    "ZC13aXRuZXNz",
];

/// Panics when `text` holds a form of the witness.
fn assert_no_witness(text: &str, what: &str) {
    for form in WITNESS_FORMS {
        assert!(
            !text.contains(form),
            "witness form {form:?} found in {what}"
        );
    }
}

/// Panics when `bytes` hold a form of the witness.
fn assert_no_witness_in_bytes(bytes: &[u8], what: &str) {
    for form in WITNESS_FORMS {
        let found = bytes
            .windows(form.len())
            .any(|window| window == form.as_bytes());
        assert!(!found, "witness form {form:?} found in {what}");
    }
}

/// Scans every file of `directory` (the database, `-wal`, `-shm`, any quarantined copy)
/// and returns how many files were scanned.
fn assert_no_witness_in_files(directory: &Path) -> usize {
    let mut scanned = 0;
    for entry in std::fs::read_dir(directory).expect("store directory") {
        let path = entry.expect("directory entry").path();
        let bytes = std::fs::read(&path).expect("store file");
        assert_no_witness_in_bytes(&bytes, &path.display().to_string());
        scanned += 1;
    }
    scanned
}

/// Decodes one raw object with the public decoder of its watch and returns the `Debug`
/// and serde forms of the result (or the `Debug` form of the error).
fn decode_alone(kind: Kind, json: &str) -> String {
    let mut interner = Interner::new();
    match kind {
        Kind::Pod => describe(decode_pod(json, &mut interner)),
        Kind::ExternalSecret => describe(decode_external_secret(json, &mut interner)),
        Kind::SecretStore | Kind::ClusterSecretStore => {
            describe(decode_secret_store(json, &mut interner))
        }
        Kind::Secret => describe(decode_secret_meta(json, &mut interner)),
        Kind::ConfigMap => describe(decode_config_map_meta(json, &mut interner)),
        Kind::Event => describe(decode_event(json, &mut interner)),
        Kind::Owner | Kind::Resource(_) => panic!("owners and generic kinds are never watched"),
    }
}

fn describe<T, E>(result: Result<T, E>) -> String
where
    T: std::fmt::Debug + serde::Serialize,
    E: std::fmt::Debug,
{
    match result {
        Ok(object) => {
            let json = serde_json::to_string(&object).expect("serde form");
            format!("{object:?}\n{object:#?}\n{json}")
        }
        Err(error) => format!("{error:?}"),
    }
}

/// An engine whose store lives at `directory/partition.sqlite`.
fn stored_engine(directory: &Path, now: i64) -> (Engine, UiHandles) {
    let config = EngineConfig {
        store_path: Some(directory.join("partition.sqlite")),
        event_capacity: DEFAULT_EVENT_CAPACITY,
    };
    Engine::new(config, now).expect("engine with a store")
}

/// Checks the chain as "Copier la chaîne" copies it: the Markdown text and
/// the JSON. The Markdown is not vacuous: it has the title and the starting point.
fn assert_copied_chain_holds_no_witness(chain: &ChainDocument, at: i64) {
    let catalog = kd_catalog::Catalog::french_utc();
    let markdown = catalog.chain_markdown(chain, Some("kind-leak"), at);
    assert!(markdown.starts_with("### Pourquoi "), "{markdown}");
    assert!(markdown.contains(&chain.start.name), "{markdown}");
    assert_no_witness(
        &markdown,
        &format!("the copied Markdown of {:?}", chain.start),
    );
    let json = kd_catalog::chain_json(chain);
    assert!(json.contains("\"schema_version\": 1"), "{json}");
    assert_no_witness(&json, &format!("the copied JSON of {:?}", chain.start));
}

/// Checks every output of a running engine: its state, its own `Debug` form, the chain
/// of each start (and its copied Markdown and JSON), the issue list (subscribed, so
/// that it is sent too), the events sent to the UI and the published views.
fn assert_engine_outputs_hold_no_witness(
    engine: &mut Engine,
    handles: &UiHandles,
    starts: &[ObjectKey],
    at: i64,
) {
    for start in starts {
        let chain = request_chain(engine, start, at);
        let json = serde_json::to_string(&chain).expect("chain JSON");
        assert_no_witness(&json, &format!("the chain of {start:?}"));
        assert_no_witness(&format!("{chain:?}"), "the chain Debug form");
        assert_copied_chain_holds_no_witness(&chain, at);
    }
    engine.handle_command(&CommandMessage {
        generation: engine.generation(),
        body: Command::SubscribeIssues,
    });
    engine.tick(at);
    assert!(engine.issues_revision() > 0, "the issue list is computed");
    let issues = serde_json::to_string(engine.issue_list()).expect("issue list JSON");
    assert_no_witness(&issues, "the issue list");
    assert_no_witness(
        &format!("{:?}", engine.issue_list()),
        "the issue list Debug form",
    );
    assert_no_witness(&format!("{:#?}", engine.state()), "the state Debug form");
    assert_no_witness(&format!("{engine:#?}"), "the engine Debug form");
    for message in handles.events.try_iter() {
        let json = serde_json::to_string(&message).expect("event JSON");
        assert_no_witness(&json, "an event sent to the UI");
        assert_no_witness(&format!("{message:?}"), "an event Debug form");
    }
    let pods = handles.pods.load();
    let external_secrets = handles.external_secrets.load();
    let views = format!(
        "{pods:?}{external_secrets:?}{}{}",
        serde_json::to_string(&*pods).expect("Pods view JSON"),
        serde_json::to_string(&*external_secrets).expect("ExternalSecrets view JSON"),
    );
    assert_no_witness(&views, "the published views");
}

/// The chain starts of the fixture: the Pod, the ExternalSecret and the Secret.
fn starts(cluster: &RawCluster) -> Vec<ObjectKey> {
    vec![
        cluster.start.clone(),
        ObjectKey::namespaced(Kind::ExternalSecret, "payments", "db"),
        ObjectKey::namespaced(Kind::Secret, "payments", "db"),
    ]
}

#[test]
fn the_fixture_really_holds_the_witness() {
    let text = common::read_fixture(FIXTURE);
    for form in ["kd-witness", "a2Qtd2l0bmVzcw=="] {
        assert!(text.matches(form).count() >= 5, "{form} is planted");
    }
}

#[test]
fn every_decoder_drops_the_witness() {
    let cluster = raw_cluster(FIXTURE);
    let mut decoded = 0;
    for watch in &cluster.watches {
        for item in &watch.items {
            let json = serde_json::to_string(item).expect("JSON object");
            assert!(
                json.contains(WITNESS),
                "every raw object carries the witness"
            );
            let output = decode_alone(watch.kind, &json);
            assert_no_witness(&output, &format!("a decoded {:?}", watch.kind));
            decoded += 1;
        }
    }
    assert_eq!(decoded, 9);
}

#[test]
fn witness_values_never_reach_any_core_output_or_the_store() {
    let cluster = raw_cluster(FIXTURE);
    let now = cluster.now_ms();
    let directory = tempfile::tempdir().expect("temporary directory");

    let (mut engine, handles) = stored_engine(directory.path(), now);
    engine.replay(&cluster.deltas());
    // The scan is not vacuous: every metadata-only object and every ESO object is kept,
    // and the full Secret and ConfigMap of `billing` are refused.
    let state = engine.state();
    assert_eq!(state.pods.len(), 1);
    assert_eq!(state.external_secrets.len(), 1);
    assert_eq!(state.secret_stores.len(), 2);
    assert_eq!(state.secrets.len(), 1);
    assert_eq!(state.config_maps.len(), 1);
    assert_eq!(state.events.len(), 1);
    let later = now + SETTLE_MS;
    assert_engine_outputs_hold_no_witness(&mut engine, &handles, &starts(&cluster), later);
    engine.publish(later);
    assert_eq!(engine.pending_store_changes(), 0, "everything is written");

    // The store files, while open (WAL and shared memory present), then once closed.
    assert!(assert_no_witness_in_files(directory.path()) >= 1);
    drop(engine);
    assert!(assert_no_witness_in_files(directory.path()) >= 1);

    // What the store gives back holds no witness either, and is the full state.
    let store = SnapshotStore::open(&directory.path().join("partition.sqlite")).expect("store");
    let loaded = store.load_state().expect("snapshot");
    assert_eq!(loaded.state.pods.len(), 1);
    assert_eq!(loaded.state.secrets.len(), 1);
    assert_no_witness(&format!("{:#?}", loaded.state), "the loaded snapshot");
    drop(store);

    // A restart from the snapshot: the cached state and its chains.
    let restart = later + 60_000;
    let (mut engine, handles) = stored_engine(directory.path(), restart);
    engine.load_snapshot(restart).expect("snapshot loads");
    assert_eq!(engine.state().pods.len(), 1);
    assert_engine_outputs_hold_no_witness(&mut engine, &handles, &starts(&cluster), restart);
    drop(engine);
    assert_no_witness_in_files(directory.path());
}

/// The edit of a Secret from its YAML tab: the witness is in the Secret read and in the
/// draft, and the server's refusal quotes it. Only the patch sent to the API server may
/// carry it: not the base the host keeps (`Debug`), not the plan (`Debug`), not the
/// changed paths of the popup, not the outcome of either `PATCH`.
#[tokio::test]
async fn a_secret_edit_leaks_no_witness() {
    use http::Method;
    use kd_core::edit::{EditRequest, plan_edit, send_edit};
    use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
    use kd_core::yaml::yaml_tab_with_base;

    let read = serde_json::json!({
        "apiVersion": "v1", "kind": "Secret",
        "metadata": {"name": "db", "namespace": "payments", "uid": "u-1", "resourceVersion": "9"},
        "data": {"password": "a2Qtd2l0bmVzcw==", "user": "YWRtaW4="},
        "type": "Opaque"
    });
    let (text, base) = yaml_tab_with_base(Kind::Secret, &read.to_string()).expect("valid JSON");
    assert!(
        text.as_str().contains("a2Qtd2l0bmVzcw=="),
        "the tab shows the data"
    );
    let draft = text
        .as_str()
        .replace("YWRtaW4=", "eGtkLXdpdG5lc3M=")
        .replace(
            "type: Opaque",
            "stringData:\n  token: kd-witness\ntype: Opaque",
        );
    let plan = plan_edit(&base, &draft).expect("a valid edit");
    assert_no_witness(&format!("{base:?} {plan:?}"), "the base and the plan");
    assert_no_witness(
        &serde_json::to_string(&plan.changes).expect("JSON"),
        "the changed paths of the popup",
    );
    assert!(plan.changes.iter().all(|change| change.masked));
    let patch = plan.patch.to_string();
    assert!(patch.contains(WITNESS), "the patch carries the change");

    let path = "/api/v1/namespaces/payments/secrets/db";
    let refused = serde_json::json!({
        "kind": "Status",
        "message": "Secret \"db\" is invalid: data[token]: Invalid value: \"kd-witness\"",
        "details": {"causes": [{
            "reason": "FieldValueInvalid",
            "message": "Invalid value: \"a2Qtd2l0bmVzcw==\"",
            "field": "data[token]"
        }]}
    });
    for (status, body) in [(422, refused.to_string()), (200, read.to_string())] {
        let server = FakeApiServer::new();
        server.always(
            RouteMatch::new(Method::PATCH, path),
            FakeResponse::json(status, &body),
        );
        for dry_run in [true, false] {
            let request = EditRequest {
                group: String::new(),
                version: "v1".to_string(),
                plural: "secrets".to_string(),
                namespace: Some("payments".to_string()),
                name: "db".to_string(),
                kind_name: "Secret".to_string(),
                secret: true,
                dry_run,
                patch: plan.patch.clone(),
            };
            assert_no_witness(&format!("{request:?}"), "the request's Debug");
            let outcome = send_edit(&server, &request).await;
            assert_no_witness(&format!("{outcome:?}"), "the outcome of a Secret PATCH");
        }
    }
}
