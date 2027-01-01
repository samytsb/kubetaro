//! Properties of the "Why?" chain:
//! - the same final state gives byte-identical JSON, whatever the order of the deltas
//!   (interleavings that keep the order of each object, with a fixed clock);
//! - never "no anomaly" with undecoded objects on a crossed kind;
//! - never a Secret or a ConfigMap blamed without a kubelet message or an Event naming it,
//!   nor a Secret named like the namespace that a message writes as `<namespace>/<name>`;
//! - the conclusion label and the dependencies of a chain (objects and scopes).

use crate::common;
use kd_api::chain::{Certainty, ChainOutcome, TrackSeverity};
use kd_api::freshness::AbsenceProof;
use kd_api::{ChainDocument, Code, Freshness, Kind, ObjectKey, Scope};
use kd_core::chain::{
    ChainThrottle, RECOMPUTE_INTERVAL_MS, compute_chain, compute_chain_with_dependencies,
    mark_conclusion_change,
};
use kd_core::model::pod::{ContainerState, EnvKeyRef, RefKind};
use kd_core::model::{
    ConfigMapMeta, EventCompact, ExternalSecret, KeyNames, Meta, Pod, SecretMeta, SecretStore,
    State, StateFixture, Sym, Undecoded,
};
use proptest::prelude::{Just, Strategy, prop_assert_eq};
use proptest::test_runner::{Config, TestRunner};
use serde_json::Value;

/// Every case of the chain fixture folder, with its start.
fn fixture_cases() -> Vec<(String, StateFixture, ObjectKey)> {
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
        .into_iter()
        .map(|name| {
            let fixture = common::state_fixture(&format!("chain/{name}.state.yaml"));
            let expected: Value = serde_saphyr::from_str(&common::read_fixture(&format!(
                "chain/{name}.expected.yaml"
            )))
            .expect("expected YAML");
            let start: ObjectKey =
                serde_json::from_value(expected["start"].clone()).expect("start key");
            (name, fixture, start)
        })
        .collect()
}

fn chain_json(state: &State, start: &ObjectKey, now: i64) -> String {
    serde_json::to_string(&compute_chain(state, start, now)).expect("serializable")
}

// ---- Delta order ----

/// One change applied to a state, as a delta would.
#[derive(Debug, Clone)]
enum Change {
    Pod(Pod),
    ExternalSecret(ExternalSecret),
    SecretStore(SecretStore),
    Secret(SecretMeta),
    ConfigMap(ConfigMapMeta),
    Event(EventCompact),
    Remove(ObjectKey),
    Freshness(Scope, Freshness),
    Undecoded(Undecoded),
    Unserved(Kind),
}

fn apply(state: &mut State, change: &Change) {
    match change {
        Change::Pod(pod) => {
            state.upsert_pod(pod.clone());
        }
        Change::ExternalSecret(external_secret) => {
            state.upsert_external_secret(external_secret.clone());
        }
        Change::SecretStore(store) => {
            state.upsert_secret_store(store.clone());
        }
        Change::Secret(secret) => {
            state.upsert_secret(secret.clone());
        }
        Change::ConfigMap(config_map) => {
            state.upsert_config_map(config_map.clone());
        }
        Change::Event(event) => {
            state.upsert_event(event.clone());
        }
        Change::Remove(key) => {
            state.remove(key);
        }
        Change::Freshness(scope, freshness) => {
            state.set_freshness(scope.clone(), freshness.clone())
        }
        Change::Undecoded(undecoded) => state.record_undecoded(undecoded.clone()),
        Change::Unserved(kind) => {
            state.unserved.insert(*kind);
        }
    }
}

/// The history of every object of a fixture: each object first appears in an earlier
/// version, is deleted, then comes back in its final version. Freshness goes through
/// "untracked" first. The final state is the state of the fixture.
fn histories(fixture: &StateFixture) -> Vec<Vec<Change>> {
    let mut histories = Vec::new();
    for pod in &fixture.pods {
        let key = pod.meta.key(Kind::Pod);
        let earlier = Pod {
            meta: pod.meta.clone(),
            ..Pod::default()
        };
        histories.push(vec![
            Change::Pod(earlier),
            Change::Remove(key),
            Change::Pod(pod.clone()),
        ]);
    }
    for external_secret in &fixture.external_secrets {
        let key = external_secret.meta.key(Kind::ExternalSecret);
        let earlier = ExternalSecret {
            meta: external_secret.meta.clone(),
            ..ExternalSecret::default()
        };
        histories.push(vec![
            Change::ExternalSecret(earlier),
            Change::Remove(key),
            Change::ExternalSecret(external_secret.clone()),
        ]);
    }
    for store in &fixture.secret_stores {
        histories.push(vec![
            Change::Remove(store.meta.key(store.kind())),
            Change::SecretStore(store.clone()),
        ]);
    }
    for secret in &fixture.secrets {
        let earlier = SecretMeta {
            meta: secret.meta.clone(),
            keys: kd_core::model::KeyNames::Known(vec![Sym::new("earlier")]),
        };
        histories.push(vec![
            Change::Secret(earlier),
            Change::Remove(secret.meta.key(Kind::Secret)),
            Change::Secret(secret.clone()),
        ]);
    }
    for config_map in &fixture.config_maps {
        histories.push(vec![
            Change::Remove(config_map.meta.key(Kind::ConfigMap)),
            Change::ConfigMap(config_map.clone()),
        ]);
    }
    for event in &fixture.events {
        histories.push(vec![Change::Event(event.clone())]);
    }
    for entry in &fixture.freshness {
        let scope = Scope {
            kind: entry.kind,
            namespace: entry.namespace.clone(),
        };
        histories.push(vec![
            Change::Freshness(scope.clone(), Freshness::Untracked),
            Change::Freshness(scope, entry.freshness.clone()),
        ]);
    }
    for undecoded in &fixture.undecoded {
        histories.push(vec![Change::Undecoded(undecoded.clone())]);
    }
    for kind in &fixture.unserved {
        histories.push(vec![Change::Unserved(*kind)]);
    }
    histories
}

/// Applies the histories in the interleaving given by `order`: each entry is the index
/// of a history, and its n-th occurrence applies the n-th change of that history.
fn replay(histories: &[Vec<Change>], order: &[usize]) -> State {
    let mut state = State::new();
    let mut next_change = vec![0; histories.len()];
    for history_index in order {
        let position = next_change[*history_index];
        apply(&mut state, &histories[*history_index][position]);
        next_change[*history_index] = position + 1;
    }
    state
}

#[test]
fn same_final_state_gives_the_same_json_whatever_the_delta_order() {
    for (name, fixture, start) in fixture_cases() {
        let now = fixture.now;
        let expected = chain_json(&fixture.clone().into_state(), &start, now);
        let histories = histories(&fixture);
        let slots: Vec<usize> = histories
            .iter()
            .enumerate()
            .flat_map(|(index, history)| std::iter::repeat_n(index, history.len()))
            .collect();
        let mut runner = TestRunner::new(Config {
            cases: 32,
            failure_persistence: None,
            ..Config::default()
        });
        let result = runner.run(&Just(slots).prop_shuffle(), |order| {
            let json = chain_json(&replay(&histories, &order), &start, now);
            prop_assert_eq!(&json, &expected);
            Ok(())
        });
        assert!(result.is_ok(), "case {name}: {result:?}");
    }
}

// ---- Undecoded objects ----

#[test]
fn never_no_anomaly_with_undecoded_objects_on_a_crossed_kind() {
    for (name, fixture, start) in fixture_cases() {
        let now = fixture.now;
        let state = fixture.into_state();
        let document = compute_chain(&state, &start, now);
        if document.outcome != ChainOutcome::NoAnomaly {
            continue;
        }
        let crossed_scopes: Vec<(Kind, Option<String>)> = document
            .nodes
            .iter()
            .filter(|node| node.object.kind != Kind::Owner)
            .map(|node| (node.object.kind, node.object.namespace.clone()))
            .collect();
        for (kind, namespace) in crossed_scopes {
            let mut with_undecoded = state.clone();
            with_undecoded.record_undecoded(Undecoded {
                kind,
                namespace: namespace.as_deref().map(Sym::new),
                name: Some(Sym::new("not-decoded")),
                api_version: Some(Sym::new("v9")),
                code: Code::DecodeUnsupportedVersion,
                json_path: "apiVersion".to_string(),
            });
            let outcome = compute_chain(&with_undecoded, &start, now).outcome;
            assert_eq!(
                outcome,
                ChainOutcome::IncompleteDecode,
                "case {name}, undecoded {kind:?}"
            );
        }
    }
}

// ---- Evidence ----

/// A state where no kubelet message and no Event names anything.
fn without_messages(state: &State) -> State {
    let mut silent = state.clone();
    silent.events.clear();
    for pod in silent.pods.values_mut() {
        let statuses = pod
            .container_statuses
            .iter_mut()
            .chain(pod.init_container_statuses.iter_mut());
        for status in statuses {
            if let ContainerState::Waiting { message, .. } = &mut status.state {
                *message = None;
            }
        }
    }
    silent
}

/// The rules that blame a Secret or a ConfigMap wherever they appear.
const BLAMING_RULES: [Code; 7] = [
    Code::RuleSecretMissing,
    Code::RuleKeyMissingSyncFailed,
    Code::RuleKeyUnmapped,
    Code::RuleKeyMissingUndetermined,
    Code::RuleConfigMapMissing,
    Code::RuleConfigMapKeyMissing,
    Code::RuleImagePullSecret,
];

/// The rule that blames a Secret or a ConfigMap, if any: a blaming rule on a track or a
/// node, or an error track "link forbidden" through a forbidden Secret or ConfigMap (a
/// warning lead on a 403 link blames nothing: it says the link cannot be read).
fn blames_an_object(document: &ChainDocument) -> Option<Code> {
    let in_tracks = document
        .tracks
        .iter()
        .map(|track| track.rule)
        .find(|rule| BLAMING_RULES.contains(rule));
    let on_nodes = document
        .nodes
        .iter()
        .filter_map(|node| node.rule)
        .find(|rule| BLAMING_RULES.contains(rule));
    in_tracks
        .or(on_nodes)
        .or_else(|| forbidden_error_on_a_secret(document))
}

fn forbidden_error_on_a_secret(document: &ChainDocument) -> Option<Code> {
    let forbidden_objects: Vec<u32> = document
        .nodes
        .iter()
        .filter(|node| matches!(node.object.kind, Kind::Secret | Kind::ConfigMap))
        .filter(|node| node.rule == Some(Code::RuleLinkForbidden))
        .map(|node| node.id)
        .collect();
    document
        .tracks
        .iter()
        .filter(|track| track.rule == Code::RuleLinkForbidden)
        .filter(|track| track.severity == TrackSeverity::Error)
        .find(|track| track.nodes.iter().any(|id| forbidden_objects.contains(id)))
        .map(|track| track.rule)
}

/// The evidence rule is about the chain of a Pod: its Secrets are blamed only on a kubelet
/// message or an Event about the Pod. A chain started from an ExternalSecret reads no such
/// message.
#[test]
fn never_blames_a_secret_without_a_message_that_names_it() {
    for (name, fixture, start) in fixture_cases() {
        if start.kind != Kind::Pod {
            continue;
        }
        let now = fixture.now;
        let silent = without_messages(&fixture.into_state());
        let document = compute_chain(&silent, &start, now);
        assert_eq!(blames_an_object(&document), None, "case {name}");
    }
}

/// Every key that a Pod reads from a Secret or a ConfigMap (env and volume items).
fn keys_read(pod: &Pod) -> Vec<Sym> {
    let mut keys: Vec<Sym> = pod
        .all_containers()
        .flat_map(|container| &container.env_key_refs)
        .map(|reference| reference.key.clone())
        .chain(pod.volumes.iter().flat_map(|volume| volume.items.clone()))
        .collect();
    keys.sort();
    keys.dedup();
    keys
}

/// A decoy: a Secret named like the namespace of the Pod, with unknown keys, that the
/// first container reads with every key the Pod reads. Kubelet messages write
/// `Secret <namespace>/<name>`, so a loose match would blame the decoy.
fn with_namespace_named_decoy(state: &State, start: &ObjectKey) -> Option<(State, ObjectKey)> {
    let namespace = start.namespace.as_deref()?;
    let mut pod = state.pods.get(start)?.clone();
    let keys = keys_read(&pod);
    if keys.is_empty() {
        return None;
    }
    let container = pod.containers.first_mut()?;
    for key in keys {
        container.env_key_refs.push(EnvKeyRef {
            kind: RefKind::Secret,
            name: Sym::new(namespace),
            key,
            optional: false,
        });
    }
    let mut with_decoy = state.clone();
    with_decoy.upsert_pod(pod);
    let decoy = with_decoy.upsert_secret(SecretMeta {
        meta: Meta {
            name: Sym::new(namespace),
            namespace: Some(Sym::new(namespace)),
            ..Meta::default()
        },
        keys: KeyNames::Unknown,
    });
    Some((with_decoy, decoy))
}

#[test]
fn a_secret_named_like_the_namespace_is_never_blamed() {
    for (name, fixture, start) in fixture_cases() {
        let now = fixture.now;
        let state = fixture.into_state();
        let Some((with_decoy, decoy)) = with_namespace_named_decoy(&state, &start) else {
            continue;
        };
        let document = compute_chain(&with_decoy, &start, now);
        let decoy_node = document
            .nodes
            .iter()
            .find(|node| node.object == decoy)
            .expect("the decoy is a node of the chain");
        assert_eq!(decoy_node.rule, None, "case {name}");
        let blamed_by_a_track = document
            .tracks
            .iter()
            .any(|track| track.nodes.first() == Some(&decoy_node.id));
        assert!(!blamed_by_a_track, "case {name}");
    }
}

// ---- Conclusion label and dependencies ----

fn case(name: &str) -> (StateFixture, ObjectKey) {
    fixture_cases()
        .into_iter()
        .find(|(candidate, _, _)| candidate == name)
        .map(|(_, fixture, start)| (fixture, start))
        .expect("case")
}

#[test]
fn conclusion_change_is_marked_when_cached_data_becomes_live() {
    let (fixture, start) = case("absent-unconfirmed");
    let now = fixture.now;
    let cached_state = fixture.into_state();
    let previous = compute_chain(&cached_state, &start, now);
    assert_eq!(previous.tracks[0].certainty, Certainty::Probable);

    let mut live_state = cached_state.clone();
    let secret_scope = Scope {
        kind: Kind::Secret,
        namespace: Some("payments".to_string()),
    };
    live_state.set_freshness(
        secret_scope,
        Freshness::Absent {
            proof: AbsenceProof::Get {
                verified_at: now + 1_000,
            },
        },
    );
    let mut next = compute_chain(&live_state, &start, now + 2_000);
    mark_conclusion_change(&previous, &mut next, now + 2_000);
    assert_eq!(next.tracks[0].certainty, Certainty::Certain);
    assert_eq!(next.label.conclusion_updated_at, Some(now + 2_000));

    let mut same = compute_chain(&live_state, &start, now + 3_000);
    mark_conclusion_change(&next, &mut same, now + 3_000);
    assert_eq!(same.label.conclusion_updated_at, Some(now + 2_000));

    let other_start = ObjectKey::namespaced(Kind::Pod, "payments", "other");
    let mut other = compute_chain(&live_state, &other_start, now + 4_000);
    mark_conclusion_change(&same, &mut other, now + 4_000);
    assert_eq!(other.label.conclusion_updated_at, None);
}

/// A Secret that is missing, with the lists of its namespace as `lists` says.
fn missing_secret_with(lists: &[(Kind, Freshness)]) -> (Certainty, bool) {
    let (fixture, start) = case("secret-missing-env");
    let now = fixture.now;
    let mut state = fixture.into_state();
    for (kind, freshness) in lists {
        let scope = Scope {
            kind: *kind,
            namespace: Some("payments".to_string()),
        };
        state.set_freshness(scope, freshness.clone());
    }
    let document = compute_chain(&state, &start, now);
    let track = &document.tracks[0];
    assert_eq!(track.rule, Code::RuleSecretMissing);
    assert_eq!(track.severity, TrackSeverity::Error);
    (track.certainty, track.dated)
}

/// What was certain when it was read is told apart from what never was: its gravity stays.
#[test]
fn an_old_list_dates_a_verdict_and_an_unread_one_does_not() {
    use Certainty::{Certain, Probable};
    let old = Freshness::PossiblyStale { last_proof: 1 };
    let refused = Freshness::Forbidden { at: 1 };
    let (secrets, writers) = (Kind::Secret, Kind::ExternalSecret);

    assert_eq!(missing_secret_with(&[]), (Certain, false));
    // Offline, whichever list is the first to be old.
    let both = [(secrets, old.clone()), (writers, old.clone())];
    for lists in [&both[..], &both[..1], &both[1..]] {
        assert_eq!(missing_secret_with(lists), (Probable, true), "{lists:?}");
    }
    // It was only probable already: what may write the Secret is not known.
    for unread in [Freshness::Untracked, refused] {
        let live = [(writers, unread.clone())];
        assert_eq!(missing_secret_with(&live), (Probable, false), "{unread:?}");
        let offline = [(secrets, old.clone()), (writers, unread.clone())];
        assert_eq!(
            missing_secret_with(&offline),
            (Probable, false),
            "{unread:?}, offline"
        );
    }
}

#[test]
fn dependencies_are_the_objects_and_scopes_of_the_chain() {
    let (fixture, start) = case("siblings");
    let now = fixture.now;
    let (_, dependencies) = compute_chain_with_dependencies(&fixture.into_state(), &start, now);
    let objects: Vec<String> = dependencies
        .objects
        .iter()
        .map(|key| format!("{:?} {}", key.kind, key.name))
        .collect();
    assert_eq!(
        objects,
        vec![
            "Pod api-0",
            "Pod api-1",
            "Pod api-2",
            "ExternalSecret db",
            "SecretStore vault",
            "Secret db",
        ]
    );
    let scopes: Vec<String> = dependencies
        .scopes
        .iter()
        .map(|scope| {
            format!(
                "{:?} {}",
                scope.kind,
                scope.namespace.as_deref().unwrap_or("*")
            )
        })
        .collect();
    assert_eq!(
        scopes,
        vec![
            "Pod payments",
            "ExternalSecret payments",
            "SecretStore payments",
            "Secret payments",
            "Event payments",
        ]
    );
    // Every Pod of the namespace may be a sibling, even one that is not a node.
    let new_sibling = ObjectKey::namespaced(Kind::Pod, "payments", "api-99");
    assert!(dependencies.depends_on_object(&new_sibling));
    let other_namespace = ObjectKey::namespaced(Kind::Pod, "billing", "api-0");
    assert!(!dependencies.depends_on_object(&other_namespace));
    let unrelated_secret = ObjectKey::namespaced(Kind::Secret, "payments", "cache");
    assert!(!dependencies.depends_on_object(&unrelated_secret));
}

/// The "conclusion updated" case: cached data becomes live. No object changes, only
/// the freshness of a crossed scope, and the chain must still be recomputed.
#[test]
fn a_freshness_change_alone_makes_the_chain_dirty() {
    let (fixture, start) = case("absent-unconfirmed");
    let now = fixture.now;
    let cached_state = fixture.into_state();
    let (previous, dependencies) = compute_chain_with_dependencies(&cached_state, &start, now);
    let mut throttle = ChainThrottle::new();
    assert!(throttle.should_run(now));

    let secret_scope = Scope {
        kind: Kind::Secret,
        namespace: Some("payments".to_string()),
    };
    let mut live_state = cached_state.clone();
    live_state.set_freshness(secret_scope.clone(), Freshness::Live);
    assert!(dependencies.depends_on_scope(&secret_scope));
    if dependencies.depends_on_scope(&secret_scope) {
        throttle.mark_dirty();
    }
    let later = now + RECOMPUTE_INTERVAL_MS;
    assert!(throttle.should_run(later));
    let next = compute_chain(&live_state, &start, later);
    assert_ne!(previous.tracks[0].certainty, next.tracks[0].certainty);

    // A cluster-wide freshness is the fallback of every namespace.
    assert!(dependencies.depends_on_scope(&Scope {
        kind: Kind::Secret,
        namespace: None,
    }));
    // A scope the chain did not cross is not a dependency.
    assert!(!dependencies.depends_on_scope(&Scope {
        kind: Kind::ConfigMap,
        namespace: Some("payments".to_string()),
    }));
    assert!(!dependencies.depends_on_scope(&Scope {
        kind: Kind::Secret,
        namespace: Some("billing".to_string()),
    }));
}
