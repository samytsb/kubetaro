//! The hooks of the "Cluster" group: Event rows (Warnings first, preferred columns),
//! the Node summary, the Pods of a Node and the counts of a Namespace.

use kd_api::detail::DetailSummary;
use kd_api::resources::{CellValue, ColumnType, KindCategory, KindList, ResourceId, ResourceKind};
use kd_api::rows::Severity;
use kd_api::{Kind, ObjectKey};
use kd_core::kinds::{KindRef, RelationContext, builtin_kinds, enricher_for, resource_kind};
use kd_core::model::pod::PodPhase;
use kd_core::model::{Meta, OwnerRef, Pod, PodIndex, State, Sym, Uid};
use kd_core::resources::{
    ObjectState, TableConverter, compare_cells, parse_table, resource_detail_view,
};
use serde_json::{Value, json};
use std::cmp::Ordering;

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

/// The server writes how long ago an Event was, once: the list counts on from it.
#[test]
fn the_times_of_an_event_and_of_a_cron_job_go_on() {
    const NOW: i64 = 1_763_107_200_000;
    let cells = |kind: ResourceKind, column: &str, said: &[&str]| {
        let rows = said.iter().map(|text| {
            json!({"cells": ["one", text], "object": {"metadata": {"name": "one", "namespace": "shop"}}})
        });
        let table = json!({
            "kind": "Table", "apiVersion": "meta.k8s.io/v1", "metadata": {},
            "columnDefinitions": [
                {"name": "Name", "type": "string", "format": "name", "priority": 0},
                {"name": column, "type": "string", "priority": 0}],
            "rows": rows.collect::<Vec<_>>(),
        });
        let page = parse_table(table.to_string().as_bytes()).expect("a table");
        let mut converter = TableConverter::new(kind);
        converter.set_columns(page.columns.clone().expect("columns"));
        converter.set_now(NOW);
        let index = (converter.columns().iter())
            .position(|own| own.name == column)
            .expect("the column");
        assert_eq!(converter.columns()[index].column_type, ColumnType::Date);
        let rows = converter.rows(&page).into_iter();
        rows.map(|row| row.cells[index].clone()).collect::<Vec<_>>()
    };
    let ago = |seconds: i64| CellValue::Date(NOW - seconds * 1_000);
    let events = cells(
        kind("", "events"),
        "Last Seen",
        &["2m13s", "9s", "10m", "3d4h", "<unknown>"],
    );
    assert_eq!(events[0], ago(133));
    assert_eq!(events[3], ago(3 * 86_400 + 4 * 3_600));
    assert_eq!(events[4], CellValue::Text("<unknown>".to_string()));
    let order = compare_cells(Some(&events[1]), Some(&events[2]));
    assert_eq!(order, Ordering::Less, "9s is before 10m");
    let schedules = cells(
        kind("batch", "cronjobs"),
        "Last Schedule",
        &["45s", "<none>"],
    );
    let none = CellValue::Text("<none>".to_string());
    assert_eq!(schedules, [ago(45), none]);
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
    assert_eq!(value("kinds.field.node_cpu"), Some("3920m / 4000m"));
    assert_eq!(value("kinds.field.node_memory"), Some("15360Mi / 16384Mi"));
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

/// A Node owns its static Pods, which also run on it: one line each, with their health.
#[test]
fn a_node_lists_its_static_pods_once() {
    const NODE_UID: &str = "00000000-0000-4000-8000-0000000000aa";
    let mut state = State::default();
    let (etcd, mut mirror) = pod("kube-system", "etcd-node-a", "node-a", PodPhase::Running);
    mirror.meta.owner_references = vec![OwnerRef {
        kind: Sym::new("Node"),
        name: Sym::new("node-a"),
        uid: Uid::parse(NODE_UID).expect("a uid"),
        controller: true,
    }];
    state.pods.insert(etcd.clone(), mirror);
    let (web, running) = pod("shop", "web-0", "node-a", PodPhase::Running);
    state.pods.insert(web, running);
    let kinds = KindList {
        kinds: builtin_kinds(),
        ..KindList::default()
    };
    let nodes = kind("", "nodes");
    let view = resource_detail_view(
        &nodes,
        &ObjectKey::cluster(nodes.kind, "node-a"),
        ObjectState::Found(&json!({"metadata": {"name": "node-a", "uid": NODE_UID}})),
        Vec::new(),
        &RelationContext {
            state: &state,
            pods: &PodIndex::from_state(&state),
            kinds: &kinds,
            rows: &[],
        },
        0,
    );
    let DetailSummary::Resource(summary) = view.summary else {
        panic!("{:?}", view.summary);
    };
    assert_eq!(summary.relations.len(), 2, "{:?}", summary.relations);
    let line = summary
        .relations
        .iter()
        .find(|related| related.key.as_ref() == Some(&etcd))
        .expect("the static Pod");
    assert_eq!(
        line.label.as_deref(),
        Some("kinds.relation.node_pod_healthy")
    );
}

/// A reference that names its API version opens the object of that group: Knative has a
/// `Service` too, and the core `Service` of the same name often exists.
#[test]
fn a_reference_opens_the_kind_of_its_own_group() {
    let mut kinds = builtin_kinds();
    kinds.push(resource_kind(
        &KindRef::namespaced("serving.knative.dev", "v1", "services", "Service"),
        KindCategory::Custom,
    ));
    let kinds = KindList {
        kinds,
        ..KindList::default()
    };
    let state = State::default();
    let context = RelationContext {
        state: &state,
        pods: &PodIndex::from_state(&state),
        kinds: &kinds,
        rows: &[],
    };
    let opened = |kind: &ResourceKind, object: &Value| {
        let view = resource_detail_view(
            kind,
            &ObjectKey::namespaced(kind.kind, "shop", "one"),
            ObjectState::Found(object),
            Vec::new(),
            &context,
            0,
        );
        let DetailSummary::Resource(summary) = view.summary else {
            panic!("{:?}", view.summary);
        };
        assert_eq!(summary.relations.len(), 1, "{:?}", summary.relations);
        assert_eq!(summary.relations[0].kind_name, object["kind_name"]);
        summary.relations[0].key.as_ref().map(|key| key.kind)
    };
    let id = |group: &str, plural: &str| Some(Kind::Resource(ResourceId::of(group, plural)));
    for (api_version, kind_name, expected) in [
        (
            Some("serving.knative.dev/v1"),
            "Service",
            id("serving.knative.dev", "services"),
        ),
        (Some("v1"), "Service", id("", "services")),
        // Without an API version, the kind of Kubernetes.
        (None, "Service", id("", "services")),
        (Some(""), "Service", id("", "services")),
        // Kubernetes moved the kinds of this group to others.
        (
            Some("extensions/v1beta1"),
            "Ingress",
            id("networking.k8s.io", "ingresses"),
        ),
        // The cluster serves no kind of this name in this group.
        (Some("example.com/v1"), "Service", None),
    ] {
        let reference = json!({"apiVersion": api_version, "kind": kind_name, "name": "web",
            "namespace": "shop", "uid": "u-web"});
        let metadata = json!({"name": "one", "namespace": "shop"});
        let event = json!({"kind_name": kind_name, "metadata": metadata,
            "involvedObject": reference});
        assert_eq!(
            opened(&kind("", "events"), &event),
            expected,
            "an Event about {reference}"
        );
        let autoscaler = json!({"kind_name": kind_name, "metadata": metadata,
            "spec": {"scaleTargetRef": reference}});
        assert_eq!(
            opened(
                &kind("autoscaling", "horizontalpodautoscalers"),
                &autoscaler
            ),
            expected,
            "an autoscaler of {reference}"
        );
        let owned = json!({"kind_name": kind_name, "metadata":
            {"name": "one", "namespace": "shop", "ownerReferences": [reference]}});
        assert_eq!(
            opened(&kind("", "configmaps"), &owned),
            expected,
            "an object owned by {reference}"
        );
    }
}
