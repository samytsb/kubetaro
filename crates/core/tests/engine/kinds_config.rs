//! The hooks of the "Configuration" group through the generic detail: a Secret gets
//! its Pods and its ExternalSecret (metadata only, no field), an HPA its metrics and
//! its workload, a PDB the Pods it protects, a quota its usage lines.

use kd_api::detail::{DetailSummary, DetailTab};
use kd_api::resources::{KindList, ResourceKind, ResourceSummary};
use kd_api::{Kind, ObjectKey};
use kd_core::kinds::RelationContext;
use kd_core::kinds::builtin_kinds;
use kd_core::model::eso::SecretTarget;
use kd_core::model::pod::{RefKind, VolumeRef};
use kd_core::model::{ExternalSecret, Meta, Pairs, Pod, PodIndex, State, Sym};
use kd_core::resources::{ObjectState, resource_detail_view, sanitize_object};
use serde_json::{Value, json};

fn kind(plural: &str) -> ResourceKind {
    builtin_kinds()
        .into_iter()
        .find(|kind| kind.plural == plural)
        .unwrap_or_else(|| panic!("{plural}"))
}

fn meta(namespace: &str, name: &str) -> Meta {
    Meta {
        name: Sym::new(name),
        namespace: Some(Sym::new(namespace)),
        ..Meta::default()
    }
}

fn state() -> State {
    let mut state = State::new();
    let mut mounting = Pod {
        meta: meta("shop", "web-0"),
        volumes: vec![VolumeRef {
            volume: Sym::new("creds"),
            kind: RefKind::Secret,
            name: Sym::new("db"),
            ..VolumeRef::default()
        }],
        ..Pod::default()
    };
    mounting.meta.labels = Pairs(vec![(Sym::new("app"), Sym::new("web"))]);
    state.upsert_pod(mounting);
    let mut pulling = Pod {
        meta: meta("shop", "api-0"),
        image_pull_secrets: vec![Sym::new("db")],
        ..Pod::default()
    };
    pulling.meta.labels = Pairs(vec![(Sym::new("app"), Sym::new("api"))]);
    state.upsert_pod(pulling);
    state.upsert_pod(Pod {
        meta: meta("other", "web-0"),
        ..Pod::default()
    });
    state.upsert_external_secret(ExternalSecret {
        meta: meta("shop", "db-sync"),
        target: SecretTarget {
            name: Some(Sym::new("db")),
            ..SecretTarget::default()
        },
        ..ExternalSecret::default()
    });
    state
}

fn summary_of(
    plural: &str,
    key: ObjectKey,
    mut object: Value,
    state: &State,
) -> (ResourceSummary, Vec<DetailTab>) {
    let kind = kind(plural);
    sanitize_object(&mut object, kind.is_secret());
    let kinds = KindList {
        kinds: builtin_kinds(),
        discovered_at: None,
        failure: None,
        namespaces: None,
    };
    let pods = PodIndex::from_state(state);
    let context = RelationContext {
        state,
        pods: &pods,
        kinds: &kinds,
        rows: &[],
    };
    let view = resource_detail_view(
        &kind,
        &key,
        ObjectState::Found(&object),
        Vec::new(),
        &context,
        0,
    );
    match view.summary {
        DetailSummary::Resource(summary) => (summary, view.tabs),
        other => panic!("{other:?}"),
    }
}

fn values(summary: &ResourceSummary, label: &str) -> Vec<String> {
    summary
        .fields
        .iter()
        .filter(|field| field.label == label)
        .map(|field| field.value.clone())
        .collect()
}

#[test]
fn a_secret_lists_its_pods_and_its_external_secret_without_any_field() {
    let state = state();
    let secret = json!({
        "apiVersion": "v1", "kind": "Secret",
        "metadata": {"name": "db", "namespace": "shop", "uid": "u-1"},
        "data": {"password": "c2VjcmV0"}, "type": "Opaque",
    });
    let (summary, tabs) = summary_of(
        "secrets",
        ObjectKey::namespaced(Kind::Secret, "shop", "db"),
        secret,
        &state,
    );
    assert!(summary.metadata_only);
    assert!(summary.fields.is_empty());
    // Its relations are shown in "Related": no Why tab.
    assert!(!tabs.contains(&DetailTab::Why));
    let related: Vec<(String, String, Option<String>)> = summary
        .relations
        .iter()
        .map(|related| {
            (
                related.kind_name.clone(),
                related.name.clone(),
                related.label.clone(),
            )
        })
        .collect();
    assert_eq!(
        related,
        vec![
            (
                "ExternalSecret".to_string(),
                "db-sync".to_string(),
                Some("kinds.relation.config_written_by".to_string())
            ),
            (
                "Pod".to_string(),
                "api-0".to_string(),
                Some("kinds.relation.config_used_by".to_string())
            ),
            (
                "Pod".to_string(),
                "web-0".to_string(),
                Some("kinds.relation.config_used_by".to_string())
            ),
        ]
    );
    assert!(!format!("{summary:?}").contains("c2VjcmV0"));
}

#[test]
fn a_config_map_shows_its_key_names_only() {
    let state = state();
    let config_map = json!({
        "apiVersion": "v1", "kind": "ConfigMap",
        "metadata": {"name": "settings", "namespace": "shop"},
        "data": {"b.yaml": "value-b", "a.conf": "value-a"},
        "binaryData": {"logo.png": "iVBOR"},
        "immutable": true,
    });
    let (summary, tabs) = summary_of(
        "configmaps",
        ObjectKey::namespaced(Kind::ConfigMap, "shop", "settings"),
        config_map,
        &state,
    );
    assert_eq!(values(&summary, "kinds.field.cm_key_count"), vec!["3"]);
    assert_eq!(
        values(&summary, "kinds.field.cm_keys"),
        vec!["a.conf, b.yaml"]
    );
    assert_eq!(
        values(&summary, "kinds.field.cm_binary_keys"),
        vec!["logo.png"]
    );
    assert_eq!(values(&summary, "kinds.field.cfg_immutable"), vec!["true"]);
    assert!(!format!("{:?}", summary.fields).contains("value-a"));
    assert_eq!(
        tabs,
        [DetailTab::Overview, DetailTab::Events, DetailTab::Yaml],
        "a ConfigMap has no Why tab"
    );
}

#[test]
fn an_hpa_shows_its_metrics_and_its_workload() {
    let state = state();
    let hpa = json!({
        "apiVersion": "autoscaling/v2", "kind": "HorizontalPodAutoscaler",
        "metadata": {"name": "web", "namespace": "shop"},
        "spec": {
            "scaleTargetRef": {"apiVersion": "apps/v1", "kind": "Deployment", "name": "web"},
            "maxReplicas": 10,
            "metrics": [
                {"type": "Resource", "resource": {"name": "cpu", "target": {"type": "Utilization", "averageUtilization": 80}}},
                {"type": "Pods", "pods": {"metric": {"name": "requests_per_second"}, "target": {"type": "AverageValue", "averageValue": "1k"}}}
            ]
        },
        "status": {
            "currentReplicas": 3, "desiredReplicas": 4,
            "currentMetrics": [
                {"type": "Resource", "resource": {"name": "cpu", "current": {"averageUtilization": 95, "averageValue": "950m"}}}
            ]
        }
    });
    let id = kind("horizontalpodautoscalers").id;
    let (summary, _) = summary_of(
        "horizontalpodautoscalers",
        ObjectKey::namespaced(Kind::Resource(id), "shop", "web"),
        hpa,
        &state,
    );
    assert_eq!(
        values(&summary, "kinds.field.hpa_target"),
        vec!["Deployment/web"]
    );
    assert_eq!(values(&summary, "kinds.field.hpa_min_replicas"), vec!["1"]);
    assert_eq!(
        values(&summary, "kinds.field.hpa_desired_replicas"),
        vec!["4"]
    );
    assert_eq!(
        values(&summary, "kinds.field.hpa_metric"),
        vec!["cpu: 95%/80%", "requests_per_second: <unknown>/1k"]
    );
    let target = summary
        .relations
        .iter()
        .find(|related| related.label.as_deref() == Some("kinds.relation.hpa_scales"))
        .expect("scale target");
    assert_eq!(target.kind_name, "Deployment");
    assert!(target.key.is_some());
}

#[test]
fn a_pdb_protects_the_pods_it_selects_and_a_quota_shows_its_usage() {
    let state = state();
    let pdb = json!({
        "apiVersion": "policy/v1", "kind": "PodDisruptionBudget",
        "metadata": {"name": "web-pdb", "namespace": "shop"},
        "spec": {"minAvailable": 1, "selector": {"matchLabels": {"app": "web"}}},
        "status": {"currentHealthy": 1, "desiredHealthy": 1, "expectedPods": 1, "disruptionsAllowed": 0}
    });
    let id = kind("poddisruptionbudgets").id;
    let (summary, _) = summary_of(
        "poddisruptionbudgets",
        ObjectKey::namespaced(Kind::Resource(id), "shop", "web-pdb"),
        pdb,
        &state,
    );
    assert_eq!(
        values(&summary, "kinds.field.pdb_selector"),
        vec!["app=web"]
    );
    assert_eq!(values(&summary, "kinds.field.pdb_healthy"), vec!["1/1"]);
    let protected: Vec<&str> = summary
        .relations
        .iter()
        .filter(|related| related.label.as_deref() == Some("kinds.relation.pdb_protects"))
        .map(|related| related.name.as_str())
        .collect();
    assert_eq!(protected, vec!["web-0"]);

    let quota = json!({
        "apiVersion": "v1", "kind": "ResourceQuota",
        "metadata": {"name": "compute", "namespace": "shop"},
        "spec": {"hard": {"pods": "10", "requests.memory": "1Gi"}},
        "status": {"hard": {"pods": "10", "requests.memory": "1Gi"}, "used": {"pods": "9", "requests.memory": "512Mi"}}
    });
    let id = kind("resourcequotas").id;
    let (summary, _) = summary_of(
        "resourcequotas",
        ObjectKey::namespaced(Kind::Resource(id), "shop", "compute"),
        quota,
        &state,
    );
    assert_eq!(
        values(&summary, "kinds.field.quota_usage"),
        vec!["pods: 9/10 (90%)", "requests.memory: 512Mi/1Gi (50%)"]
    );
}
