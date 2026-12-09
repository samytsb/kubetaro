//! Discovery parsing and categorization on small fixtures.

use kd_api::Kind;
use kd_api::resources::{KindCategory, ResourceId};

use super::*;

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
    // Workloads, Configuration, Cluster, then custom kinds by group; leases (a
    // Kubernetes group that no group file lists) and a resource without `list` are
    // left out.
    assert_eq!(
        names,
        vec![
            "pods",
            "deployments",
            "secrets",
            "nodes",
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
