//! End-to-end scenarios from raw Kubernetes objects: raw YAML fixtures
//! (`tests/fixtures/e2e/`) become the deltas of initial lists, which go through the
//! decoders and the engine; the engine computes the "Why?" chain (scenarios S1, S2 and
//! S3).
//!
//! Each raw fixture describes the same cluster as a model-level chain fixture
//! (`tests/fixtures/chain/`). The chain computed by the engine from the raw objects must
//! equal the chain computed directly from the model fixture: this proves that the
//! decode layer keeps exactly what the chain rules read.

mod common;
mod e2e_support;

use kd_api::chain::{Certainty, ChainOutcome, TrackSeverity};
use kd_api::{ChainDocument, Code, Kind, ObjectKey};
use kd_core::chain::compute_chain;
use serde_json::Value;

use e2e_support::{raw_cluster, run_raw_cluster};

/// The chain of a model-level fixture of `tests/fixtures/chain/`, computed at `now`.
fn model_chain(relative: &str, start: &ObjectKey, now: i64) -> ChainDocument {
    let state = common::state_fixture(relative).into_state();
    compute_chain(&state, start, now)
}

/// The JSON form of a chain where each node freshness is reduced to its `state` tag.
///
/// Freshness dates are the only expected difference: a model fixture writes
/// `{state: live}`, while the engine dates its proofs with the list time.
fn comparable(document: &ChainDocument) -> Value {
    let mut json = serde_json::to_value(document).expect("chain JSON");
    if let Some(nodes) = json["nodes"].as_array_mut() {
        for node in nodes {
            let state = node["freshness"]["state"].clone();
            node["freshness"] = state;
        }
    }
    json
}

/// Runs the raw fixture through the engine and checks that its chain equals the chain of
/// the model fixture. Returns the engine's chain.
fn assert_decoded_chain_matches_model(raw_fixture: &str, model_fixture: &str) -> ChainDocument {
    let cluster = raw_cluster(raw_fixture);
    let (engine, _handles, chain) = run_raw_cluster(&cluster);
    assert_eq!(
        engine.state().undecoded_count(Kind::Pod, None),
        0,
        "{raw_fixture}: every Pod decodes"
    );
    let expected = model_chain(model_fixture, &cluster.start, chain.computed_at);
    assert_eq!(
        comparable(&chain),
        comparable(&expected),
        "{raw_fixture}: the chain from raw objects differs from {model_fixture}"
    );
    chain
}

#[test]
fn s1_raw_objects_give_key_missing_sync_failed() {
    let chain = assert_decoded_chain_matches_model(
        "e2e/s1-key-missing-sync-failed.yaml",
        "chain/key-missing-sync-failed-env.state.yaml",
    );
    assert_eq!(chain.outcome, ChainOutcome::Anomaly);
    let main = &chain.tracks[0];
    assert_eq!(main.rule, Code::RuleKeyMissingSyncFailed);
    assert_eq!(main.severity, TrackSeverity::Error);
    assert_eq!(main.certainty, Certainty::Certain);
    assert_eq!(main.nodes.len(), 4, "store, ExternalSecret, Secret, Pod");
    assert_eq!(chain.fixes[0].code, Code::FixInspectStore);
    assert!(chain.label.all_live);
}

#[test]
fn s2_raw_objects_give_key_unmapped() {
    let chain = assert_decoded_chain_matches_model(
        "e2e/s2-key-unmapped.yaml",
        "chain/key-unmapped-env.state.yaml",
    );
    assert_eq!(chain.outcome, ChainOutcome::Anomaly);
    assert_eq!(chain.tracks[0].rule, Code::RuleKeyUnmapped);
    assert_eq!(chain.tracks[0].certainty, Certainty::Certain);
    assert_eq!(chain.fixes[0].code, Code::FixAddKeyToSpecData);
}

#[test]
fn s3_raw_objects_give_secret_missing() {
    let chain = assert_decoded_chain_matches_model(
        "e2e/s3-secret-absent.yaml",
        "chain/secret-missing-env.state.yaml",
    );
    assert_eq!(chain.outcome, ChainOutcome::Anomaly);
    assert_eq!(chain.tracks[0].rule, Code::RuleSecretMissing);
    assert_eq!(chain.tracks[0].certainty, Certainty::Certain);
    assert_eq!(chain.fixes[0].code, Code::FixCreateSecret);
}

#[test]
fn the_pods_table_shows_the_decoded_status() {
    let cluster = raw_cluster("e2e/s1-key-missing-sync-failed.yaml");
    let (_engine, handles, _chain) = run_raw_cluster(&cluster);
    let view = handles.pods.load();
    assert_eq!(view.rows.len(), 1);
    let row = view.rows.get(0).expect("one row");
    assert_eq!(row.key, cluster.start);
    assert_eq!(row.status, "CreateContainerConfigError");
    assert_eq!(row.ready.ready, 0);
    assert_eq!(row.ready.total, 1);
}
