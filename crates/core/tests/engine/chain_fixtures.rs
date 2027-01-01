//! Snapshot tests of the "Why?" chain on model-level fixtures.
//!
//! Each case is a pair in `tests/fixtures/chain/`: `<case>.state.yaml` (a `StateFixture`)
//! and `<case>.expected.yaml` (the starting object and the expected codes). Tests compare
//! codes, never text.

use std::collections::BTreeSet;
use std::path::Path;

use crate::common;
use kd_api::chain::{Certainty, ChainNode, NodeRole, StatusCount, TrackSeverity};
use kd_api::codes::param;
use kd_api::rows::Severity;
use kd_api::{ChainDocument, Code, Freshness, Kind, ObjectKey, Params, Scope};
use kd_core::chain::compute_chain;
use kd_core::decode_pod::decode_pod;
use kd_core::model::{
    ConditionStatus, Interner, OwnerRef, State, StateFixture, Sym, display_status,
};
use serde::{Deserialize, Serialize};

/// The expected codes of a chain. Optional sections are compared only when present.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Expected {
    start: ObjectKey,
    outcome: String,
    #[serde(default)]
    tracks: Vec<ExpectedTrack>,
    #[serde(default)]
    fixes: Vec<ExpectedFix>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    nodes: Vec<ExpectedNode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    edges: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    groups: Option<Vec<ExpectedGroup>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    label: Option<ExpectedLabel>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExpectedTrack {
    rule: Code,
    severity: TrackSeverity,
    certainty: Certainty,
    /// Nodes as `Kind namespace/name`, cause first.
    path: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExpectedFix {
    track: u32,
    code: Code,
    #[serde(default)]
    params: Params,
}

/// One node. `rule` is always compared (absent means no rule); the other optional fields
/// only when present.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExpectedNode {
    object: String,
    reason: Code,
    #[serde(default)]
    rule: Option<Code>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    role: Option<NodeRole>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    certainty: Option<Certainty>,
    /// The `state` tag of the freshness.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    freshness: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    params: Option<Params>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    raw_message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    condition_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    undecoded_version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExpectedGroup {
    members: Vec<String>,
    counts: Vec<StatusCount>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExpectedLabel {
    all_live: bool,
    #[serde(default)]
    based_on: Option<i64>,
}

/// `Kind namespace/name`, or `Kind name` for a cluster-scoped object.
fn describe(key: &ObjectKey) -> String {
    match &key.namespace {
        Some(namespace) => format!("{} {}/{}", key.kind.as_str(), namespace, key.name),
        None => format!("{} {}", key.kind.as_str(), key.name),
    }
}

fn node_name(document: &ChainDocument, id: u32) -> String {
    document
        .nodes
        .iter()
        .find(|node| node.id == id)
        .map(|node| describe(&node.object))
        .unwrap_or_else(|| format!("missing node {id}"))
}

fn tag_of<T: Serialize>(value: &T, tag: &str) -> String {
    let json = serde_json::to_value(value).expect("serializable");
    json[tag].as_str().unwrap_or_default().to_string()
}

fn describe_edge(document: &ChainDocument, edge: &kd_api::chain::ChainEdge) -> String {
    let mut text = format!(
        "{} -{}-> {}",
        node_name(document, edge.from),
        edge.code.as_str(),
        node_name(document, edge.to)
    );
    if let Some(key) = &edge.key {
        text.push_str(&format!(" key={key}"));
    }
    if let Some(container) = &edge.container {
        text.push_str(&format!(" container={container}"));
    }
    if edge.optional {
        text.push_str(" optional");
    }
    text
}

fn describe_node(node: &ChainNode) -> ExpectedNode {
    ExpectedNode {
        object: describe(&node.object),
        reason: node.reason,
        rule: node.rule,
        role: Some(node.role),
        certainty: Some(node.certainty),
        freshness: Some(tag_of(&node.freshness, "state")),
        params: Some(node.params.clone()),
        raw_message: node.raw_message.clone(),
        condition_reason: node.condition_reason.clone(),
        undecoded_version: node.undecoded_version.clone(),
    }
}

/// The whole document in the expected format, every section filled.
fn summarize(document: &ChainDocument) -> Expected {
    Expected {
        start: document.start.clone(),
        outcome: tag_of(&document.outcome, "result"),
        tracks: document
            .tracks
            .iter()
            .map(|track| ExpectedTrack {
                rule: track.rule,
                severity: track.severity,
                certainty: track.certainty,
                path: track
                    .nodes
                    .iter()
                    .map(|id| node_name(document, *id))
                    .collect(),
            })
            .collect(),
        fixes: document
            .fixes
            .iter()
            .map(|fix| ExpectedFix {
                track: fix.track,
                code: fix.code,
                params: fix.params.clone(),
            })
            .collect(),
        nodes: document.nodes.iter().map(describe_node).collect(),
        edges: Some(
            document
                .edges
                .iter()
                .map(|edge| describe_edge(document, edge))
                .collect(),
        ),
        groups: Some(
            document
                .groups
                .iter()
                .map(|group| ExpectedGroup {
                    members: group
                        .members
                        .iter()
                        .map(|id| node_name(document, *id))
                        .collect(),
                    counts: group.counts.clone(),
                })
                .collect(),
        ),
        label: Some(ExpectedLabel {
            all_live: document.label.all_live,
            based_on: document.label.based_on,
        }),
    }
}

/// Keeps, from the actual node, only the fields the expected node checks.
fn project_node(actual: &ExpectedNode, expected: &ExpectedNode) -> ExpectedNode {
    ExpectedNode {
        object: actual.object.clone(),
        reason: actual.reason,
        rule: actual.rule,
        role: expected.role.and(actual.role),
        certainty: expected.certainty.and(actual.certainty),
        freshness: expected.freshness.as_ref().and(actual.freshness.clone()),
        params: expected.params.as_ref().and(actual.params.clone()),
        raw_message: expected
            .raw_message
            .as_ref()
            .and(actual.raw_message.clone()),
        condition_reason: expected
            .condition_reason
            .as_ref()
            .and(actual.condition_reason.clone()),
        undecoded_version: expected
            .undecoded_version
            .as_ref()
            .and(actual.undecoded_version.clone()),
    }
}

/// The actual document restricted to the sections and node fields of `expected`.
fn project(actual: &Expected, expected: &Expected) -> Expected {
    let nodes = expected
        .nodes
        .iter()
        .map(|wanted| {
            actual
                .nodes
                .iter()
                .find(|node| node.object == wanted.object)
                .map(|node| project_node(node, wanted))
                .unwrap_or_else(|| ExpectedNode {
                    object: format!("missing {}", wanted.object),
                    reason: Code::Unknown,
                    rule: None,
                    role: None,
                    certainty: None,
                    freshness: None,
                    params: None,
                    raw_message: None,
                    condition_reason: None,
                    undecoded_version: None,
                })
        })
        .collect();
    Expected {
        start: actual.start.clone(),
        outcome: actual.outcome.clone(),
        tracks: actual.tracks.clone(),
        fixes: actual.fixes.clone(),
        nodes,
        edges: expected.edges.as_ref().and(actual.edges.clone()),
        groups: expected.groups.as_ref().and(actual.groups.clone()),
        label: expected.label.as_ref().and(actual.label.clone()),
    }
}

fn load_case(name: &str) -> (StateFixture, Expected) {
    let fixture = common::state_fixture(&format!("chain/{name}.state.yaml"));
    let expected: Expected = serde_saphyr::from_str(&common::read_fixture(&format!(
        "chain/{name}.expected.yaml"
    )))
    .unwrap_or_else(|error| panic!("{name}.expected.yaml: {error}"));
    (fixture, expected)
}

fn run_case(name: &str) -> ChainDocument {
    let (fixture, expected) = load_case(name);
    let now = fixture.now;
    let state = fixture.into_state();
    let document = compute_chain(&state, &expected.start, now);
    let actual = summarize(&document);
    let projected = project(&actual, &expected);
    assert!(
        projected == expected,
        "case {name}\n--- expected\n{}\n--- actual (projected)\n{}\n--- full actual\n{}",
        serde_json::to_string_pretty(&expected).unwrap_or_default(),
        serde_json::to_string_pretty(&projected).unwrap_or_default(),
        serde_json::to_string_pretty(&actual).unwrap_or_default(),
    );
    document
}

/// Every case name of the fixture folder (`<case>.state.yaml`), sorted.
fn case_names() -> Vec<String> {
    let folder = common::fixture_path("chain");
    let mut names: Vec<String> = std::fs::read_dir(&folder)
        .expect("chain fixture folder")
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let file_name = entry.file_name().to_string_lossy().to_string();
            file_name
                .strip_suffix(".state.yaml")
                .map(|name| name.to_string())
        })
        .collect();
    names.sort();
    names
}

#[test]
fn secret_missing_via_secret_key_ref() {
    run_case("secret-missing-env");
}

#[test]
fn secret_missing_via_volume_items() {
    run_case("secret-missing-volume");
}

#[test]
fn key_missing_sync_failed_via_secret_key_ref() {
    run_case("key-missing-sync-failed-env");
}

#[test]
fn key_missing_sync_failed_via_volume_items() {
    run_case("key-missing-sync-failed-volume");
}

#[test]
fn key_unmapped_via_secret_key_ref() {
    run_case("key-unmapped-env");
}

#[test]
fn key_unmapped_via_volume_items() {
    run_case("key-unmapped-volume");
}

#[test]
fn key_undetermined_via_secret_key_ref() {
    run_case("key-undetermined-env");
}

#[test]
fn key_undetermined_via_volume_items() {
    run_case("key-undetermined-volume");
}

#[test]
fn optional_references_give_no_error() {
    run_case("optional-reference");
}

#[test]
fn stale_secret_is_a_warning() {
    run_case("secret-stale");
}

#[test]
fn forbidden_link_is_a_probable_lead() {
    run_case("forbidden-link");
}

#[test]
fn absent_on_a_cached_list_is_unconfirmed() {
    run_case("absent-unconfirmed");
}

#[test]
fn absent_after_a_targeted_get_is_certain() {
    run_case("absent-verified-get");
}

#[test]
fn config_map_failure_never_blames_a_secret() {
    run_case("negative-config-map");
}

#[test]
fn run_as_non_root_never_blames_a_secret() {
    run_case("negative-run-as-non-root");
}

#[test]
fn config_map_key_missing() {
    run_case("config-map-key-missing");
}

#[test]
fn a_key_read_twice_is_found_by_the_reference_the_message_names() {
    run_case("key-read-twice");
    run_case("config-map-key-read-twice");
}

#[test]
fn a_mount_that_failed_before_the_pod_started_is_not_its_state() {
    run_case("failed-mount-over");
}

#[test]
fn creation_policy_none_is_not_managed_by_eso() {
    run_case("creation-policy-none");
}

#[test]
fn creation_policy_none_on_a_healthy_pod() {
    run_case("creation-policy-none-healthy");
}

#[test]
fn key_absence_needs_a_message() {
    run_case("key-absent-without-evidence");
}

#[test]
fn image_pull_denied_is_an_error() {
    run_case("image-pull-denied");
}

#[test]
fn image_pull_tag_not_found_never_blames_the_pull_secret() {
    run_case("image-pull-tag-not-found");
}

#[test]
fn absent_pull_secret_named_by_an_event_is_a_warning() {
    run_case("image-pull-secret-absent");
}

#[test]
fn a_secret_named_like_its_namespace_is_not_blamed() {
    run_case("namespace-named-secret");
}

#[test]
fn run_as_non_root_with_forbidden_secrets_never_blames_a_secret() {
    run_case("negative-run-as-non-root-forbidden");
}

#[test]
fn forbidden_external_secrets_are_inferred_and_weaken_the_verdict() {
    run_case("external-secrets-forbidden");
}

#[test]
fn a_key_name_with_a_dot_is_one_name() {
    run_case("key-name-with-dot");
}

#[test]
fn absent_from_an_untracked_scope_is_unconfirmed() {
    run_case("absent-untracked-scope");
}

#[test]
fn external_secret_without_status_is_a_warning() {
    run_case("es-unknown");
}

#[test]
fn synced_external_secret_with_an_absent_target_is_a_warning() {
    run_case("es-synced-target-absent");
}

#[test]
fn external_secret_with_store_not_ready() {
    run_case("es-store-not-ready");
}

#[test]
fn per_entry_store_is_not_tracked() {
    run_case("es-per-entry-untracked");
}

#[test]
fn external_secret_synced() {
    run_case("es-synced");
}

#[test]
fn healthy_pod_has_no_anomaly() {
    run_case("no-anomaly");
}

#[test]
fn undecoded_objects_give_incomplete_decode() {
    run_case("incomplete-decode");
}

#[test]
fn undecoded_secret_is_a_raw_node() {
    run_case("undecoded-secret");
}

#[test]
fn siblings_are_grouped() {
    run_case("siblings");
}

#[test]
fn missing_start_is_not_found() {
    run_case("start-not-found");
}

#[test]
fn an_evicted_pod_shows_the_message_of_its_status() {
    run_case("evicted");
}

#[test]
fn a_container_that_ended_names_its_reason_and_its_exit_code() {
    run_case("oom-killed");
}

#[test]
fn a_pod_that_runs_without_being_ready_needs_attention_and_stays_the_cause() {
    run_case("running-not-ready");
}

/// The kubelet starts the container again after each crash: the Pod does not turn from failing to
/// "not Ready" each time, and does once the last crash is old.
#[test]
fn a_pod_that_runs_between_two_crashes_still_fails_for_the_last_one() {
    run_case("crash-loop-running");
    let (fixture, expected) = load_case("crash-loop-running");
    let now = fixture.now;
    let mut state = fixture.into_state();
    let document = compute_chain(&state, &expected.start, now + 15 * 60_000);
    assert_eq!(document.tracks[0].severity, TrackSeverity::Warning);
    assert_eq!(document.nodes[0].reason, Code::ReasonPodNotReady);
    // Without a readiness probe it is ready at each run, and in its crash loop all the same.
    let mut ready = state.clone();
    let pod = ready.pods.get_mut(&expected.start).expect("the Pod");
    pod.conditions[0].status = ConditionStatus::True;
    pod.container_statuses[1].ready = true;
    pod.meta.owner_references = vec![OwnerRef {
        kind: Sym::new("StatefulSet"),
        name: Sym::new("api"),
        controller: true,
        ..OwnerRef::default()
    }];
    let document = compute_chain(&ready, &expected.start, now);
    assert_eq!(document.tracks[0].severity, TrackSeverity::Error);
    assert_eq!(document.nodes[0].reason, Code::ReasonPodFailing);
    assert_eq!(document.nodes[0].params[param::STATE], "CrashLoopBackOff");
    let owner = |document: &ChainDocument| {
        let mut nodes = document.nodes.iter();
        let owner = nodes.find(|node| node.object.kind == Kind::Owner);
        owner.expect("the owner").reason
    };
    assert_eq!(owner(&document), Code::ReasonPodNotReady, "its Pod fails");
    // Ready since its one crash, it is well.
    let pod = ready.pods.get_mut(&expected.start).expect("the Pod");
    pod.container_statuses[1].restart_count = 1;
    let document = compute_chain(&ready, &expected.start, now);
    assert_eq!(document.nodes[0].reason, Code::ReasonHealthy);
    assert_eq!(owner(&document), Code::ReasonHealthy);
    // One that is being deleted fails no more than its list says.
    let pod = state.pods.get_mut(&expected.start).expect("the Pod");
    pod.meta.deleted_at = Some(now);
    let document = compute_chain(&state, &expected.start, now);
    assert_eq!(document.tracks[0].severity, TrackSeverity::Warning);
}

/// Nothing writes the Secrets of a cluster without External Secrets: one that is missing is the
/// cause. Where they are served, or before anybody knows, an ExternalSecret may say otherwise.
#[test]
fn a_secret_missing_where_no_external_secret_can_be_is_the_cause() {
    run_case("external-secrets-not-served");
    let (fixture, expected) = load_case("external-secrets-not-served");
    let now = fixture.now;
    let mut state = fixture.into_state();
    state.unserved.clear();
    let certainty = |state: &State| {
        let document = compute_chain(state, &expected.start, now);
        assert_eq!(document.tracks[0].rule, Code::RuleSecretMissing);
        document.tracks[0].certainty
    };
    assert_eq!(certainty(&state), Certainty::Probable, "nobody knows yet");
    let scope = Scope {
        kind: Kind::ExternalSecret,
        namespace: Some("payments".to_string()),
    };
    state.set_freshness(scope, Freshness::Forbidden { at: now });
    assert_eq!(certainty(&state), Certainty::Probable, "refused");
}

/// "See the kubelet message" is only said with one to see: without it, the state is named.
#[test]
fn a_cause_that_is_not_tracked_gives_a_message_or_names_the_state() {
    let folder = common::fixture_path("pods/status");
    let mut untracked = 0;
    for entry in std::fs::read_dir(folder).expect("the status folder") {
        let file = entry.expect("an entry").file_name();
        let file = file.to_str().expect("UTF-8").to_string();
        if !file.ends_with(".yaml") {
            continue;
        }
        let json = common::fixture_as_json(&format!("pods/status/{file}"));
        let pod = decode_pod(&json, &mut Interner::new()).expect("a Pod");
        let namespace = pod.meta.namespace.as_deref().expect("a namespace");
        let start = ObjectKey::namespaced(Kind::Pod, namespace, pod.meta.name.as_str());
        let display = display_status(&pod);
        let mut state = State::default();
        state.pods.insert(start.clone(), pod);
        // Long after the last crash of any of them.
        let document = compute_chain(&state, &start, i64::MAX);
        for node in &document.nodes {
            if node.rule == Some(Code::RuleCauseUntracked) {
                untracked += 1;
                assert_eq!(
                    node.raw_message.is_none(),
                    node.params.contains_key(param::STATUS),
                    "{file}: {node:?}"
                );
                let failing = display.severity == Severity::Failing;
                assert_eq!(
                    document.tracks[0].severity == TrackSeverity::Error,
                    failing,
                    "{file}"
                );
                if node.reason == Code::ReasonPodFailing {
                    let state = node.params.get(param::STATE);
                    assert_eq!(state, Some(&display.status), "{file}");
                }
                assert!(node.reason != Code::ReasonPodNotReady || !failing, "{file}");
            }
        }
    }
    assert!(untracked > 20, "{untracked}");
}

#[test]
fn every_fixture_pair_has_a_test() {
    let tested: BTreeSet<&str> = [
        "secret-missing-env",
        "secret-missing-volume",
        "key-missing-sync-failed-env",
        "key-missing-sync-failed-volume",
        "key-unmapped-env",
        "key-unmapped-volume",
        "key-undetermined-env",
        "key-undetermined-volume",
        "optional-reference",
        "secret-stale",
        "forbidden-link",
        "absent-unconfirmed",
        "absent-verified-get",
        "negative-config-map",
        "negative-run-as-non-root",
        "config-map-key-missing",
        "key-read-twice",
        "config-map-key-read-twice",
        "failed-mount-over",
        "evicted",
        "oom-killed",
        "running-not-ready",
        "crash-loop-running",
        "creation-policy-none",
        "creation-policy-none-healthy",
        "key-absent-without-evidence",
        "image-pull-denied",
        "image-pull-tag-not-found",
        "image-pull-secret-absent",
        "namespace-named-secret",
        "negative-run-as-non-root-forbidden",
        "external-secrets-forbidden",
        "external-secrets-not-served",
        "key-name-with-dot",
        "absent-untracked-scope",
        "es-unknown",
        "es-synced-target-absent",
        "es-store-not-ready",
        "es-per-entry-untracked",
        "es-synced",
        "no-anomaly",
        "incomplete-decode",
        "undecoded-secret",
        "siblings",
        "start-not-found",
    ]
    .into_iter()
    .collect();
    for name in case_names() {
        assert!(tested.contains(name.as_str()), "no test for case {name}");
        let expected = common::fixture_path(&format!("chain/{name}.expected.yaml"));
        assert!(
            Path::new(&expected).exists(),
            "missing {name}.expected.yaml"
        );
    }
}

/// Every rule that fires in a fixture proposes its fix, except the rules that have no
/// fix code yet.
#[test]
fn every_track_with_a_fixable_rule_has_a_fix() {
    let without_fix = [
        Code::RuleSecretUnmanaged,
        Code::RuleStorePerEntryUntracked,
        Code::RuleCauseUntracked,
        Code::RuleImagePullSecret,
    ];
    for name in case_names() {
        let (fixture, expected) = load_case(&name);
        let now = fixture.now;
        let document = compute_chain(&fixture.into_state(), &expected.start, now);
        for track in &document.tracks {
            if without_fix.contains(&track.rule) {
                continue;
            }
            let has_fix = document.fixes.iter().any(|fix| fix.track == track.id);
            assert!(has_fix, "case {name}: track {:?} has no fix", track.rule);
        }
    }
}

/// The example fixture of the contract: key `password` not mapped, with the
/// ExternalSecrets from the cache, so the verdict is probable.
#[test]
fn example_state_gives_a_probable_unmapped_key() {
    let fixture = common::state_fixture("chain/example-state.yaml");
    let now = fixture.now;
    let state = fixture.into_state();
    let start = ObjectKey::namespaced(kd_api::Kind::Pod, "payments", "api-0");
    let document = compute_chain(&state, &start, now);
    let main = &document.tracks[0];
    assert_eq!(main.rule, Code::RuleKeyUnmapped);
    assert_eq!(main.certainty, Certainty::Probable);
    assert_eq!(document.label.based_on, Some(now - 60_000));
}
