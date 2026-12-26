//! The rules of the three families, written as their tools write them (from their sources and
//! their documentation, not from a cluster), read, brought together and changed.

mod orders;
mod page;
mod rules;
mod seen;

use kd_api::compliance::*;
use kd_api::resources::KindList;
use kd_api::{Freshness, Kind, Scope, UnixMillis};
use serde_json::{Value, json};

use super::wire::Definition;
use crate::discovery::{DiscoveredResource, build_kind_list};
use crate::model::meta::{OwnerRef, Pairs};
use crate::model::pod::{ContainerSpec, PodPhase};
use crate::model::time::parse_rfc3339_millis;
use crate::model::{Pod, State, Sym};

const OLD: &str = "/apis/kyverno.io";
const NEW: &str = "/apis/policies.kyverno.io/v1";
const CONSTRAINTS: &str = "/apis/constraints.gatekeeper.sh/v1beta1";
const REPORTS: &str = "/apis/wgpolicyk8s.io/v1alpha2";
const DEPLOYMENTS: &str = "/apis/apps/v1/deployments";
const UID: &str = "0b7c1d4e-5f60-4a1b-9c2d-3e4f5a6b7c8d";

fn at(text: &str) -> UnixMillis {
    parse_rfc3339_millis(text).expect("a time")
}

fn now() -> UnixMillis {
    at("2026-12-26T12:00:00Z")
}

/// What a cluster serves, by group, version, plural and kind.
fn served(kyverno: bool, gatekeeper: bool) -> KindList {
    let namespaced = |plural: &str| {
        !plural.starts_with("cluster")
            && !matches!(
                plural,
                "namespaces" | "validatingpolicies" | "mutatingpolicies" | "constrainttemplates"
            )
            && !plural.starts_with("k8s")
    };
    let mut kinds = vec![
        ("", "v1", "pods", "Pod"),
        ("", "v1", "namespaces", "Namespace"),
        ("apps", "v1", "deployments", "Deployment"),
        ("apps", "v1", "replicasets", "ReplicaSet"),
        ("apps", "v1", "statefulsets", "StatefulSet"),
    ];
    if kyverno {
        kinds.extend([
            ("kyverno.io", "v1", "clusterpolicies", "ClusterPolicy"),
            ("kyverno.io", "v1", "policies", "Policy"),
            ("kyverno.io", "v2", "policyexceptions", "PolicyException"),
            ("kyverno.io", "v2", "cleanuppolicies", "CleanupPolicy"),
            (
                KYVERNO_GROUP,
                "v1",
                "validatingpolicies",
                "ValidatingPolicy",
            ),
            (
                KYVERNO_GROUP,
                "v1",
                "namespacedvalidatingpolicies",
                "NamespacedValidatingPolicy",
            ),
            (KYVERNO_GROUP, "v1", "mutatingpolicies", "MutatingPolicy"),
            (KYVERNO_GROUP, "v1", "policyexceptions", "PolicyException"),
            (
                "wgpolicyk8s.io",
                "v1alpha2",
                "policyreports",
                "PolicyReport",
            ),
            (
                "wgpolicyk8s.io",
                "v1alpha2",
                "clusterpolicyreports",
                "ClusterPolicyReport",
            ),
        ]);
    }
    if gatekeeper {
        kinds.extend([
            (
                GATEKEEPER_TEMPLATES_GROUP,
                "v1",
                "constrainttemplates",
                "ConstraintTemplate",
            ),
            (
                GATEKEEPER_GROUP,
                "v1beta1",
                "k8srequiredlabels",
                "K8sRequiredLabels",
            ),
        ]);
    }
    let kinds: Vec<DiscoveredResource> = kinds
        .into_iter()
        .map(|(group, version, plural, kind)| DiscoveredResource {
            group: group.to_string(),
            version: version.to_string(),
            plural: plural.to_string(),
            kind: kind.to_string(),
            namespaced: namespaced(plural),
            verbs: vec!["get".to_string(), "list".to_string(), "watch".to_string()],
        })
        .collect();
    build_kind_list(&kinds, 0)
}

/// `object` with the fields of `more` over its own.
fn with(mut object: Value, more: Value) -> Value {
    fn merge(own: &mut Value, more: Value) {
        match (own, more) {
            (Value::Object(own), Value::Object(more)) => {
                for (name, value) in more {
                    merge(own.entry(name).or_insert(Value::Null), value);
                }
            }
            (own, more) => *own = more,
        }
    }
    merge(&mut object, more);
    object
}

fn metadata(name: &str) -> Value {
    json!({"name": name, "uid": UID, "resourceVersion": "4711", "generation": 3})
}

/// A policy of the first family with two rules, as the server gives it: with its defaults.
fn cluster_policy(name: &str, action: &str) -> Value {
    json!({
        "apiVersion": "kyverno.io/v1", "kind": "ClusterPolicy", "metadata": metadata(name),
        "spec": {
            "admission": true, "background": true, "emitWarning": false,
            "validationFailureAction": action,
            "rules": [
                {
                    "name": "team",
                    "match": {"any": [{"resources": {"kinds": ["Pod"]}}]},
                    "exclude": {"any": [{"resources": {"namespaces": ["kube-system"]}}]},
                    "validate": {"message": "the label team is missing",
                        "allowExistingViolations": true,
                        "pattern": {"metadata": {"labels": {"team": "?*"}}}},
                },
                {
                    "name": "owner",
                    "match": {"any": [{"resources": {"kinds": ["Pod", "Service"]}}]},
                    "validate": {"message": "the label owner is missing",
                        "allowExistingViolations": true,
                        "pattern": {"metadata": {"labels": {"owner": "?*"}}}},
                },
            ],
        },
        "status": {"conditions": [
            {"type": "Ready", "status": "True", "reason": "Succeeded", "message": "Ready"}]},
    })
}

fn validating_policy(name: &str, actions: Value) -> Value {
    json!({
        "apiVersion": "policies.kyverno.io/v1", "kind": "ValidatingPolicy",
        "metadata": metadata(name),
        "spec": {
            "validationActions": actions,
            "evaluation": {"admission": {"enabled": true}, "background": {"enabled": true}},
            "matchConstraints": {"resourceRules": [{"apiGroups": [""], "apiVersions": ["v1"],
                "operations": ["CREATE", "UPDATE"], "resources": ["pods"]}]},
            "validations": [{"expression": "object.spec.hostNetwork != true",
                "message": "the network of the Node is not for Pods"}],
        },
        "status": {"conditionStatus": {"ready": true, "message": "", "conditions": [
            {"type": "WebhookConfigured", "status": "True"}]}},
    })
}

fn constraint(name: &str, action: &str) -> Value {
    json!({
        "apiVersion": "constraints.gatekeeper.sh/v1beta1", "kind": "K8sRequiredLabels",
        "metadata": metadata(name),
        "spec": {
            "enforcementAction": action,
            "match": {"kinds": [{"apiGroups": ["apps"], "kinds": ["Deployment"]}],
                "excludedNamespaces": ["kube-system"]},
            "parameters": {"labels": ["team"]},
        },
        "status": {
            "auditTimestamp": "2026-12-26T11:59:00Z", "totalViolations": 0,
            "byPod": [{"id": "gatekeeper-audit-0", "enforced": true, "observedGeneration": 3}],
        },
    })
}

fn template() -> Value {
    json!({
        "apiVersion": "templates.gatekeeper.sh/v1", "kind": "ConstraintTemplate",
        "metadata": {"name": "k8srequiredlabels", "annotations": {
            "metadata.gatekeeper.sh/title": "Required labels",
            "description": "Requires resources to contain specified labels."}},
        "spec": {"crd": {"spec": {"names": {"kind": "K8sRequiredLabels"}}},
            "targets": [{"target": "admission.k8s.gatekeeper.sh", "rego": "package x"}]},
        "status": {"created": true, "byPod": [{"id": "a", "templateUID": "u"}]},
    })
}

/// A Deployment of Kyverno with these arguments. Its label has the version of its chart.
fn kyverno_deployment(component: &str, version: &str, args: &[&str]) -> Value {
    json!({
        "metadata": {"name": format!("kyverno-{component}"), "namespace": "kyverno",
            "labels": {"app.kubernetes.io/component": component,
                "app.kubernetes.io/version": "3.5.2"}},
        "spec": {"template": {"spec": {"containers": [{"name": "kyverno",
            "image": format!("reg.kyverno.io/kyverno/kyverno:{version}"), "args": args}]}}},
        "status": {"replicas": 1, "readyReplicas": 1},
    })
}

fn gatekeeper_deployment(part: &str, ready: u32) -> Value {
    json!({
        "metadata": {"name": "gatekeeper", "namespace": "gatekeeper-system",
            "labels": {"control-plane": part, "gatekeeper.sh/system": "yes"}},
        "spec": {"template": {"spec": {"containers": [
            {"name": "manager", "image": "openpolicyagent/gatekeeper:v3.24.0", "args": []}]}}},
        "status": {"replicas": 1, "readyReplicas": ready},
    })
}

fn list_of(items: &[Value]) -> crate::live::fake::FakeResponse {
    let body = json!({"kind": "List", "metadata": {}, "items": items});
    crate::live::fake::FakeResponse::json(200, &body.to_string())
}

/// Reads `object`, by its kind.
fn read(object: &Value) -> Definition {
    let kind = object["kind"].as_str().expect("a kind");
    let group = object["apiVersion"]
        .as_str()
        .and_then(|version| version.split_once('/'))
        .expect("a group")
        .0;
    let family = PolicyFamily::of_group(group).expect("a family");
    super::read::read_rule(object, family, kind, &Default::default()).expect("a rule")
}

/// A Pod of `owner` in `shop`.
fn pod(name: &str, owner: Option<(&str, &str)>) -> Pod {
    let mut pod = Pod {
        containers: vec![ContainerSpec {
            name: Sym::new("app"),
            image: Some(Sym::new("app:1")),
            ..ContainerSpec::default()
        }],
        phase: Some(PodPhase::Running),
        ..Pod::default()
    };
    pod.meta.name = Sym::new(name);
    pod.meta.namespace = Some(Sym::new("shop"));
    if let Some((kind, owner)) = owner {
        if kind == "ReplicaSet"
            && let Some((_, hash)) = owner.rsplit_once('-')
        {
            pod.meta.labels = Pairs(vec![(Sym::new("pod-template-hash"), Sym::new(hash))]);
        }
        pod.meta.owner_references = vec![OwnerRef {
            kind: Sym::new(kind),
            name: Sym::new(owner),
            uid: Default::default(),
            controller: true,
        }];
    }
    pod
}

/// The Deployments `api` and `api-gateway`, and the StatefulSet `db`.
fn shop() -> State {
    let mut state = State::new();
    for (name, owner) in [
        ("api-5d8f7c9b6-xk2lp", ("ReplicaSet", "api-5d8f7c9b6")),
        ("api-5d8f7c9b6-9zq4m", ("ReplicaSet", "api-5d8f7c9b6")),
        (
            "api-gateway-6b7d9f8c5-aaaaa",
            ("ReplicaSet", "api-gateway-6b7d9f8c5"),
        ),
        ("db-0", ("StatefulSet", "db")),
    ] {
        state.upsert_pod(pod(name, Some(owner)));
    }
    let everywhere = Scope {
        kind: Kind::Pod,
        namespace: None,
    };
    state.set_freshness(everywhere, Freshness::Live);
    state
}
