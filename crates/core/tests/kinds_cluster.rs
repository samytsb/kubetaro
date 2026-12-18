//! The hooks of the "Cluster" group: Event rows (Warnings first, preferred columns),
//! the Node summary, the Pods of a Node and the counts of a Namespace.

use kd_api::resources::{KindCategory, KindList, ResourceKind};
use kd_api::rows::Severity;
use kd_api::{Kind, ObjectKey};
use kd_core::kinds::{KindRef, RelationContext, builtin_kinds, enricher_for, resource_kind};
use kd_core::model::pod::PodPhase;
use kd_core::model::{Meta, Pod, PodIndex, State, Sym};
use kd_core::resources::{TableConverter, parse_table};
use serde_json::json;

const EVENTS_TABLE: &str = r#"{
  "kind": "Table", "apiVersion": "meta.k8s.io/v1", "metadata": {"resourceVersion": "7"},
  "columnDefinitions": [
    {"name": "Last Seen", "type": "string", "priority": 0},
    {"name": "Type", "type": "string", "priority": 0},
    {"name": "Reason", "type": "string", "priority": 0},
    {"name": "Object", "type": "string", "priority": 0},
    {"name": "Subobject", "type": "string", "priority": 1},
    {"name": "Source", "type": "string", "priority": 1},
    {"name": "Message", "type": "string", "priority": 0},
    {"name": "First Seen", "type": "string", "priority": 1},
    {"name": "Count", "type": "integer", "priority": 1},
    {"name": "Name", "type": "string", "format": "name", "priority": 1}
  ],
  "rows": [
    {"cells": ["2m", "Normal", "Pulled", "pod/web-0", "", "kubelet", "Pulled", "5m", 1, "web-0.1"],
     "object": {"metadata": {"name": "web-0.1", "namespace": "shop"}}},
    {"cells": ["1m", "Warning", "BackOff", "pod/web-0", "", "kubelet", "Back-off", "9m", 12, "web-0.2"],
     "object": {"metadata": {"name": "web-0.2", "namespace": "shop"}}}
  ]
}"#;

fn kind(group: &str, plural: &str) -> ResourceKind {
    builtin_kinds()
        .into_iter()
        .find(|kind| kind.group == group && kind.plural == plural)
        .unwrap_or_else(|| {
            resource_kind(
                &KindRef::cluster("", "v1", "unknown", "Unknown"),
                KindCategory::Cluster,
            )
        })
}

fn pod(namespace: &str, name: &str, node: &str, phase: PodPhase) -> (ObjectKey, Pod) {
    let pod = Pod {
        meta: Meta {
            name: Sym::new(name),
            namespace: Some(Sym::new(namespace)),
            ..Meta::default()
        },
        node_name: Some(Sym::new(node)),
        phase: Some(phase),
        ..Pod::default()
    };
    (ObjectKey::namespaced(Kind::Pod, namespace, name), pod)
}

#[test]
fn event_rows_put_warnings_first_with_the_page_columns() {
    let events = kind("", "events");
    assert_eq!(events.kind, Kind::Event);
    let page = parse_table(EVENTS_TABLE.as_bytes()).unwrap_or_default();
    let mut converter = TableConverter::new(events);
    if let Some(columns) = page.columns.clone() {
        converter.set_columns(columns);
    }
    let names: Vec<&str> = converter
        .columns()
        .iter()
        .take(converter.primary_columns())
        .map(|column| column.name.as_str())
        .collect();
    assert_eq!(
        names,
        vec!["Type", "Reason", "Object", "Message", "Count", "Last Seen"]
    );
    let rows = converter.rows(&page);
    assert_eq!(rows[0].severity, Severity::Healthy);
    assert_eq!(rows[1].severity, Severity::Warning);
    assert_eq!(rows[1].key.kind, Kind::Event);
}

#[test]
fn a_node_summary_has_roles_resources_pressure_taints_and_cordon() {
    let nodes = kind("", "nodes");
    let node = json!({
        "metadata": {"name": "node-a", "labels": {"node-role.kubernetes.io/worker": ""}},
        "spec": {"unschedulable": true,
                 "taints": [{"key": "dedicated", "value": "db", "effect": "NoSchedule"}]},
        "status": {
            "conditions": [
                {"type": "Ready", "status": "True"},
                {"type": "MemoryPressure", "status": "True"},
                {"type": "DiskPressure", "status": "False"}
            ],
            "addresses": [{"type": "InternalIP", "address": "10.0.0.4"}],
            "nodeInfo": {"kubeletVersion": "v1.34.1", "operatingSystem": "linux",
                         "architecture": "arm64", "osImage": "Ubuntu 24.04.1 LTS"},
            "capacity": {"cpu": "4", "memory": "16Gi", "pods": "110"},
            "allocatable": {"cpu": "3920m", "memory": "15Gi", "pods": "110"}
        }
    });
    let fields = enricher_for(&nodes).summary_fields(&nodes, &node);
    let value = |label: &str| {
        fields
            .iter()
            .find(|field| field.label == label)
            .map(|field| field.value.as_str())
    };
    assert_eq!(
        value("kinds.field.node_status"),
        Some("Ready,SchedulingDisabled")
    );
    assert_eq!(value("kinds.field.node_roles"), Some("worker"));
    assert_eq!(value("kinds.field.node_internal_ip"), Some("10.0.0.4"));
    assert_eq!(
        value("kinds.field.node_os"),
        Some("linux/arm64 · Ubuntu 24.04.1 LTS")
    );
    assert_eq!(value("kinds.field.node_cpu"), Some("3.92 / 4"));
    assert_eq!(value("kinds.field.node_memory"), Some("15Gi / 16Gi"));
    assert_eq!(value("kinds.field.node_pods"), Some("110 / 110"));
    assert_eq!(value("kinds.field.node_pressure"), Some("MemoryPressure"));
    assert_eq!(
        value("kinds.field.node_taints"),
        Some("dedicated=db:NoSchedule")
    );
    assert_eq!(
        value("kinds.field.node_cordoned"),
        Some("SchedulingDisabled")
    );
}

#[test]
fn nodes_list_their_pods_and_namespaces_count_what_is_loaded() {
    let mut state = State::default();
    for (key, pod) in [
        pod("shop", "web-0", "node-a", PodPhase::Running),
        pod("shop", "job-0", "node-a", PodPhase::Failed),
        pod("shop", "api-0", "node-b", PodPhase::Running),
    ] {
        state.pods.insert(key, pod);
    }
    let index = PodIndex::from_state(&state);
    let kinds = KindList {
        kinds: builtin_kinds(),
        discovered_at: None,
        failure: None,
        namespaces: None,
    };
    let context = RelationContext {
        state: &state,
        pods: &index,
        kinds: &kinds,
        rows: &[],
    };
    let nodes = kind("", "nodes");
    let related =
        enricher_for(&nodes).relations(&nodes, &json!({"metadata": {"name": "node-a"}}), &context);
    let names: Vec<(&str, Option<&str>)> = related
        .iter()
        .map(|related| (related.name.as_str(), related.label.as_deref()))
        .collect();
    // The failing Pod first.
    assert_eq!(
        names,
        vec![
            ("job-0", Some("kinds.relation.node_pod_failing")),
            ("web-0", Some("kinds.relation.node_pod_healthy")),
        ]
    );
    assert!(related.iter().all(|related| related.key.is_some()));

    let namespaces = kind("", "namespaces");
    let counts = enricher_for(&namespaces).relations(
        &namespaces,
        &json!({"metadata": {"name": "shop"}}),
        &context,
    );
    assert_eq!(counts.len(), 1);
    assert_eq!(counts[0].kind_name, "Pod");
    assert_eq!(counts[0].name, "3");

    let events = kind("", "events");
    let object = enricher_for(&events).relations(
        &events,
        &json!({"metadata": {"name": "web-0.2", "namespace": "shop"},
                "involvedObject": {"kind": "Pod", "namespace": "shop", "name": "web-0"}}),
        &context,
    );
    assert_eq!(
        object.first().and_then(|related| related.key.clone()),
        Some(ObjectKey::namespaced(Kind::Pod, "shop", "web-0"))
    );
}
