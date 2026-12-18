//! The engine on the recorded S1 session: Pods and ExternalSecrets views and "Why?"
//! chains.

mod common;
mod engine_support;

use std::collections::BTreeMap;

use kd_api::chain::ChainOutcome;
use kd_api::rows::{EsoSyncState, Severity};
use kd_api::view::TableId;
use kd_api::{ChainDocument, Command, CommandMessage, Event, Freshness, Kind, ObjectKey, Scope};
use kd_core::engine::Engine;
use kd_core::table::{eso_kpis, eso_segments};
use serde_json::Value;

use engine_support::{
    INITIAL_POD_COUNT, S1_FIXTURE, S1_PODS, memory_engine, recorded_s1, s1_session_jsonl,
    session_end, session_start,
};

/// An engine that replayed the whole recorded session, with its UI handles.
fn replayed() -> (Engine, kd_core::engine::UiHandles) {
    let (mut engine, handles) = memory_engine(kd_core::engine::DEFAULT_EVENT_CAPACITY);
    engine.replay(&recorded_s1());
    (engine, handles)
}

fn pod_key(namespace: &str, name: &str) -> ObjectKey {
    ObjectKey::namespaced(Kind::Pod, namespace, name)
}

/// Asks for the chain of `start` through the command channel, lets the engine compute
/// it, and returns the document it sent.
fn chain_of(
    engine: &mut Engine,
    handles: &kd_core::engine::UiHandles,
    start: ObjectKey,
) -> ChainDocument {
    while handles.events.try_recv().is_ok() {}
    let message = CommandMessage {
        generation: engine.generation(),
        body: Command::RequestChain { start },
    };
    handles.commands.send(message).expect("engine alive");
    engine.tick(session_end() + 1_000);
    let mut last = None;
    while let Ok(message) = handles.events.try_recv() {
        if let Event::ChainUpdated { chain } = message.body {
            last = Some(*chain);
        }
    }
    last.expect("a ChainUpdated event")
}

/// The object of a node, as `Kind namespace/name`.
fn node_label(node: &Value) -> String {
    let object = &node["object"];
    let namespace = object["namespace"]
        .as_str()
        .map(|ns| format!("{ns}/"))
        .unwrap_or_default();
    format!(
        "{} {namespace}{}",
        object["kind"].as_str().unwrap_or_default(),
        object["name"].as_str().unwrap_or_default()
    )
}

/// The labels of the nodes of track `index`, cause first.
fn track_path(document: &Value, index: usize) -> Vec<String> {
    let nodes = document["nodes"].as_array().expect("nodes");
    document["tracks"][index]["nodes"]
        .as_array()
        .expect("track nodes")
        .iter()
        .map(|id| {
            let node = nodes
                .iter()
                .find(|node| node["id"] == *id)
                .expect("node of the track");
            node_label(node)
        })
        .collect()
}

/// The reason code of each node, by node label.
fn node_reasons(document: &Value) -> BTreeMap<String, String> {
    document["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .map(|node| {
            (
                node_label(node),
                node["reason"].as_str().unwrap_or_default().to_string(),
            )
        })
        .collect()
}

#[test]
fn recorded_fixture_is_up_to_date() {
    let generated = s1_session_jsonl();
    let path = common::fixture_path(S1_FIXTURE);
    if std::env::var_os("KD_WRITE_FIXTURES").is_some() {
        std::fs::write(&path, &generated).expect("write the fixture");
    }
    let recorded = common::read_fixture(S1_FIXTURE);
    assert!(
        recorded == generated,
        "{} is out of date: run `KD_WRITE_FIXTURES=1 cargo test -p kd-core --test engine_replay recorded_fixture_is_up_to_date`",
        path.display()
    );
}

#[test]
fn pods_view_shows_every_pod_with_its_kubectl_status() {
    let (engine, handles) = replayed();
    let view = handles.pods.load();
    assert_eq!(view.row_count(), INITIAL_POD_COUNT);
    assert_eq!(view.unfiltered_count as usize, INITIAL_POD_COUNT);
    assert_eq!(view.context_gen, engine.context_gen());

    let mut statuses: BTreeMap<String, usize> = BTreeMap::new();
    for row in view.rows.iter() {
        *statuses.entry(row.status.clone()).or_default() += 1;
    }
    let expected: BTreeMap<String, usize> = [
        ("Running", 230),
        ("Completed", 56),
        ("CrashLoopBackOff", 3),
        ("CreateContainerConfigError", 3),
        ("Error", 3),
        ("Pending", 3),
        ("ImagePullBackOff", 1),
        ("OOMKilled", 1),
    ]
    .into_iter()
    .map(|(status, count)| (status.to_string(), count))
    .collect();
    assert_eq!(statuses, expected);

    // Later deltas: a Pod started crash-looping, a Job Pod was deleted, one was created.
    let crash = view
        .rows
        .iter()
        .find(|row| row.key == pod_key("web", "frontend-5c8d-007"));
    let crash = crash.expect("frontend-5c8d-007");
    assert_eq!(crash.status, "CrashLoopBackOff");
    assert_eq!(crash.restarts, 3);
    assert!(view.position_of(&pod_key("batch", "report-059")).is_none());
    assert!(
        view.position_of(&pod_key("web", "frontend-new-0"))
            .is_some()
    );

    // Default sort: failing first.
    let first = view.rows.first().expect("rows");
    assert_eq!(first.severity, Severity::Failing);
    let s1 = view
        .rows
        .iter()
        .find(|row| row.key == pod_key("payments", S1_PODS[0]))
        .expect("S1 Pod");
    assert_eq!(s1.status, "CreateContainerConfigError");
    assert_eq!(s1.ready.ready, 0);
    assert_eq!(s1.ready.total, 1);
    assert_eq!(
        s1.node
            .as_deref()
            .map(|node| node.starts_with("kwok-node-")),
        Some(true)
    );

    // The section header says the Pod watch is live.
    assert_eq!(view.sections.len(), 1);
    assert_eq!(view.sections[0].freshness, Freshness::Live);
    assert_eq!(view.sections[0].undecoded, 0);
}

#[test]
fn external_secrets_view_and_summary_follow_ds7() {
    let (engine, handles) = replayed();
    let view = handles.external_secrets.load();
    let rows: Vec<(String, EsoSyncState)> = view
        .rows
        .iter()
        .map(|row| {
            let namespace = row.key.namespace.clone().unwrap_or_default();
            (format!("{namespace}/{}", row.key.name), row.state)
        })
        .collect();
    assert_eq!(
        rows,
        vec![
            ("payments/db-credentials".to_string(), EsoSyncState::Failing),
            ("web/legacy-token".to_string(), EsoSyncState::Late),
            ("data/warehouse".to_string(), EsoSyncState::Unknown),
            ("web/frontend-config".to_string(), EsoSyncState::Synced),
        ]
    );
    let failing = view.rows.first().expect("rows");
    assert_eq!(failing.store.name, "vault-backend");
    assert_eq!(failing.failing_since, Some(session_start() - 3_600_000));
    assert_eq!(failing.last_success_at, Some(session_start() - 7_200_000));

    let mut summary = None;
    while let Ok(message) = handles.events.try_recv() {
        if let Event::EsoSummaryUpdated { kpis, segments } = message.body {
            summary = Some((kpis, segments));
        }
    }
    let (kpis, segments) = summary.expect("an ESO summary");
    assert_eq!(kpis.failing, 1);
    assert_eq!(kpis.synced, 1);
    assert_eq!(kpis.total, 4);
    assert_eq!(kpis.stores_in_error, 1);
    assert_eq!(kpis.stores_total, 2);
    let oldest = kpis.oldest_success.as_ref().expect("oldest success");
    assert_eq!(
        oldest.key,
        ObjectKey::namespaced(Kind::ExternalSecret, "web", "legacy-token")
    );
    assert_eq!(
        (
            segments.failing,
            segments.late,
            segments.synced,
            segments.unknown
        ),
        (1, 1, 1, 1)
    );
    assert_eq!(kpis, eso_kpis(engine.state(), session_end()));
    assert_eq!(segments, eso_segments(engine.state(), session_end()));
}

#[test]
fn every_scope_of_the_session_is_live() {
    let (engine, _handles) = replayed();
    let state = engine.state();
    for (kind, namespace) in [
        (Kind::Pod, Some("web")),
        (Kind::ExternalSecret, Some("payments")),
        (Kind::SecretStore, Some("payments")),
        (Kind::ClusterSecretStore, None),
        (Kind::Secret, Some("payments")),
        (Kind::ConfigMap, Some("payments")),
        (Kind::Event, Some("payments")),
    ] {
        assert_eq!(
            state.freshness_for(kind, namespace),
            Freshness::Live,
            "{kind:?} {namespace:?}"
        );
    }
    // Secrets are only watched where ExternalSecrets live.
    assert_eq!(
        state.freshness_for(Kind::Secret, Some("batch")),
        Freshness::Untracked
    );
    assert_eq!(state.events.len(), 1);
}

#[test]
fn pod_chain_blames_the_missing_key_and_the_denied_store() {
    let (mut engine, handles) = replayed();
    let start = pod_key("payments", S1_PODS[0]);
    let document = chain_of(&mut engine, &handles, start.clone());
    assert_eq!(document.start, start);
    assert_eq!(document.outcome, ChainOutcome::Anomaly);

    let json = serde_json::to_value(&document).expect("chain JSON");
    assert_eq!(json["schema_version"], 1);
    assert_eq!(json["outcome"]["result"], "anomaly");
    assert_eq!(json["tracks"][0]["rule"], "rule.key_missing_sync_failed");
    assert_eq!(json["tracks"][0]["severity"], "error");
    assert_eq!(json["tracks"][0]["certainty"], "certain");
    assert_eq!(
        track_path(&json, 0),
        vec![
            "SecretStore payments/vault-backend",
            "ExternalSecret payments/db-credentials",
            "Secret payments/db-credentials",
            "Pod payments/api-7d9f8-0",
        ]
    );
    let reasons = node_reasons(&json);
    assert_eq!(
        reasons["SecretStore payments/vault-backend"],
        "reason.store_not_ready"
    );
    assert_eq!(
        reasons["ExternalSecret payments/db-credentials"],
        "reason.sync_failed"
    );
    assert_eq!(
        reasons["Secret payments/db-credentials"],
        "reason.key_absent"
    );
    assert_eq!(
        reasons["Pod payments/api-7d9f8-0"],
        "reason.create_container_config_error"
    );

    let secret = json["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node_label(node) == "Secret payments/db-credentials")
        .expect("Secret node");
    assert_eq!(secret["rule"], "rule.key_missing_sync_failed");
    assert_eq!(secret["params"]["key"], "password");

    let fixes: Vec<&str> = json["fixes"]
        .as_array()
        .expect("fixes")
        .iter()
        .filter_map(|fix| fix["code"].as_str())
        .collect();
    assert_eq!(fixes, vec!["fix.inspect_store"]);

    // The three replicas form one sibling group.
    let group = &json["groups"][0];
    assert_eq!(group["members"].as_array().map(Vec::len), Some(3));
    assert_eq!(group["counts"][0]["status"], "CreateContainerConfigError");
    assert_eq!(group["counts"][0]["count"], 3);

    // Every input is live: no "based on" time.
    assert_eq!(json["label"]["all_live"], true);
}

#[test]
fn external_secret_chain_blames_the_denied_store() {
    let (mut engine, handles) = replayed();
    let start = ObjectKey::namespaced(Kind::ExternalSecret, "payments", "db-credentials");
    let document = chain_of(&mut engine, &handles, start);
    let json = serde_json::to_value(&document).expect("chain JSON");
    assert_eq!(json["outcome"]["result"], "anomaly");
    assert_eq!(json["tracks"][0]["rule"], "rule.store_not_ready");
    assert_eq!(json["tracks"][0]["certainty"], "certain");
    assert_eq!(
        track_path(&json, 0),
        vec![
            "SecretStore payments/vault-backend",
            "ExternalSecret payments/db-credentials",
        ]
    );
    let reasons = node_reasons(&json);
    assert_eq!(
        reasons["ExternalSecret payments/db-credentials"],
        "reason.sync_failed"
    );
    assert_eq!(
        reasons["SecretStore payments/vault-backend"],
        "reason.store_not_ready"
    );
    let store = json["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node_label(node) == "SecretStore payments/vault-backend")
        .expect("store node");
    // The raw provider message is kept, sanitized; it names the denied access.
    let message = store["raw_message"].as_str().expect("raw message");
    assert!(message.starts_with("AccessDenied"), "{message}");
    assert_eq!(json["label"]["all_live"], true);
}

#[test]
fn chain_of_a_late_external_secret_says_late() {
    let (mut engine, handles) = replayed();
    let start = ObjectKey::namespaced(Kind::ExternalSecret, "web", "legacy-token");
    let document = chain_of(&mut engine, &handles, start);
    let json = serde_json::to_value(&document).expect("chain JSON");
    let reasons = node_reasons(&json);
    assert_eq!(
        reasons["ExternalSecret web/legacy-token"],
        "reason.sync_late"
    );
}

#[test]
fn table_commands_go_through_the_channel() {
    let (mut engine, handles) = replayed();
    let filter = CommandMessage {
        generation: engine.generation(),
        body: Command::SetFilter {
            table: TableId::Pods,
            text: "payments".to_string(),
            words: Default::default(),
        },
    };
    handles.commands.send(filter).expect("engine alive");
    engine.tick(session_end() + 10);
    let view = handles.pods.load();
    assert_eq!(view.filter, "payments");
    assert_eq!(view.row_count(), 8);
    assert_eq!(view.unfiltered_count as usize, INITIAL_POD_COUNT);

    // A command of another context is ignored.
    let stale = CommandMessage {
        generation: kd_api::Generation {
            context_gen: engine.context_gen() + 1,
            view_gen: engine.view_gen(),
        },
        body: Command::SetFilter {
            table: TableId::Pods,
            text: String::new(),
            words: Default::default(),
        },
    };
    assert_eq!(
        engine.handle_command(&stale),
        kd_core::table::CommandOutcome::Stale
    );
    engine.tick(session_end() + 20);
    assert_eq!(handles.pods.load().filter, "payments");
}

#[test]
fn undecoded_pod_is_counted_and_never_shown_with_old_data() {
    let (mut engine, handles) = replayed();
    let broken = r#"{"apiVersion":"v1","kind":"Pod","metadata":{"name":"frontend-5c8d-000","namespace":"web","uid":"not-a-uid"}}"#;
    let delta = kd_core::model::Delta {
        seq: 10_000,
        at_ms: session_end() + 100,
        kind: Kind::Pod,
        namespace: None,
        op: kd_core::model::DeltaOp::Applied,
        object: Some(serde_json::value::RawValue::from_string(broken.to_string()).expect("JSON")),
        error: None,
    };
    let outcome = engine.apply_delta(&delta, session_end() + 100);
    assert_eq!(outcome, kd_core::engine::ApplyOutcome::Undecoded);
    engine.publish(session_end() + 100);

    let view = handles.pods.load();
    assert!(
        view.position_of(&pod_key("web", "frontend-5c8d-000"))
            .is_none()
    );
    let web = view
        .sections
        .iter()
        .find(|section| section.namespace.as_deref() == Some("web"))
        .expect("a web section");
    assert_eq!(web.undecoded, 1);
    assert_eq!(engine.state().undecoded_count(Kind::Pod, Some("web")), 1);
    let scope = Scope {
        kind: Kind::Pod,
        namespace: Some("web".to_string()),
    };
    assert_eq!(
        engine.state().undecoded[&scope][0].code,
        kd_api::Code::DecodeInvalidUid
    );
}
