//! The "Réseau" group of the generic browser: Services, Endpoints, EndpointSlices, Ingresses, IngressClasses and NetworkPolicies.
//!
//! The kinds below decide the sidebar section of the discovered kinds and are the kind
//! list of a cluster whose discovery failed. The hooks (see [`super::KindEnricher`]):
//!
//! | Kind | Severity (cells) | Résumé | Relations |
//! |---|---|---|---|
//! | Service | `LoadBalancer` without address: warning | type, IPs, ports (also as [`super::KindEnricher::ports`]), selector | selected Pods (ready or not), EndpointSlices |
//! | Endpoints | (none: the server columns) | – | (owners only) |
//! | EndpointSlice | no endpoint (`<unset>`): warning | ready and not ready endpoints, ports | its Service, its endpoint Pods |
//! | Ingress | no address: warning | class, rules, TLS, address | backend Services, TLS Secrets (names only), class |
//! | IngressClass | healthy | controller, parameters | (owners only) |
//! | NetworkPolicy | healthy | Pod selector, policy types, rule counts | selected Pods |
//!
//! Selected Pods come from the Pods of the engine state, matched on their labels.
//! Values are Kubernetes words and numbers, never translated; labels are catalog keys
//! (`kinds.field.…`, `kinds.relation.…`).

use std::collections::BTreeSet;

use kd_api::detail::PortView;
use kd_api::port_forward::MAX_PORTS;
use kd_api::resources::{KindCategory, RelatedObject, RelationKind, ResourceKind, SummaryField};
use kd_api::rows::Severity;
use kd_api::view::ListView;
use kd_api::{Kind, ObjectKey};
use serde_json::Value;

use super::{
    KindEnricher, KindRef, RelationContext, RowCells, engine_kind, field, port_view, text_at,
    value_at,
};
use crate::model::Pod;

/// Most lines of one kind (ports, rules, TLS entries) in a summary.
const MAX_LINES: usize = 20;

/// Most Pods a Service, an EndpointSlice or a NetworkPolicy lists in "Relations".
pub const MAX_SELECTED_PODS: usize = 100;

/// The label that ties an EndpointSlice to its Service.
pub const SERVICE_NAME_LABEL: &str = "kubernetes.io/service-name";

/// Catalog keys of the summary fields and relations of the group.
pub mod keys {
    /// Service `spec.type`.
    pub const SERVICE_TYPE: &str = "kinds.field.service_type";
    /// Service cluster IPs.
    pub const CLUSTER_IP: &str = "kinds.field.cluster_ip";
    /// Service `spec.externalName`.
    pub const EXTERNAL_NAME: &str = "kinds.field.external_name";
    /// Service `spec.externalIPs`.
    pub const EXTERNAL_IPS: &str = "kinds.field.external_ips";
    /// Service `status.loadBalancer.ingress`.
    pub const LOAD_BALANCER: &str = "kinds.field.load_balancer";
    /// One Service port.
    pub const SERVICE_PORT: &str = "kinds.field.service_port";
    /// Service `spec.selector`.
    pub const SERVICE_SELECTOR: &str = "kinds.field.service_selector";
    /// Service `spec.sessionAffinity`.
    pub const SESSION_AFFINITY: &str = "kinds.field.session_affinity";
    /// Service `spec.externalTrafficPolicy`.
    pub const TRAFFIC_POLICY: &str = "kinds.field.traffic_policy";
    /// EndpointSlice `addressType`.
    pub const ADDRESS_TYPE: &str = "kinds.field.address_type";
    /// EndpointSlice Service (label).
    pub const ENDPOINT_SERVICE: &str = "kinds.field.endpoint_service";
    /// EndpointSlice ready endpoints.
    pub const ENDPOINTS_READY: &str = "kinds.field.endpoints_ready";
    /// EndpointSlice endpoints not ready.
    pub const ENDPOINTS_NOT_READY: &str = "kinds.field.endpoints_not_ready";
    /// One EndpointSlice port.
    pub const ENDPOINT_PORT: &str = "kinds.field.endpoint_port";
    /// Ingress `spec.ingressClassName`.
    pub const INGRESS_CLASS: &str = "kinds.field.ingress_class";
    /// One Ingress path: host and path to backend.
    pub const INGRESS_RULE: &str = "kinds.field.ingress_rule";
    /// Ingress `spec.defaultBackend`.
    pub const INGRESS_DEFAULT_BACKEND: &str = "kinds.field.ingress_default_backend";
    /// One Ingress TLS entry: hosts to Secret name.
    pub const INGRESS_TLS: &str = "kinds.field.ingress_tls";
    /// Ingress `status.loadBalancer.ingress`.
    pub const INGRESS_ADDRESS: &str = "kinds.field.ingress_address";
    /// IngressClass `spec.controller`.
    pub const INGRESS_CONTROLLER: &str = "kinds.field.ingress_controller";
    /// IngressClass `spec.parameters`.
    pub const INGRESS_PARAMETERS: &str = "kinds.field.ingress_parameters";
    /// NetworkPolicy `spec.podSelector`.
    pub const POLICY_POD_SELECTOR: &str = "kinds.field.policy_pod_selector";
    /// NetworkPolicy `spec.policyTypes`.
    pub const POLICY_TYPES: &str = "kinds.field.policy_types";
    /// NetworkPolicy ingress rule count.
    pub const POLICY_INGRESS_RULES: &str = "kinds.field.policy_ingress_rules";
    /// NetworkPolicy egress rule count.
    pub const POLICY_EGRESS_RULES: &str = "kinds.field.policy_egress_rules";

    /// A Pod a Service selects, ready.
    pub const SELECTED_POD_READY: &str = "kinds.relation.selected_pod_ready";
    /// A Pod a Service selects, not ready.
    pub const SELECTED_POD_NOT_READY: &str = "kinds.relation.selected_pod_not_ready";
    /// An EndpointSlice of a Service.
    pub const ENDPOINT_SLICE: &str = "kinds.relation.endpoint_slice";
    /// The Pod of a ready endpoint.
    pub const ENDPOINT_READY: &str = "kinds.relation.endpoint_ready";
    /// The Pod of an endpoint not ready.
    pub const ENDPOINT_NOT_READY: &str = "kinds.relation.endpoint_not_ready";
    /// The Service of an EndpointSlice.
    pub const SLICE_SERVICE: &str = "kinds.relation.slice_service";
    /// A backend Service of an Ingress.
    pub const INGRESS_BACKEND: &str = "kinds.relation.ingress_backend";
    /// A TLS Secret of an Ingress (name only).
    pub const TLS_SECRET: &str = "kinds.relation.tls_secret";
    /// The IngressClass of an Ingress.
    pub const INGRESS_CLASS_OF: &str = "kinds.relation.ingress_class";
    /// A Pod a NetworkPolicy selects.
    pub const POLICY_POD: &str = "kinds.relation.policy_pod";
}

/// The kinds of the group, in sidebar order.
const KINDS: &[KindRef] = &[
    KindRef::namespaced("", "v1", "services", "Service"),
    KindRef::namespaced("", "v1", "endpoints", "Endpoints"),
    KindRef::namespaced("discovery.k8s.io", "v1", "endpointslices", "EndpointSlice"),
    KindRef::namespaced("networking.k8s.io", "v1", "ingresses", "Ingress"),
    KindRef::cluster("networking.k8s.io", "v1", "ingressclasses", "IngressClass"),
    KindRef::namespaced(
        "networking.k8s.io",
        "v1",
        "networkpolicies",
        "NetworkPolicy",
    ),
];

/// The hooks of the "Réseau" group.
#[derive(Debug, Clone, Copy, Default)]
pub struct NetworkKinds;

impl KindEnricher for NetworkKinds {
    fn views(&self, kind: &ResourceKind) -> &'static [ListView] {
        match kind.plural.as_str() {
            "services" | "endpointslices" | "ingresses" => super::WARNING,
            _ => &[],
        }
    }

    fn category(&self) -> KindCategory {
        KindCategory::Network
    }

    fn kinds(&self) -> &'static [KindRef] {
        KINDS
    }

    fn severity(&self, kind: &ResourceKind, row: RowCells<'_>) -> Severity {
        match kind.plural.as_str() {
            "services" => service_severity(row),
            "endpointslices" => match row.cell("Endpoints") {
                None => Severity::Unknown,
                Some(_) => match row.text("Endpoints").map(str::trim) {
                    Some(text) if !text.is_empty() && text != "<unset>" => Severity::Healthy,
                    _ => Severity::Warning,
                },
            },
            "ingresses" => match row.cell("Address") {
                None => Severity::Unknown,
                Some(_) => match row.text("Address").map(str::trim) {
                    Some(text) if !text.is_empty() && text != "<pending>" => Severity::Healthy,
                    _ => Severity::Warning,
                },
            },
            "ingressclasses" | "networkpolicies" => Severity::Healthy,
            _ => Severity::Unknown,
        }
    }

    fn summary_fields(&self, kind: &ResourceKind, object: &Value) -> Vec<SummaryField> {
        match kind.plural.as_str() {
            "services" => service_fields(object),
            "endpointslices" => endpoint_slice_fields(object),
            "ingresses" => ingress_fields(object),
            "ingressclasses" => ingress_class_fields(object),
            "networkpolicies" => network_policy_fields(object),
            _ => Vec::new(),
        }
    }

    fn ports(&self, kind: &ResourceKind, object: &Value) -> Vec<PortView> {
        match kind.plural.as_str() {
            "services" => service_ports(object),
            _ => Vec::new(),
        }
    }

    fn relations(
        &self,
        kind: &ResourceKind,
        object: &Value,
        context: &RelationContext<'_>,
    ) -> Vec<RelatedObject> {
        match kind.plural.as_str() {
            "services" => service_relations(object, context),
            "endpointslices" => endpoint_slice_relations(object, context),
            "ingresses" => ingress_relations(object, context),
            "networkpolicies" => network_policy_relations(object, context),
            _ => Vec::new(),
        }
    }

    fn preferred_columns(&self, kind: &ResourceKind) -> Option<&'static [&'static str]> {
        match kind.plural.as_str() {
            "services" => Some(&[
                "Name",
                "Type",
                "Cluster-IP",
                "External-IP",
                "Port(s)",
                "Selector",
                "Age",
            ]),
            _ => None,
        }
    }
}

// ------------------------------------------------------------------ selectors

/// One `matchExpressions` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Requirement {
    In(String, Vec<String>),
    NotIn(String, Vec<String>),
    Exists(String),
    DoesNotExist(String),
}

/// A label selector: a Service `spec.selector` (a map) or a `LabelSelector`
/// (`matchLabels` and `matchExpressions`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Selector {
    labels: Vec<(String, String)>,
    expressions: Vec<Requirement>,
    /// An operator this code does not know: the selector matches nothing.
    unknown: bool,
}

impl Selector {
    /// A Service selector: a map of labels.
    pub fn from_map(value: Option<&Value>) -> Selector {
        Selector {
            labels: string_pairs(value),
            ..Selector::default()
        }
    }

    /// A `LabelSelector` (`matchLabels`, `matchExpressions`).
    pub fn from_label_selector(value: Option<&Value>) -> Selector {
        let mut selector = Selector {
            labels: string_pairs(value.and_then(|value| value.get("matchLabels"))),
            ..Selector::default()
        };
        let expressions = value
            .and_then(|value| value.get("matchExpressions"))
            .and_then(Value::as_array);
        for expression in expressions.into_iter().flatten() {
            let key = text_at(expression, &["key"])
                .unwrap_or_default()
                .to_string();
            let values: Vec<String> = expression
                .get("values")
                .and_then(Value::as_array)
                .map(|values| {
                    values
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let requirement = match text_at(expression, &["operator"]) {
                Some("In") => Requirement::In(key, values),
                Some("NotIn") => Requirement::NotIn(key, values),
                Some("Exists") => Requirement::Exists(key),
                Some("DoesNotExist") => Requirement::DoesNotExist(key),
                _ => {
                    selector.unknown = true;
                    continue;
                }
            };
            selector.expressions.push(requirement);
        }
        selector
    }

    /// Whether the selector has no term (a `LabelSelector` `{}` selects everything, an
    /// empty Service selector selects nothing).
    pub fn is_empty(&self) -> bool {
        self.labels.is_empty() && self.expressions.is_empty() && !self.unknown
    }

    /// Whether labels (read by key) match every term.
    pub fn matches<'a>(&self, label: impl Fn(&str) -> Option<&'a str>) -> bool {
        if self.unknown {
            return false;
        }
        let labels_match = self
            .labels
            .iter()
            .all(|(key, value)| label(key) == Some(value.as_str()));
        labels_match
            && self
                .expressions
                .iter()
                .all(|requirement| match requirement {
                    Requirement::In(key, values) => {
                        label(key).is_some_and(|found| values.iter().any(|value| value == found))
                    }
                    Requirement::NotIn(key, values) => {
                        label(key).is_none_or(|found| values.iter().all(|value| value != found))
                    }
                    Requirement::Exists(key) => label(key).is_some(),
                    Requirement::DoesNotExist(key) => label(key).is_none(),
                })
    }

    /// Whether a Pod matches.
    pub fn matches_pod(&self, pod: &Pod) -> bool {
        self.matches(|key| pod.meta.labels.get(key).map(|value| value.as_str()))
    }

    /// Each term by itself, with the label it reads: all of them match when the selector
    /// does. An operator this code does not know has no label.
    pub fn terms(&self) -> Vec<(&str, Selector)> {
        let labels = self.labels.iter().map(|(key, value)| {
            let term = Selector {
                labels: vec![(key.clone(), value.clone())],
                ..Selector::default()
            };
            (key.as_str(), term)
        });
        let expressions = self.expressions.iter().map(|requirement| {
            let key = match requirement {
                Requirement::In(key, _)
                | Requirement::NotIn(key, _)
                | Requirement::Exists(key)
                | Requirement::DoesNotExist(key) => key.as_str(),
            };
            let term = Selector {
                expressions: vec![requirement.clone()],
                ..Selector::default()
            };
            (key, term)
        });
        let unknown = self.unknown.then(|| {
            let term = Selector {
                unknown: true,
                ..Selector::default()
            };
            ("", term)
        });
        labels.chain(expressions).chain(unknown).collect()
    }

    /// The one value it asks of the label `key`, when it asks for nothing else.
    pub fn only_value(&self, key: &str) -> Option<&str> {
        if self.unknown {
            return None;
        }
        match (self.labels.as_slice(), self.expressions.as_slice()) {
            ([(label, value)], []) if label == key => Some(value),
            ([], [Requirement::In(label, values)]) if label == key => match values.as_slice() {
                [value] => Some(value),
                _ => None,
            },
            _ => None,
        }
    }

    /// The selector as `kubectl` writes it (`app=web, tier in (a,b), !legacy`); `{}`
    /// when it has no term.
    pub fn display(&self) -> String {
        let mut parts: Vec<String> = self
            .labels
            .iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect();
        for requirement in &self.expressions {
            parts.push(match requirement {
                Requirement::In(key, values) => format!("{key} in ({})", values.join(",")),
                Requirement::NotIn(key, values) => format!("{key} notin ({})", values.join(",")),
                Requirement::Exists(key) => key.clone(),
                Requirement::DoesNotExist(key) => format!("!{key}"),
            });
        }
        if self.unknown {
            parts.push("?".to_string());
        }
        if parts.is_empty() {
            "{}".to_string()
        } else {
            parts.join(", ")
        }
    }
}

/// The string pairs of a JSON map, sorted by key.
fn string_pairs(value: Option<&Value>) -> Vec<(String, String)> {
    let mut pairs: Vec<(String, String)> = value
        .and_then(Value::as_object)
        .map(|map| {
            map.iter()
                .filter_map(|(key, value)| Some((key.clone(), value.as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_default();
    pairs.sort();
    pairs
}

/// The Pods of a namespace that a selector matches, at most [`MAX_SELECTED_PODS`],
/// as related objects labelled by readiness (`ready`, `not_ready`), or with one label.
fn selected_pods(
    context: &RelationContext<'_>,
    namespace: &str,
    selector: &Selector,
    ready_label: &str,
    not_ready_label: &str,
) -> Vec<RelatedObject> {
    context
        .state
        .pods
        .iter()
        .filter(|(key, _)| key.namespace.as_deref() == Some(namespace))
        .filter(|(_, pod)| selector.matches_pod(pod))
        .take(MAX_SELECTED_PODS)
        .map(|(key, pod)| {
            let label = if pod.is_ready() {
                ready_label
            } else {
                not_ready_label
            };
            context.pod(key, label)
        })
        .collect()
}

// ------------------------------------------------------------------ helpers

fn namespace_of(object: &Value) -> Option<&str> {
    text_at(object, &["metadata", "namespace"])
}

fn name_of(object: &Value) -> &str {
    text_at(object, &["metadata", "name"]).unwrap_or_default()
}

fn array_at<'a>(object: &'a Value, path: &[&str]) -> &'a [Value] {
    value_at(object, path)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// The texts of a JSON array of strings, joined with `, `.
fn joined_texts(values: &[Value]) -> String {
    values
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join(", ")
}

/// A JSON scalar as text (`8080`, `http`).
fn scalar_text(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

/// `status.loadBalancer.ingress`: IPs and host names, joined.
fn load_balancer_addresses(object: &Value) -> String {
    array_at(object, &["status", "loadBalancer", "ingress"])
        .iter()
        .filter_map(|entry| text_at(entry, &["ip"]).or_else(|| text_at(entry, &["hostname"])))
        .collect::<Vec<_>>()
        .join(", ")
}

/// A related object of a known kind (its key when the kind is discovered).
fn related(
    context: &RelationContext<'_>,
    kind_name: &str,
    namespace: Option<&str>,
    name: &str,
    label: &str,
) -> RelatedObject {
    RelatedObject {
        relation: RelationKind::Related,
        label: Some(label.to_string()),
        kind_name: kind_name.to_string(),
        namespace: namespace.map(str::to_string),
        name: name.to_string(),
        key: context.key_of(kind_name, namespace, name),
    }
}

/// Whether `object` already lists an owner of this kind and name (the generic owner
/// chain shows it).
fn has_owner(object: &Value, kind_name: &str, name: &str) -> bool {
    array_at(object, &["metadata", "ownerReferences"])
        .iter()
        .any(|owner| {
            text_at(owner, &["kind"]) == Some(kind_name) && text_at(owner, &["name"]) == Some(name)
        })
}

// ------------------------------------------------------------------ Services

fn service_severity(row: RowCells<'_>) -> Severity {
    let Some(service_type) = row.text("Type") else {
        return Severity::Unknown;
    };
    if service_type == "LoadBalancer" {
        let external = row.text("External-IP").map(str::trim).unwrap_or_default();
        if external.is_empty() || external.contains("<pending>") {
            return Severity::Warning;
        }
    }
    Severity::Healthy
}

/// One Service port: `http 80→8080/TCP nodePort 30080`.
fn service_port_text(port: &Value) -> String {
    let mut text = String::new();
    if let Some(name) = text_at(port, &["name"]) {
        text.push_str(name);
        text.push(' ');
    }
    let number = scalar_text(port.get("port")).unwrap_or_default();
    text.push_str(&number);
    if let Some(target) = scalar_text(port.get("targetPort"))
        && target != number
    {
        text.push('→');
        text.push_str(&target);
    }
    text.push('/');
    text.push_str(text_at(port, &["protocol"]).unwrap_or("TCP"));
    if let Some(node_port) = scalar_text(port.get("nodePort")) {
        text.push_str(" nodePort ");
        text.push_str(&node_port);
    }
    text
}

/// The `spec.ports` of a Service, in spec order, at most [`MAX_PORTS`]; an entry
/// without a valid `port` is left out. A forward of the Service asks for `port` (kubectl
/// then reaches the `targetPort` of one of its Pods).
fn service_ports(object: &Value) -> Vec<PortView> {
    array_at(object, &["spec", "ports"])
        .iter()
        .filter_map(|entry| port_view(entry, "port", None))
        .take(MAX_PORTS)
        .collect()
}

fn service_fields(object: &Value) -> Vec<SummaryField> {
    let service_type = text_at(object, &["spec", "type"]).unwrap_or("ClusterIP");
    let mut fields = vec![field(keys::SERVICE_TYPE, service_type)];
    let cluster_ips = joined_texts(array_at(object, &["spec", "clusterIPs"]));
    let cluster_ip = if cluster_ips.is_empty() {
        text_at(object, &["spec", "clusterIP"])
            .unwrap_or_default()
            .to_string()
    } else {
        cluster_ips
    };
    if !cluster_ip.is_empty() {
        fields.push(field(keys::CLUSTER_IP, cluster_ip));
    }
    if let Some(name) = text_at(object, &["spec", "externalName"]) {
        fields.push(field(keys::EXTERNAL_NAME, name));
    }
    let external_ips = joined_texts(array_at(object, &["spec", "externalIPs"]));
    if !external_ips.is_empty() {
        fields.push(field(keys::EXTERNAL_IPS, external_ips));
    }
    let addresses = load_balancer_addresses(object);
    if !addresses.is_empty() {
        fields.push(field(keys::LOAD_BALANCER, addresses));
    } else if service_type == "LoadBalancer" {
        fields.push(field(keys::LOAD_BALANCER, "<pending>"));
    }
    for port in array_at(object, &["spec", "ports"]).iter().take(MAX_LINES) {
        fields.push(field(keys::SERVICE_PORT, service_port_text(port)));
    }
    let selector = Selector::from_map(value_at(object, &["spec", "selector"]));
    if !selector.is_empty() {
        fields.push(field(keys::SERVICE_SELECTOR, selector.display()));
    }
    if let Some(affinity) = text_at(object, &["spec", "sessionAffinity"])
        && affinity != "None"
    {
        fields.push(field(keys::SESSION_AFFINITY, affinity));
    }
    if let Some(policy) = text_at(object, &["spec", "externalTrafficPolicy"]) {
        fields.push(field(keys::TRAFFIC_POLICY, policy));
    }
    fields
}

fn service_relations(object: &Value, context: &RelationContext<'_>) -> Vec<RelatedObject> {
    let Some(namespace) = namespace_of(object) else {
        return Vec::new();
    };
    let name = name_of(object);
    let mut relations = Vec::new();
    let selector = Selector::from_map(value_at(object, &["spec", "selector"]));
    // A Service without selector has no Pods of its own (its endpoints are managed by
    // hand).
    if !selector.is_empty() {
        relations.extend(selected_pods(
            context,
            namespace,
            &selector,
            keys::SELECTED_POD_READY,
            keys::SELECTED_POD_NOT_READY,
        ));
    }
    let uid = text_at(object, &["metadata", "uid"]);
    let slice_kind = engine_kind("discovery.k8s.io", "endpointslices");
    for row in context.rows {
        let is_slice = row.key.kind == slice_kind
            && row.key.namespace.as_deref() == Some(namespace)
            && row
                .labels
                .iter()
                .any(|(key, value)| key == SERVICE_NAME_LABEL && value == name);
        // A slice owned by this Service is already listed as a child.
        let owned = row
            .owners
            .iter()
            .any(|owner| uid.is_some_and(|uid| owner.uid == uid));
        if is_slice && !owned {
            relations.push(RelatedObject {
                relation: RelationKind::Related,
                label: Some(keys::ENDPOINT_SLICE.to_string()),
                kind_name: "EndpointSlice".to_string(),
                namespace: row.key.namespace.clone(),
                name: row.key.name.clone(),
                key: Some(row.key.clone()),
            });
        }
    }
    relations
}

// ------------------------------------------------------------------ EndpointSlices

/// Whether an endpoint is ready: `conditions.ready`, unknown counts as ready (as the
/// API documents it).
fn endpoint_ready(endpoint: &Value) -> bool {
    value_at(endpoint, &["conditions", "ready"])
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

fn endpoint_slice_fields(object: &Value) -> Vec<SummaryField> {
    let mut fields = Vec::new();
    if let Some(address_type) = text_at(object, &["addressType"]) {
        fields.push(field(keys::ADDRESS_TYPE, address_type));
    }
    if let Some(service) = text_at(object, &["metadata", "labels", SERVICE_NAME_LABEL]) {
        fields.push(field(keys::ENDPOINT_SERVICE, service));
    }
    let endpoints = array_at(object, &["endpoints"]);
    let ready = endpoints
        .iter()
        .filter(|endpoint| endpoint_ready(endpoint))
        .count();
    fields.push(field(keys::ENDPOINTS_READY, ready.to_string()));
    fields.push(field(
        keys::ENDPOINTS_NOT_READY,
        (endpoints.len() - ready).to_string(),
    ));
    for port in array_at(object, &["ports"]).iter().take(MAX_LINES) {
        let mut text = String::new();
        if let Some(name) = text_at(port, &["name"])
            && !name.is_empty()
        {
            text.push_str(name);
            text.push(' ');
        }
        text.push_str(&scalar_text(port.get("port")).unwrap_or_else(|| "*".to_string()));
        text.push('/');
        text.push_str(text_at(port, &["protocol"]).unwrap_or("TCP"));
        fields.push(field(keys::ENDPOINT_PORT, text));
    }
    fields
}

fn endpoint_slice_relations(object: &Value, context: &RelationContext<'_>) -> Vec<RelatedObject> {
    let namespace = namespace_of(object);
    let mut relations = Vec::new();
    if let Some(service) = text_at(object, &["metadata", "labels", SERVICE_NAME_LABEL])
        && !has_owner(object, "Service", service)
    {
        relations.push(related(
            context,
            "Service",
            namespace,
            service,
            keys::SLICE_SERVICE,
        ));
    }
    let mut seen = BTreeSet::new();
    for endpoint in array_at(object, &["endpoints"]) {
        if relations.len() > MAX_SELECTED_PODS {
            break;
        }
        let Some(target) = endpoint.get("targetRef") else {
            continue;
        };
        if text_at(target, &["kind"]) != Some("Pod") {
            continue;
        }
        let Some(name) = text_at(target, &["name"]) else {
            continue;
        };
        let pod_namespace = text_at(target, &["namespace"]).or(namespace);
        let Some(pod_namespace) = pod_namespace else {
            continue;
        };
        if !seen.insert(name.to_string()) {
            continue;
        }
        let key = ObjectKey::namespaced(Kind::Pod, pod_namespace, name);
        let label = if endpoint_ready(endpoint) {
            keys::ENDPOINT_READY
        } else {
            keys::ENDPOINT_NOT_READY
        };
        relations.push(context.pod(&key, label));
    }
    relations
}

// ------------------------------------------------------------------ Ingresses

/// A backend: `service:port` or `Kind/name` for a resource backend.
fn backend_text(backend: &Value) -> Option<String> {
    if let Some(service) = backend.get("service") {
        let name = text_at(service, &["name"])?;
        let port = scalar_text(value_at(service, &["port", "number"]))
            .or_else(|| scalar_text(value_at(service, &["port", "name"])));
        return Some(match port {
            Some(port) => format!("{name}:{port}"),
            None => name.to_string(),
        });
    }
    let resource = backend.get("resource")?;
    Some(format!(
        "{}/{}",
        text_at(resource, &["kind"]).unwrap_or("?"),
        text_at(resource, &["name"]).unwrap_or("?")
    ))
}

/// Every backend Service name of an Ingress (default backend and paths), in order and
/// once each.
fn backend_services(object: &Value) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut push = |backend: Option<&Value>| {
        if let Some(name) = backend.and_then(|backend| text_at(backend, &["service", "name"]))
            && !names.iter().any(|known| known == name)
        {
            names.push(name.to_string());
        }
    };
    push(value_at(object, &["spec", "defaultBackend"]));
    for rule in array_at(object, &["spec", "rules"]) {
        for path in array_at(rule, &["http", "paths"]) {
            push(path.get("backend"));
        }
    }
    names
}

fn ingress_fields(object: &Value) -> Vec<SummaryField> {
    let mut fields = Vec::new();
    if let Some(class) = text_at(object, &["spec", "ingressClassName"]) {
        fields.push(field(keys::INGRESS_CLASS, class));
    }
    let mut lines = 0;
    for rule in array_at(object, &["spec", "rules"]) {
        let host = text_at(rule, &["host"]).unwrap_or("*");
        for path in array_at(rule, &["http", "paths"]) {
            if lines >= MAX_LINES {
                break;
            }
            lines += 1;
            let path_text = text_at(path, &["path"]).unwrap_or("/");
            let backend = path
                .get("backend")
                .and_then(backend_text)
                .unwrap_or_else(|| "?".to_string());
            fields.push(field(
                keys::INGRESS_RULE,
                format!("{host}{path_text} → {backend}"),
            ));
        }
    }
    if let Some(backend) = value_at(object, &["spec", "defaultBackend"]).and_then(backend_text) {
        fields.push(field(keys::INGRESS_DEFAULT_BACKEND, backend));
    }
    for tls in array_at(object, &["spec", "tls"]).iter().take(MAX_LINES) {
        let hosts = joined_texts(array_at(tls, &["hosts"]));
        let hosts = if hosts.is_empty() {
            "*".to_string()
        } else {
            hosts
        };
        let secret = text_at(tls, &["secretName"]).unwrap_or("?");
        fields.push(field(keys::INGRESS_TLS, format!("{hosts} → {secret}")));
    }
    let addresses = load_balancer_addresses(object);
    if !addresses.is_empty() {
        fields.push(field(keys::INGRESS_ADDRESS, addresses));
    }
    fields
}

fn ingress_relations(object: &Value, context: &RelationContext<'_>) -> Vec<RelatedObject> {
    let namespace = namespace_of(object);
    let mut relations: Vec<RelatedObject> = backend_services(object)
        .iter()
        .map(|service| {
            related(
                context,
                "Service",
                namespace,
                service,
                keys::INGRESS_BACKEND,
            )
        })
        .collect();
    // TLS Secrets: by name only; their detail stays metadata-only.
    let mut secrets: Vec<&str> = Vec::new();
    for tls in array_at(object, &["spec", "tls"]) {
        if let Some(secret) = text_at(tls, &["secretName"])
            && !secrets.contains(&secret)
        {
            secrets.push(secret);
        }
    }
    for secret in secrets {
        relations.push(related(
            context,
            "Secret",
            namespace,
            secret,
            keys::TLS_SECRET,
        ));
    }
    if let Some(class) = text_at(object, &["spec", "ingressClassName"]) {
        relations.push(related(
            context,
            "IngressClass",
            None,
            class,
            keys::INGRESS_CLASS_OF,
        ));
    }
    relations
}

// ------------------------------------------------------------------ IngressClasses

fn ingress_class_fields(object: &Value) -> Vec<SummaryField> {
    let mut fields = Vec::new();
    if let Some(controller) = text_at(object, &["spec", "controller"]) {
        fields.push(field(keys::INGRESS_CONTROLLER, controller));
    }
    if let Some(parameters) = value_at(object, &["spec", "parameters"]) {
        let kind = text_at(parameters, &["kind"]).unwrap_or("?");
        let name = text_at(parameters, &["name"]).unwrap_or("?");
        fields.push(field(keys::INGRESS_PARAMETERS, format!("{kind}/{name}")));
    }
    fields
}

// ------------------------------------------------------------------ NetworkPolicies

/// `spec.policyTypes`, or the default of the API: `Ingress`, plus `Egress` when the
/// policy has egress rules.
fn policy_types(object: &Value) -> Vec<String> {
    let listed: Vec<String> = array_at(object, &["spec", "policyTypes"])
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    if !listed.is_empty() {
        return listed;
    }
    let mut types = vec!["Ingress".to_string()];
    if value_at(object, &["spec", "egress"]).is_some() {
        types.push("Egress".to_string());
    }
    types
}

fn network_policy_fields(object: &Value) -> Vec<SummaryField> {
    let selector = Selector::from_label_selector(value_at(object, &["spec", "podSelector"]));
    let types = policy_types(object);
    let mut fields = vec![
        field(keys::POLICY_POD_SELECTOR, selector.display()),
        field(keys::POLICY_TYPES, types.join(", ")),
    ];
    if types.iter().any(|kind| kind == "Ingress") {
        fields.push(field(
            keys::POLICY_INGRESS_RULES,
            array_at(object, &["spec", "ingress"]).len().to_string(),
        ));
    }
    if types.iter().any(|kind| kind == "Egress") {
        fields.push(field(
            keys::POLICY_EGRESS_RULES,
            array_at(object, &["spec", "egress"]).len().to_string(),
        ));
    }
    fields
}

fn network_policy_relations(object: &Value, context: &RelationContext<'_>) -> Vec<RelatedObject> {
    let Some(namespace) = namespace_of(object) else {
        return Vec::new();
    };
    // `{}` selects every Pod of the namespace.
    let selector = Selector::from_label_selector(value_at(object, &["spec", "podSelector"]));
    selected_pods(
        context,
        namespace,
        &selector,
        keys::POLICY_POD,
        keys::POLICY_POD,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn labels<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<&'a str> {
        move |key| {
            pairs
                .iter()
                .find(|(candidate, _)| *candidate == key)
                .map(|(_, value)| *value)
        }
    }

    #[test]
    fn label_selectors_read_labels_and_expressions() {
        let selector = Selector::from_label_selector(Some(&json!({
            "matchLabels": {"app": "web"},
            "matchExpressions": [
                {"key": "tier", "operator": "In", "values": ["front", "edge"]},
                {"key": "legacy", "operator": "DoesNotExist"},
            ]
        })));
        assert!(selector.matches(labels(&[("app", "web"), ("tier", "edge")])));
        assert!(!selector.matches(labels(&[("app", "web"), ("tier", "back")])));
        assert!(!selector.matches(labels(&[
            ("app", "web"),
            ("tier", "front"),
            ("legacy", "1")
        ])));
        assert_eq!(selector.display(), "app=web, tier in (front,edge), !legacy");

        let all = Selector::from_label_selector(Some(&json!({})));
        assert!(all.is_empty());
        assert!(all.matches(labels(&[("anything", "x")])));
        assert_eq!(all.display(), "{}");

        let odd = Selector::from_label_selector(Some(&json!({
            "matchExpressions": [{"key": "a", "operator": "Gt", "values": ["1"]}]
        })));
        assert!(!odd.matches(labels(&[("a", "2")])));
    }

    #[test]
    fn the_terms_of_a_selector_one_by_one() {
        let selector = Selector::from_label_selector(Some(&json!({
            "matchLabels": {"app": "web"},
            "matchExpressions": [
                {"key": "tier", "operator": "In", "values": ["front"]},
                {"key": "x", "operator": "Gt", "values": ["1"]},
            ]
        })));
        let terms: Vec<(&str, String, bool)> = selector
            .terms()
            .into_iter()
            .map(|(key, term)| {
                let fits = term.matches(labels(&[("app", "web"), ("tier", "back"), ("x", "2")]));
                (key, term.display(), fits)
            })
            .collect();
        assert_eq!(
            terms,
            [
                ("app", "app=web".to_string(), true),
                ("tier", "tier in (front)".to_string(), false),
                ("", "?".to_string(), false),
            ],
        );

        let one = |selector: Value| {
            let selector = Selector::from_label_selector(Some(&selector));
            selector.only_value("app").map(str::to_string)
        };
        let web = Some("web".to_string());
        assert_eq!(one(json!({"matchLabels": {"app": "web"}})), web);
        let within = |values: &[&str]| json!({"matchExpressions": [{"key": "app", "operator": "In", "values": values}]});
        assert_eq!(one(within(&["web"])), web);
        assert_eq!(one(within(&["web", "api"])), None);
        assert_eq!(
            one(json!({"matchLabels": {"app": "web", "tier": "x"}})),
            None
        );
        assert_eq!(one(json!({"matchLabels": {"tier": "web"}})), None);
        assert_eq!(one(json!({})), None);
    }

    #[test]
    fn service_ports_read_like_kubectl() {
        let port = json!({"name": "http", "port": 80, "targetPort": 8080, "protocol": "TCP", "nodePort": 30080});
        assert_eq!(service_port_text(&port), "http 80→8080/TCP nodePort 30080");
        assert_eq!(
            service_port_text(&json!({"port": 53, "targetPort": 53, "protocol": "UDP"})),
            "53/UDP"
        );
    }
}
