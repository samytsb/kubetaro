//! Discovery parsing and categorization on small fixtures.

use kd_api::resources::{KindCategory, ResourceId};
use kd_api::{Code, Kind};

use super::*;
use crate::live::fake::{FakeApiServer, FakeResponse, RouteMatch};

const AGGREGATED_APIS: &str = r#"{
  "kind": "APIGroupDiscoveryList",
  "apiVersion": "apidiscovery.k8s.io/v2",
  "items": [
    {"metadata": {"name": "apps"}, "versions": [
      {"version": "v1", "resources": [
        {"resource": "deployments", "responseKind": {"group": "apps", "version": "v1", "kind": "Deployment"},
         "scope": "Namespaced", "verbs": ["get", "list", "watch"],
         "subresources": [{"subresource": "scale"}]}
      ]}
    ]},
    {"metadata": {"name": "cert-manager.io"}, "versions": [
      {"version": "v1", "resources": [
        {"resource": "certificates", "responseKind": {"kind": "Certificate"}, "scope": "Namespaced", "verbs": ["list", "watch"]}
      ]},
      {"version": "v1alpha2", "resources": [
        {"resource": "certificates", "responseKind": {"kind": "Certificate"}, "scope": "Namespaced", "verbs": ["list", "watch"]}
      ]}
    ]},
    {"metadata": {"name": "coordination.k8s.io"}, "versions": [
      {"version": "v1", "resources": [
        {"resource": "leases", "responseKind": {"kind": "Lease"}, "scope": "Namespaced", "verbs": ["list", "watch"]}
      ]}
    ]},
    {"metadata": {"name": "external-secrets.io"}, "versions": [
      {"version": "v1", "resources": [
        {"resource": "externalsecrets", "responseKind": {"kind": "ExternalSecret"}, "scope": "Namespaced", "verbs": ["list", "watch"]}
      ]}
    ]},
    {"metadata": {"name": "metrics.example.io"}, "versions": [
      {"version": "v1", "resources": [
        {"resource": "reports", "responseKind": {"kind": "Report"}, "scope": "Cluster", "verbs": ["get"]}
      ]}
    ]}
  ]
}"#;

const AGGREGATED_CORE: &str = r#"{
  "kind": "APIGroupDiscoveryList",
  "items": [
    {"metadata": {}, "versions": [{"version": "v1", "resources": [
      {"resource": "pods", "responseKind": {"kind": "Pod"}, "scope": "Namespaced", "verbs": ["list", "watch"]},
      {"resource": "nodes", "responseKind": {"kind": "Node"}, "scope": "Cluster", "verbs": ["list", "watch"]},
      {"resource": "secrets", "responseKind": {"kind": "Secret"}, "scope": "Namespaced", "verbs": ["list", "watch"]}
    ]}]}
  ]
}"#;

fn aggregated() -> Vec<DiscoveredResource> {
    let mut resources = parse_aggregated(AGGREGATED_CORE.as_bytes())
        .ok()
        .flatten()
        .unwrap_or_default();
    resources.extend(
        parse_aggregated(AGGREGATED_APIS.as_bytes())
            .ok()
            .flatten()
            .unwrap_or_default(),
    );
    resources
}

#[test]
fn aggregated_discovery_gives_every_version_of_every_group() {
    let resources = aggregated();
    let certificates: Vec<&str> = resources
        .iter()
        .filter(|resource| resource.plural == "certificates")
        .map(|resource| resource.version.as_str())
        .collect();
    assert_eq!(certificates, vec!["v1", "v1alpha2"]);
    let nodes = resources.iter().find(|resource| resource.plural == "nodes");
    assert_eq!(nodes.map(|nodes| nodes.namespaced), Some(false));
    assert_eq!(nodes.map(|nodes| nodes.group.as_str()), Some(""));
}

#[test]
fn a_legacy_document_is_not_an_aggregated_one() {
    let legacy = r#"{"kind": "APIVersions", "versions": ["v1"]}"#;
    assert_eq!(parse_aggregated(legacy.as_bytes()), Ok(None));
    assert_eq!(
        parse_group_list(legacy.as_bytes()),
        Ok(vec![(String::new(), "v1".to_string())])
    );
    assert!(parse_aggregated(b"not json").is_err());
}

#[test]
fn legacy_groups_and_resource_lists_drop_subresources() {
    let groups = r#"{"kind": "APIGroupList", "groups": [
        {"name": "apps", "versions": [{"groupVersion": "apps/v1", "version": "v1"}],
         "preferredVersion": {"groupVersion": "apps/v1", "version": "v1"}},
        {"name": "batch", "versions": [{"version": "v1"}]}
    ]}"#;
    assert_eq!(
        parse_group_list(groups.as_bytes()),
        Ok(vec![
            ("apps".to_string(), "v1".to_string()),
            ("batch".to_string(), "v1".to_string())
        ])
    );
    let list = r#"{"kind": "APIResourceList", "groupVersion": "v1", "resources": [
        {"name": "pods", "namespaced": true, "kind": "Pod", "verbs": ["list", "watch"]},
        {"name": "pods/log", "namespaced": true, "kind": "Pod", "verbs": ["get"]}
    ]}"#;
    let resources = parse_resource_list("", "v1", list.as_bytes()).unwrap_or_default();
    assert_eq!(resources.len(), 1);
    assert!(resources[0].serves("watch"));
}

#[test]
fn the_kind_list_keeps_the_preferred_version_and_sorts_by_section() {
    let list = build_kind_list(&aggregated(), 42);
    let names: Vec<&str> = list.kinds.iter().map(|kind| kind.plural.as_str()).collect();
    // Workloads, Configuration (Leases, after the Secrets as in Lens), Cluster, then
    // custom kinds by group; a resource without `list` is left out.
    assert_eq!(
        names,
        vec![
            "pods",
            "deployments",
            "secrets",
            "leases",
            "nodes",
            // Read from the Secrets, which this cluster lists.
            "releases",
            "certificates",
            "externalsecrets"
        ]
    );
    let certificates = list.get(ResourceId::of("cert-manager.io", "certificates"));
    assert_eq!(certificates.map(|kind| kind.version.as_str()), Some("v1"));
    assert_eq!(
        certificates.map(|kind| kind.category),
        Some(KindCategory::Custom)
    );
    let secrets = list.get(ResourceId::of("", "secrets"));
    assert_eq!(secrets.map(|kind| kind.kind), Some(Kind::Secret));
    let eso = list.get(ResourceId::of("external-secrets.io", "externalsecrets"));
    // Listed with the other custom resources (the External Secrets view is apart).
    assert_eq!(eso.map(|kind| kind.dedicated_page), Some(false));
    assert_eq!(list.discovered_at, Some(42));
}

/// `/apis` is needed as much as `/api`: without it, the cluster would seem to serve the core
/// group and nothing else.
#[tokio::test(start_paused = true)]
async fn a_failure_of_apis_fails_the_whole_discovery() {
    for (answer, code) in [
        (
            FakeResponse::kube_status(503, "ServiceUnavailable", "starting"),
            Code::WatchError,
        ),
        (
            FakeResponse::kube_status(429, "TooManyRequests", "slow down"),
            Code::WatchThrottled,
        ),
        (FakeResponse::hang(), Code::WatchUnreachable),
        (FakeResponse::json(200, "not json"), Code::WatchError),
    ] {
        let server = FakeApiServer::new();
        server.always(
            RouteMatch::get("/api"),
            FakeResponse::json(200, AGGREGATED_CORE),
        );
        server.always(RouteMatch::get("/apis"), answer);
        assert_eq!(discover(&server).await, Err(code));
    }
}

#[tokio::test]
async fn a_legacy_group_that_is_down_is_skipped() {
    let server = FakeApiServer::new();
    let list = |plural: &str, kind: &str| {
        let resource = serde_json::json!({"name": plural, "namespaced": true, "kind": kind,
            "verbs": ["list"]});
        FakeResponse::json(
            200,
            &serde_json::json!({"kind": "APIResourceList", "resources": [resource]}).to_string(),
        )
    };
    for (path, answer) in [
        (
            "/api",
            FakeResponse::json(200, r#"{"kind": "APIVersions", "versions": ["v1"]}"#),
        ),
        (
            "/apis",
            FakeResponse::json(
                200,
                r#"{"kind": "APIGroupList", "groups": [
                    {"name": "metrics.k8s.io", "versions": [{"version": "v1beta1"}]},
                    {"name": "apps", "versions": [{"version": "v1"}]}]}"#,
            ),
        ),
        ("/api/v1", list("pods", "Pod")),
        (
            "/apis/metrics.k8s.io/v1beta1",
            FakeResponse::kube_status(503, "ServiceUnavailable", "no endpoints"),
        ),
        ("/apis/apps/v1", list("deployments", "Deployment")),
    ] {
        server.always(RouteMatch::get(path), answer);
    }
    let found = discover(&server).await.expect("a discovery");
    let names: Vec<&str> = found.iter().map(|found| found.plural.as_str()).collect();
    assert_eq!(names, ["pods", "deployments"]);
}

/// One resource of an aggregated discovery document, with `verbs`.
fn served(plural: &str, kind: &str, scope: &str, verbs: &[&str]) -> serde_json::Value {
    serde_json::json!({"resource": plural, "responseKind": {"kind": kind}, "scope": scope,
        "verbs": verbs})
}

/// One group of an aggregated discovery document: its versions, preferred first.
fn group(name: &str, versions: &[(&str, Vec<serde_json::Value>)]) -> serde_json::Value {
    let versions: Vec<serde_json::Value> = versions
        .iter()
        .map(|(version, resources)| serde_json::json!({"version": version, "resources": resources}))
        .collect();
    serde_json::json!({"metadata": {"name": name}, "versions": versions})
}

/// The built-in kinds that had no entry before (Endpoints, ReplicationControllers,
/// Leases, RuntimeClasses, the admission webhooks, APIServices, CSRs, the CSI kinds,
/// VolumeAttachments and the API Priority and Fairness kinds) come out of discovery
/// under their Lens section, after the kinds already listed there; the built-in kinds
/// that no group file lists stay hidden.
#[test]
fn the_hidden_built_in_kinds_have_their_lens_section() {
    const RW: &[&str] = &[
        "create", "delete", "get", "list", "patch", "update", "watch",
    ];
    let namespaced = |plural: &str, kind: &str| served(plural, kind, "Namespaced", RW);
    let cluster = |plural: &str, kind: &str| served(plural, kind, "Cluster", RW);
    let core = serde_json::json!({"kind": "APIGroupDiscoveryList", "items": [
        {"metadata": {}, "versions": [{"version": "v1", "resources": [
            served("bindings", "Binding", "Namespaced", &["create"]),
            served("componentstatuses", "ComponentStatus", "Cluster", &["get", "list"]),
            namespaced("endpoints", "Endpoints"),
            cluster("nodes", "Node"),
            namespaced("pods", "Pod"),
            namespaced("podtemplates", "PodTemplate"),
            namespaced("replicationcontrollers", "ReplicationController"),
            namespaced("services", "Service"),
        ]}]}
    ]});
    let apis = serde_json::json!({"kind": "APIGroupDiscoveryList", "items": [
        group("apiregistration.k8s.io", &[("v1", vec![cluster("apiservices", "APIService")])]),
        group("apps", &[("v1", vec![
            namespaced("controllerrevisions", "ControllerRevision"),
            namespaced("deployments", "Deployment"),
            namespaced("replicasets", "ReplicaSet"),
        ])]),
        group("events.k8s.io", &[("v1", vec![namespaced("events", "Event")])]),
        group("rbac.authorization.k8s.io", &[("v1", vec![cluster("clusterroles", "ClusterRole")])]),
        group("scheduling.k8s.io", &[("v1", vec![cluster("priorityclasses", "PriorityClass")])]),
        group("coordination.k8s.io", &[("v1", vec![namespaced("leases", "Lease")])]),
        group("node.k8s.io", &[("v1", vec![cluster("runtimeclasses", "RuntimeClass")])]),
        group("discovery.k8s.io", &[("v1", vec![namespaced("endpointslices", "EndpointSlice")])]),
        group("flowcontrol.apiserver.k8s.io", &[
            ("v1", vec![
                cluster("flowschemas", "FlowSchema"),
                cluster("prioritylevelconfigurations", "PriorityLevelConfiguration"),
            ]),
            ("v1beta3", vec![
                cluster("flowschemas", "FlowSchema"),
                cluster("prioritylevelconfigurations", "PriorityLevelConfiguration"),
            ]),
        ]),
        group("admissionregistration.k8s.io", &[("v1", vec![
            cluster("mutatingwebhookconfigurations", "MutatingWebhookConfiguration"),
            cluster("validatingadmissionpolicies", "ValidatingAdmissionPolicy"),
            cluster("validatingwebhookconfigurations", "ValidatingWebhookConfiguration"),
        ])]),
        group("storage.k8s.io", &[("v1", vec![
            cluster("csidrivers", "CSIDriver"),
            cluster("csinodes", "CSINode"),
            namespaced("csistoragecapacities", "CSIStorageCapacity"),
            cluster("storageclasses", "StorageClass"),
            cluster("volumeattachments", "VolumeAttachment"),
        ])]),
        group("certificates.k8s.io", &[("v1", vec![
            cluster("certificatesigningrequests", "CertificateSigningRequest"),
        ])]),
    ]});
    let mut resources = parse_aggregated(core.to_string().as_bytes())
        .ok()
        .flatten()
        .unwrap_or_default();
    resources.extend(
        parse_aggregated(apis.to_string().as_bytes())
            .ok()
            .flatten()
            .unwrap_or_default(),
    );
    let list = build_kind_list(&resources, 42);
    let section = |category: KindCategory| -> Vec<&str> {
        list.kinds
            .iter()
            .filter(|kind| kind.category == category)
            .map(|kind| kind.plural.as_str())
            .collect()
    };
    assert_eq!(
        section(KindCategory::Workloads),
        [
            "pods",
            "deployments",
            "replicasets",
            "replicationcontrollers"
        ]
    );
    assert_eq!(
        section(KindCategory::Network),
        ["services", "endpoints", "endpointslices"]
    );
    assert_eq!(
        section(KindCategory::Config),
        [
            "priorityclasses",
            "runtimeclasses",
            "leases",
            "mutatingwebhookconfigurations",
            "validatingwebhookconfigurations"
        ]
    );
    assert_eq!(
        section(KindCategory::Storage),
        [
            "storageclasses",
            "csidrivers",
            "csinodes",
            "volumeattachments"
        ]
    );
    assert_eq!(
        section(KindCategory::Cluster),
        [
            "nodes",
            "apiservices",
            "flowschemas",
            "prioritylevelconfigurations"
        ]
    );
    assert_eq!(
        section(KindCategory::Access),
        ["clusterroles", "certificatesigningrequests"]
    );
    assert!(section(KindCategory::Custom).is_empty());
    // Hidden: no group file lists them (and a binding has no `list`).
    for hidden in [
        "bindings",
        "componentstatuses",
        "podtemplates",
        "controllerrevisions",
        "events",
        "validatingadmissionpolicies",
        "csistoragecapacities",
    ] {
        assert!(
            list.kinds.iter().all(|kind| kind.plural != hidden),
            "{hidden} has no entry"
        );
    }
    // Scope and version come from discovery: the preferred version of the group, and
    // the generic table of each (no engine kind, no page of its own).
    for (group, plural, namespaced) in [
        ("", "endpoints", true),
        ("", "replicationcontrollers", true),
        ("coordination.k8s.io", "leases", true),
        ("flowcontrol.apiserver.k8s.io", "flowschemas", false),
        ("certificates.k8s.io", "certificatesigningrequests", false),
    ] {
        let kind = list.get(ResourceId::of(group, plural));
        assert_eq!(
            kind.map(|kind| kind.namespaced),
            Some(namespaced),
            "{plural}"
        );
        assert_eq!(
            kind.map(|kind| kind.version.as_str()),
            Some("v1"),
            "{plural}"
        );
        assert_eq!(
            kind.map(|kind| kind.kind),
            Some(Kind::Resource(ResourceId::of(group, plural)))
        );
        assert_eq!(kind.map(|kind| kind.dedicated_page), Some(false));
    }
}

/// Every kind of the six group files has its sidebar label in every language (a kind
/// without one would show its singular Kubernetes kind, "Lease").
#[test]
fn every_kind_of_a_group_file_has_its_label_in_every_language() {
    for kind in crate::kinds::builtin_kinds() {
        let key = kd_catalog::kinds::label_key(&kind.group, &kind.plural);
        for locale in kd_catalog::Locale::ALL {
            assert!(
                kd_catalog::strings::lookup(locale, &key).is_some(),
                "{locale}: {key}"
            );
        }
    }
}
