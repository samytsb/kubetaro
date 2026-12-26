//! The "Cluster" group of the generic browser: Nodes, Namespaces, Events,
//! CustomResourceDefinitions (the UI draws their entry first in "Custom resources"),
//! then APIServices, FlowSchemas and PriorityLevelConfigurations.
//!
//! - Nodes: severity from the `Status` cell (`NotReady` failing, cordoned a warning),
//!   the node summary (status, roles from the labels, kubelet version, addresses,
//!   OS and architecture, allocatable and capacity, pressure conditions, taints,
//!   cordon) and the Pods of the node from the Pod index, labelled by their health.
//! - Namespaces: severity from the phase, the phase, and the count of the loaded
//!   objects of each kind in the namespace (Pods and ExternalSecrets of the engine, the
//!   rows of the generic tables loaded now).
//! - Events (the "Événements" page): Warnings first, the columns type, reason, object,
//!   message, count and last seen; the summary of the Event and its involved object.
//! - CustomResourceDefinitions: group, kind, plural, versions and scope, and the
//!   loaded objects of the custom kind.
//! - APIServices, FlowSchemas and PriorityLevelConfigurations have the default hooks:
//!   the columns of the server (a FlowSchema shows `MissingPL` before its age, see
//!   [`FLOW_SCHEMA_COLUMNS`]), no severity, no summary line of their own.

use std::collections::BTreeMap;

use kd_api::Kind;
use kd_api::resources::{KindCategory, RelatedObject, RelationKind, ResourceKind, SummaryField};
use kd_api::rows::Severity;
use kd_api::view::ListView;
use serde_json::Value;

use super::{
    KindEnricher, KindRef, RelationContext, RowCells, engine_kind, field, text_at, value_at,
};
use crate::model::{RawMessage, display_status};

/// The kinds of the group, in sidebar order.
const KINDS: &[KindRef] = &[
    KindRef::cluster("", "v1", "nodes", "Node"),
    KindRef::cluster("", "v1", "namespaces", "Namespace"),
    KindRef::namespaced("", "v1", "events", "Event"),
    KindRef::cluster(
        "apiextensions.k8s.io",
        "v1",
        "customresourcedefinitions",
        "CustomResourceDefinition",
    ),
    KindRef::cluster("apiregistration.k8s.io", "v1", "apiservices", "APIService"),
    KindRef::cluster(FLOW_CONTROL_GROUP, "v1", "flowschemas", "FlowSchema"),
    KindRef::cluster(
        FLOW_CONTROL_GROUP,
        "v1",
        "prioritylevelconfigurations",
        "PriorityLevelConfiguration",
    ),
];

/// The API group of CustomResourceDefinitions.
const CRD_GROUP: &str = "apiextensions.k8s.io";

/// The API group of the API Priority and Fairness kinds.
const FLOW_CONTROL_GROUP: &str = "flowcontrol.apiserver.k8s.io";

/// The columns of a FlowSchema shown by default, in order: its priority level and
/// precedence, then `MissingPL` (a reference to a missing level) before the age.
pub const FLOW_SCHEMA_COLUMNS: &[&str] = &[
    "Name",
    "PriorityLevel",
    "MatchingPrecedence",
    "DistinguisherMethod",
    "MissingPL",
    "Age",
];

/// Catalog keys of the summary fields and relation labels of the group (their French
/// text is in `kd_catalog`, file `kinds/cluster.rs`).
pub mod keys {
    /// Node: `Ready`, `NotReady,SchedulingDisabled`...
    pub const NODE_STATUS: &str = "kinds.field.node_status";
    /// Node: roles from the `node-role.kubernetes.io/*` labels.
    pub const NODE_ROLES: &str = "kinds.field.node_roles";
    /// Node: `status.nodeInfo.kubeletVersion`.
    pub const NODE_KUBELET: &str = "kinds.field.node_kubelet";
    /// Node: the `InternalIP` address.
    pub const NODE_INTERNAL_IP: &str = "kinds.field.node_internal_ip";
    /// Node: the `ExternalIP` address.
    pub const NODE_EXTERNAL_IP: &str = "kinds.field.node_external_ip";
    /// Node: `linux/amd64 · Ubuntu 24.04.1 LTS`.
    pub const NODE_OS: &str = "kinds.field.node_os";
    /// Node: `status.nodeInfo.kernelVersion`.
    pub const NODE_KERNEL: &str = "kinds.field.node_kernel";
    /// Node: `status.nodeInfo.containerRuntimeVersion`.
    pub const NODE_RUNTIME: &str = "kinds.field.node_runtime";
    /// Node: CPU, allocatable / capacity.
    pub const NODE_CPU: &str = "kinds.field.node_cpu";
    /// Node: memory, allocatable / capacity.
    pub const NODE_MEMORY: &str = "kinds.field.node_memory";
    /// Node: Pods, allocatable / capacity.
    pub const NODE_PODS: &str = "kinds.field.node_pods";
    /// Node: the pressure conditions that are `True`.
    pub const NODE_PRESSURE: &str = "kinds.field.node_pressure";
    /// Node: `spec.taints`.
    pub const NODE_TAINTS: &str = "kinds.field.node_taints";
    /// Node: `SchedulingDisabled` when `spec.unschedulable`.
    pub const NODE_CORDONED: &str = "kinds.field.node_cordoned";
    /// Namespace: `status.phase`.
    pub const NAMESPACE_PHASE: &str = "kinds.field.namespace_phase";
    /// Event: `type`.
    pub const EVENT_TYPE: &str = "kinds.field.event_type";
    /// Event: `reason`.
    pub const EVENT_REASON: &str = "kinds.field.event_reason";
    /// Event: `pod/web-0` (the involved object).
    pub const EVENT_OBJECT: &str = "kinds.field.event_object";
    /// Event: `involvedObject.fieldPath`.
    pub const EVENT_FIELD_PATH: &str = "kinds.field.event_field_path";
    /// Event: `message`.
    pub const EVENT_MESSAGE: &str = "kinds.field.event_message";
    /// Event: `count` (or `series.count`).
    pub const EVENT_COUNT: &str = "kinds.field.event_count";
    /// Event: `reportingComponent` or `source.component`, and the host.
    pub const EVENT_SOURCE: &str = "kinds.field.event_source";
    /// Event: `firstTimestamp` (or `eventTime`).
    pub const EVENT_FIRST_SEEN: &str = "kinds.field.event_first_seen";
    /// Event: `lastTimestamp` (or `series.lastObservedTime`, or `eventTime`).
    pub const EVENT_LAST_SEEN: &str = "kinds.field.event_last_seen";
    /// CRD: `spec.group`.
    pub const CRD_GROUP: &str = "kinds.field.crd_group";
    /// CRD: `spec.names.kind`.
    pub const CRD_KIND: &str = "kinds.field.crd_kind";
    /// CRD: `spec.names.plural`.
    pub const CRD_PLURAL: &str = "kinds.field.crd_plural";
    /// CRD: `spec.scope`.
    pub const CRD_SCOPE: &str = "kinds.field.crd_scope";
    /// CRD: the served versions.
    pub const CRD_VERSIONS: &str = "kinds.field.crd_versions";
    /// CRD: the storage version.
    pub const CRD_STORAGE: &str = "kinds.field.crd_storage";
    /// CRD: `spec.names.shortNames`.
    pub const CRD_SHORT_NAMES: &str = "kinds.field.crd_short_names";
    /// Relation of a Node: a healthy Pod on it.
    pub const NODE_POD_HEALTHY: &str = "kinds.relation.node_pod_healthy";
    /// Relation of a Node: a Pod starting or terminating on it.
    pub const NODE_POD_PROGRESSING: &str = "kinds.relation.node_pod_progressing";
    /// Relation of a Node: a Pod that needs attention on it.
    pub const NODE_POD_WARNING: &str = "kinds.relation.node_pod_warning";
    /// Relation of a Node: a failing Pod on it.
    pub const NODE_POD_FAILING: &str = "kinds.relation.node_pod_failing";
    /// Relation of a Node: a Pod without a status yet on it.
    pub const NODE_POD_UNKNOWN: &str = "kinds.relation.node_pod_unknown";
    /// Relation of a Namespace: the count of the loaded objects of a kind (the count
    /// is the name of the related object, which has no key).
    pub const NAMESPACE_COUNT: &str = "kinds.relation.namespace_count";
    /// Relation of an Event: its involved object.
    pub const EVENT_OBJECT_RELATION: &str = "kinds.relation.event_object";
    /// Relation of a CRD: a loaded object of its kind.
    pub const CRD_OBJECT: &str = "kinds.relation.crd_object";
}

/// Most Pods of a Node listed in its relations.
const MAX_NODE_PODS: usize = 500;

/// Most objects of a custom kind listed in the relations of its CRD.
const MAX_CRD_OBJECTS: usize = 50;

/// The Node conditions that say the node is under pressure when `True`.
const PRESSURE_CONDITIONS: &[&str] = &[
    "MemoryPressure",
    "DiskPressure",
    "PIDPressure",
    "NetworkUnavailable",
];

/// The hooks of the "Cluster" group.
#[derive(Debug, Clone, Copy, Default)]
pub struct ClusterKinds;

impl KindEnricher for ClusterKinds {
    fn views(&self, kind: &ResourceKind) -> &'static [ListView] {
        match which(kind) {
            Some(ClusterKind::Node) => super::FAILING_WARNING,
            Some(ClusterKind::Event) => super::WARNING,
            _ => &[],
        }
    }

    fn category(&self) -> KindCategory {
        KindCategory::Cluster
    }

    fn kinds(&self) -> &'static [KindRef] {
        KINDS
    }

    fn severity(&self, kind: &ResourceKind, row: RowCells<'_>) -> Severity {
        match which(kind) {
            Some(ClusterKind::Node) => row.text("Status").map_or(Severity::Unknown, node_severity),
            Some(ClusterKind::Namespace) => match row.text("Status") {
                Some("Active") => Severity::Healthy,
                Some("Terminating") => Severity::Progressing,
                _ => Severity::Unknown,
            },
            Some(ClusterKind::Event) => event_severity(row.text("Type")),
            // The `Table` of a CRD has its name and creation time only.
            Some(ClusterKind::Crd) | None => Severity::Unknown,
        }
    }

    fn summary_fields(&self, kind: &ResourceKind, object: &Value) -> Vec<SummaryField> {
        match which(kind) {
            Some(ClusterKind::Node) => node_fields(object),
            Some(ClusterKind::Namespace) => text_at(object, &["status", "phase"])
                .map(|phase| vec![field(keys::NAMESPACE_PHASE, phase)])
                .unwrap_or_default(),
            Some(ClusterKind::Event) => event_fields(object),
            Some(ClusterKind::Crd) => crd_fields(object),
            None => Vec::new(),
        }
    }

    fn relations(
        &self,
        kind: &ResourceKind,
        object: &Value,
        context: &RelationContext<'_>,
    ) -> Vec<RelatedObject> {
        let name = text_at(object, &["metadata", "name"]).unwrap_or_default();
        match which(kind) {
            Some(ClusterKind::Node) => node_pods(name, context),
            Some(ClusterKind::Namespace) => namespace_counts(name, context),
            Some(ClusterKind::Event) => event_object(object, context).into_iter().collect(),
            Some(ClusterKind::Crd) => crd_objects(object, context),
            None => Vec::new(),
        }
    }

    fn preferred_columns(&self, kind: &ResourceKind) -> Option<&'static [&'static str]> {
        match which(kind) {
            Some(ClusterKind::Node) => {
                Some(&["Name", "Status", "Roles", "Version", "Internal-IP", "Age"])
            }
            Some(ClusterKind::Event) => {
                Some(&["Type", "Reason", "Object", "Message", "Count", "Last Seen"])
            }
            None if kind.group == FLOW_CONTROL_GROUP && kind.plural == "flowschemas" => {
                Some(FLOW_SCHEMA_COLUMNS)
            }
            _ => None,
        }
    }
}

/// The kinds of this group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClusterKind {
    Node,
    Namespace,
    Event,
    Crd,
}

fn which(kind: &ResourceKind) -> Option<ClusterKind> {
    match (kind.group.as_str(), kind.plural.as_str()) {
        ("", "nodes") => Some(ClusterKind::Node),
        ("", "namespaces") => Some(ClusterKind::Namespace),
        ("", "events") => Some(ClusterKind::Event),
        (CRD_GROUP, "customresourcedefinitions") => Some(ClusterKind::Crd),
        _ => None,
    }
}

// ------------------------------------------------------------------ severity

/// The severity of the `Status` cell of a Node (`Ready`, `NotReady`,
/// `Ready,SchedulingDisabled`): not ready, or `Unknown` (no Ready condition ever
/// posted), is failing; cordoned is a warning.
pub fn node_severity(status: &str) -> Severity {
    let parts: Vec<&str> = status.split(',').map(str::trim).collect();
    if parts
        .iter()
        .any(|part| *part == "NotReady" || *part == "Unknown")
    {
        return Severity::Failing;
    }
    if parts.contains(&"Ready") {
        if parts.contains(&"SchedulingDisabled") {
            return Severity::Warning;
        }
        return Severity::Healthy;
    }
    Severity::Unknown
}

/// The severity of the `Type` cell of an Event: a Warning first.
fn event_severity(event_type: Option<&str>) -> Severity {
    match event_type {
        Some("Warning") => Severity::Warning,
        Some("Normal") => Severity::Healthy,
        _ => Severity::Unknown,
    }
}

// ------------------------------------------------------------------ nodes

fn node_fields(object: &Value) -> Vec<SummaryField> {
    let mut fields = Vec::new();
    let cordoned =
        value_at(object, &["spec", "unschedulable"]).and_then(Value::as_bool) == Some(true);
    let mut status = match condition_status(object, "Ready") {
        // Like kubectl: a Ready condition that is not `True` is `NotReady`, no Ready
        // condition at all is `Unknown`.
        Some("True") => "Ready",
        Some(_) => "NotReady",
        None => "Unknown",
    }
    .to_string();
    if cordoned {
        status.push_str(",SchedulingDisabled");
    }
    fields.push(field(keys::NODE_STATUS, status));
    fields.push(field(keys::NODE_ROLES, node_roles(object)));
    let info =
        |name: &str| text_at(object, &["status", "nodeInfo", name]).filter(|t| !t.is_empty());
    if let Some(version) = info("kubeletVersion") {
        fields.push(field(keys::NODE_KUBELET, version));
    }
    if let Some(address) = node_address(object, "InternalIP") {
        fields.push(field(keys::NODE_INTERNAL_IP, address));
    }
    if let Some(address) = node_address(object, "ExternalIP") {
        fields.push(field(keys::NODE_EXTERNAL_IP, address));
    }
    let platform = match (info("operatingSystem"), info("architecture")) {
        (Some(os), Some(arch)) => Some(format!("{os}/{arch}")),
        (Some(os), None) => Some(os.to_string()),
        (None, Some(arch)) => Some(arch.to_string()),
        (None, None) => None,
    };
    let os = match (platform, info("osImage")) {
        (Some(platform), Some(image)) => Some(format!("{platform} · {image}")),
        (Some(platform), None) => Some(platform),
        (None, Some(image)) => Some(image.to_string()),
        (None, None) => None,
    };
    if let Some(os) = os {
        fields.push(field(keys::NODE_OS, os));
    }
    if let Some(kernel) = info("kernelVersion") {
        fields.push(field(keys::NODE_KERNEL, kernel));
    }
    if let Some(runtime) = info("containerRuntimeVersion") {
        fields.push(field(keys::NODE_RUNTIME, runtime));
    }
    let resource = |name: &str, format: fn(&str) -> Option<String>| {
        let allocatable = text_at(object, &["status", "allocatable", name]).and_then(format);
        let capacity = text_at(object, &["status", "capacity", name]).and_then(format);
        match (allocatable, capacity) {
            (Some(allocatable), Some(capacity)) => Some(format!("{allocatable} / {capacity}")),
            (Some(one), None) | (None, Some(one)) => Some(one),
            (None, None) => None,
        }
    };
    if let Some(cpu) = resource("cpu", format_cpu) {
        fields.push(field(keys::NODE_CPU, cpu));
    }
    if let Some(memory) = resource("memory", format_memory) {
        fields.push(field(keys::NODE_MEMORY, memory));
    }
    if let Some(pods) = resource("pods", |text| Some(text.to_string())) {
        fields.push(field(keys::NODE_PODS, pods));
    }
    let pressure: Vec<&str> = PRESSURE_CONDITIONS
        .iter()
        .copied()
        .filter(|condition| condition_status(object, condition) == Some("True"))
        .collect();
    if !pressure.is_empty() {
        fields.push(field(keys::NODE_PRESSURE, pressure.join(", ")));
    }
    let taints = node_taints(object);
    if !taints.is_empty() {
        fields.push(field(keys::NODE_TAINTS, taints.join(", ")));
    }
    if cordoned {
        fields.push(field(keys::NODE_CORDONED, "SchedulingDisabled"));
    }
    fields
}

/// The `status` of the condition `condition_type` (`"True"`, `"False"`, `"Unknown"`).
fn condition_status<'a>(object: &'a Value, condition_type: &str) -> Option<&'a str> {
    value_at(object, &["status", "conditions"])?
        .as_array()?
        .iter()
        .find(|condition| condition.get("type").and_then(Value::as_str) == Some(condition_type))?
        .get("status")?
        .as_str()
}

/// The roles of a Node, like `kubectl get nodes`: the `node-role.kubernetes.io/<role>`
/// labels and the `kubernetes.io/role` label, sorted; `<none>` without any.
pub fn node_roles(object: &Value) -> String {
    let mut roles: Vec<String> = Vec::new();
    if let Some(labels) = value_at(object, &["metadata", "labels"]).and_then(Value::as_object) {
        for (key, value) in labels {
            if let Some(role) = key.strip_prefix("node-role.kubernetes.io/") {
                if !role.is_empty() {
                    roles.push(role.to_string());
                }
            } else if key == "kubernetes.io/role"
                && let Some(role) = value.as_str().filter(|role| !role.is_empty())
            {
                roles.push(role.to_string());
            }
        }
    }
    roles.sort();
    roles.dedup();
    if roles.is_empty() {
        "<none>".to_string()
    } else {
        roles.join(",")
    }
}

fn node_address(object: &Value, address_type: &str) -> Option<String> {
    value_at(object, &["status", "addresses"])?
        .as_array()?
        .iter()
        .find(|address| address.get("type").and_then(Value::as_str) == Some(address_type))?
        .get("address")?
        .as_str()
        .filter(|address| !address.is_empty())
        .map(str::to_string)
}

/// `key=value:Effect` (or `key:Effect`) of each taint.
fn node_taints(object: &Value) -> Vec<String> {
    let Some(taints) = value_at(object, &["spec", "taints"]).and_then(Value::as_array) else {
        return Vec::new();
    };
    taints
        .iter()
        .filter_map(|taint| {
            let key = taint.get("key")?.as_str()?;
            let effect = taint.get("effect").and_then(Value::as_str).unwrap_or("");
            let value = taint
                .get("value")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty());
            Some(match value {
                Some(value) => format!("{key}={value}:{effect}"),
                None => format!("{key}:{effect}"),
            })
        })
        .collect()
}

/// The number of bytes of a memory quantity (`16Gi`, `16384Mi`, `16G`, `17179869184`).
pub fn quantity_bytes(text: &str) -> Option<f64> {
    const SUFFIXES: &[(&str, f64)] = &[
        ("Ki", 1024.0),
        ("Mi", 1_048_576.0),
        ("Gi", 1_073_741_824.0),
        ("Ti", 1_099_511_627_776.0),
        ("Pi", 1_125_899_906_842_624.0),
        ("Ei", 1_152_921_504_606_846_976.0),
        ("k", 1e3),
        ("M", 1e6),
        ("G", 1e9),
        ("T", 1e12),
        ("P", 1e15),
        ("E", 1e18),
        ("m", 1e-3),
    ];
    let text = text.trim();
    for (suffix, factor) in SUFFIXES {
        if let Some(number) = text.strip_suffix(suffix) {
            return number.parse::<f64>().ok().map(|number| number * factor);
        }
    }
    text.parse::<f64>().ok()
}

/// A memory quantity in `Gi` (one decimal) from 1 Gi, else in `Mi`.
pub fn format_memory(text: &str) -> Option<String> {
    let bytes = quantity_bytes(text)?;
    let gibibytes = bytes / 1_073_741_824.0;
    if gibibytes >= 1.0 {
        Some(format!("{}Gi", trim_number(gibibytes, 1)))
    } else {
        Some(format!("{}Mi", trim_number(bytes / 1_048_576.0, 0)))
    }
}

/// A CPU quantity in cores (`3920m` gives `3.92`).
pub fn format_cpu(text: &str) -> Option<String> {
    let text = text.trim();
    let cores = match text.strip_suffix('m') {
        Some(millis) => millis.parse::<f64>().ok()? / 1000.0,
        None => text.parse::<f64>().ok()?,
    };
    Some(trim_number(cores, 2))
}

/// A number with at most `decimals` decimals, without trailing zeros.
fn trim_number(value: f64, decimals: usize) -> String {
    let text = format!("{value:.decimals$}");
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        text
    }
}

/// The Pods of the node, the failing first, labelled by their health.
fn node_pods(name: &str, context: &RelationContext<'_>) -> Vec<RelatedObject> {
    if name.is_empty() {
        return Vec::new();
    }
    let mut pods: Vec<(Severity, kd_api::ObjectKey)> = context
        .pods
        .pods_on_node(name)
        .into_iter()
        .map(|key| {
            let severity = context
                .state
                .pods
                .get(&key)
                .map_or(Severity::Unknown, |pod| display_status(pod).severity);
            (severity, key)
        })
        .collect();
    pods.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    pods.into_iter()
        .take(MAX_NODE_PODS)
        .map(|(severity, key)| context.pod(&key, node_pod_label(severity)))
        .collect()
}

/// The relation label of a Pod of a node, by its health.
pub fn node_pod_label(severity: Severity) -> &'static str {
    match severity {
        Severity::Healthy => keys::NODE_POD_HEALTHY,
        Severity::Progressing => keys::NODE_POD_PROGRESSING,
        Severity::Warning => keys::NODE_POD_WARNING,
        Severity::Failing => keys::NODE_POD_FAILING,
        Severity::Unknown => keys::NODE_POD_UNKNOWN,
    }
}

// ------------------------------------------------------------------ namespaces

/// One entry per loaded kind with objects in the namespace: the kind and the count
/// (as the name). Pods and ExternalSecrets come from the engine, the other kinds from
/// the rows of the generic tables loaded now.
fn namespace_counts(name: &str, context: &RelationContext<'_>) -> Vec<RelatedObject> {
    if name.is_empty() {
        return Vec::new();
    }
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let in_namespace = |key: &kd_api::ObjectKey| key.namespace.as_deref() == Some(name);
    let pods = context
        .state
        .pods
        .keys()
        .filter(|key| in_namespace(key))
        .count();
    if pods > 0 {
        counts.insert("Pod".to_string(), pods);
    }
    let external_secrets = context
        .state
        .external_secrets
        .keys()
        .filter(|key| in_namespace(key))
        .count();
    if external_secrets > 0 {
        counts.insert("ExternalSecret".to_string(), external_secrets);
    }
    for row in context.rows {
        if !in_namespace(&row.key) || matches!(row.key.kind, Kind::Pod | Kind::ExternalSecret) {
            continue;
        }
        let kind_name = context.kinds.by_kind(row.key.kind).map_or_else(
            || row.key.kind.as_str().to_string(),
            |kind| kind.name.clone(),
        );
        *counts.entry(kind_name).or_default() += 1;
    }
    counts
        .into_iter()
        .map(|(kind_name, count)| RelatedObject {
            relation: RelationKind::Related,
            label: Some(keys::NAMESPACE_COUNT.to_string()),
            kind_name,
            namespace: None,
            name: count.to_string(),
            key: None,
        })
        .collect()
}

// ------------------------------------------------------------------ events

fn event_fields(object: &Value) -> Vec<SummaryField> {
    let mut fields = Vec::new();
    let text = |path: &[&str]| text_at(object, path).filter(|text| !text.is_empty());
    if let Some(event_type) = text(&["type"]) {
        fields.push(field(keys::EVENT_TYPE, event_type));
    }
    if let Some(reason) = text(&["reason"]) {
        fields.push(field(keys::EVENT_REASON, reason));
    }
    if let (Some(kind), Some(name)) = (
        text(&["involvedObject", "kind"]),
        text(&["involvedObject", "name"]),
    ) {
        fields.push(field(
            keys::EVENT_OBJECT,
            format!("{}/{name}", kind.to_lowercase()),
        ));
    }
    if let Some(path) = text(&["involvedObject", "fieldPath"]) {
        fields.push(field(keys::EVENT_FIELD_PATH, path));
    }
    if let Some(message) = text(&["message"]) {
        fields.push(field(
            keys::EVENT_MESSAGE,
            RawMessage::sanitized(message.trim()),
        ));
    }
    let count = value_at(object, &["count"])
        .or_else(|| value_at(object, &["series", "count"]))
        .and_then(Value::as_u64)
        .unwrap_or(1);
    fields.push(field(keys::EVENT_COUNT, count.to_string()));
    let component = text(&["reportingComponent"]).or_else(|| text(&["source", "component"]));
    let host = text(&["reportingInstance"]).or_else(|| text(&["source", "host"]));
    let source = match (component, host) {
        (Some(component), Some(host)) if component != host => Some(format!("{component}, {host}")),
        (Some(one), _) | (None, Some(one)) => Some(one.to_string()),
        (None, None) => None,
    };
    if let Some(source) = source {
        fields.push(field(keys::EVENT_SOURCE, source));
    }
    if let Some(first) = text(&["firstTimestamp"]).or_else(|| text(&["eventTime"])) {
        fields.push(field(keys::EVENT_FIRST_SEEN, first));
    }
    if let Some(last) = text(&["lastTimestamp"])
        .or_else(|| text(&["series", "lastObservedTime"]))
        .or_else(|| text(&["eventTime"]))
    {
        fields.push(field(keys::EVENT_LAST_SEEN, last));
    }
    fields
}

/// The involved object of an Event, openable when its kind is discovered.
fn event_object(object: &Value, context: &RelationContext<'_>) -> Option<RelatedObject> {
    let kind_name = text_at(object, &["involvedObject", "kind"]).filter(|kind| !kind.is_empty())?;
    let name = text_at(object, &["involvedObject", "name"]).filter(|name| !name.is_empty())?;
    let namespace =
        text_at(object, &["involvedObject", "namespace"]).filter(|namespace| !namespace.is_empty());
    let safe = |text: &str| kd_api::text::display_safe(text).into_owned();
    Some(RelatedObject {
        relation: RelationKind::Related,
        label: Some(keys::EVENT_OBJECT_RELATION.to_string()),
        kind_name: safe(kind_name),
        namespace: namespace.map(safe),
        name: safe(name),
        key: context.key_in(
            text_at(object, &["involvedObject", "apiVersion"]),
            kind_name,
            namespace,
            name,
        ),
    })
}

// ------------------------------------------------------------------ CRDs

fn crd_fields(object: &Value) -> Vec<SummaryField> {
    let mut fields = Vec::new();
    let text = |path: &[&str]| text_at(object, path).filter(|text| !text.is_empty());
    if let Some(group) = text(&["spec", "group"]) {
        fields.push(field(keys::CRD_GROUP, group));
    }
    if let Some(kind) = text(&["spec", "names", "kind"]) {
        fields.push(field(keys::CRD_KIND, kind));
    }
    if let Some(plural) = text(&["spec", "names", "plural"]) {
        fields.push(field(keys::CRD_PLURAL, plural));
    }
    if let Some(scope) = text(&["spec", "scope"]) {
        fields.push(field(keys::CRD_SCOPE, scope));
    }
    let versions: Vec<&Value> = value_at(object, &["spec", "versions"])
        .and_then(Value::as_array)
        .map(|versions| versions.iter().collect())
        .unwrap_or_default();
    let served: Vec<&str> = versions
        .iter()
        .filter(|version| version.get("served").and_then(Value::as_bool) != Some(false))
        .filter_map(|version| version.get("name")?.as_str())
        .collect();
    if !served.is_empty() {
        fields.push(field(keys::CRD_VERSIONS, served.join(", ")));
    }
    let storage = versions
        .iter()
        .find(|version| version.get("storage").and_then(Value::as_bool) == Some(true))
        .and_then(|version| version.get("name")?.as_str());
    if let Some(storage) = storage {
        fields.push(field(keys::CRD_STORAGE, storage));
    }
    let short_names: Vec<&str> = value_at(object, &["spec", "names", "shortNames"])
        .and_then(Value::as_array)
        .map(|names| names.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if !short_names.is_empty() {
        fields.push(field(keys::CRD_SHORT_NAMES, short_names.join(", ")));
    }
    fields
}

/// The loaded objects of the kind of a CRD (rows of its generic table).
fn crd_objects(object: &Value, context: &RelationContext<'_>) -> Vec<RelatedObject> {
    let (Some(group), Some(plural)) = (
        text_at(object, &["spec", "group"]),
        text_at(object, &["spec", "names", "plural"]),
    ) else {
        return Vec::new();
    };
    let kind = engine_kind(group, plural);
    let kind_name = text_at(object, &["spec", "names", "kind"]).unwrap_or(plural);
    context
        .rows
        .iter()
        .filter(|row| row.key.kind == kind)
        .take(MAX_CRD_OBJECTS)
        .map(|row| RelatedObject {
            relation: RelationKind::Related,
            label: Some(keys::CRD_OBJECT.to_string()),
            kind_name: kd_api::text::display_safe(kind_name).into_owned(),
            namespace: row.key.namespace.clone(),
            name: row.key.name.clone(),
            key: Some(row.key.clone()),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn memory_and_cpu_quantities_are_read_and_shortened() {
        assert_eq!(quantity_bytes("16Gi"), Some(17_179_869_184.0));
        assert_eq!(quantity_bytes("1k"), Some(1000.0));
        assert_eq!(quantity_bytes("2048"), Some(2048.0));
        assert_eq!(quantity_bytes("lots"), None);
        assert_eq!(format_memory("16303428Ki").as_deref(), Some("15.5Gi"));
        assert_eq!(format_memory("16Gi").as_deref(), Some("16Gi"));
        assert_eq!(format_memory("512Mi").as_deref(), Some("512Mi"));
        assert_eq!(format_cpu("3920m").as_deref(), Some("3.92"));
        assert_eq!(format_cpu("4").as_deref(), Some("4"));
        assert_eq!(format_cpu("250m").as_deref(), Some("0.25"));
        assert_eq!(format_cpu("x"), None);
    }

    #[test]
    fn node_roles_come_from_the_labels_like_kubectl() {
        let node = json!({"metadata": {"labels": {
            "node-role.kubernetes.io/control-plane": "",
            "node-role.kubernetes.io/etcd": "true",
            "kubernetes.io/role": "master",
            "kubernetes.io/os": "linux"
        }}});
        assert_eq!(node_roles(&node), "control-plane,etcd,master");
        assert_eq!(node_roles(&json!({"metadata": {}})), "<none>");
    }

    #[test]
    fn node_status_cells_give_a_severity() {
        assert_eq!(node_severity("Ready"), Severity::Healthy);
        assert_eq!(node_severity("Ready,SchedulingDisabled"), Severity::Warning);
        assert_eq!(node_severity("NotReady"), Severity::Failing);
        assert_eq!(
            node_severity("NotReady,SchedulingDisabled"),
            Severity::Failing
        );
        assert_eq!(node_severity("Unknown"), Severity::Failing);
        assert_eq!(node_severity(""), Severity::Unknown);
    }
}
