//! The policies of Cilium, read into the same form as a NetworkPolicy. Pure.
//!
//! They look alike and mean other things:
//! - an empty rule (`ingress: [{}]`) lets nobody through, where a NetworkPolicy lets
//!   everybody through;
//! - a refusal (`ingressDeny`, `egressDeny`) wins over every rule that opens, those of the
//!   NetworkPolicies too;
//! - a rule only closes the directions it has rules for, and `enableDefaultDeny` changes that;
//! - the labels of the namespace are written among the labels of the Pod.

use kd_api::talk::{TalkProtocol, cilium_cluster_policies, cilium_policies};
use kd_api::{Kind, ObjectKey};
use serde_json::{Map, Value};

use super::policy::{
    Block, Cidr, NAMESPACE_NAME, Peer, Policy, PortRef, PortRule, Rule, Section, clean,
};
use super::ports::range_text;
use crate::kinds::Selector;

/// The label that holds the namespace of a Pod.
const POD_NAMESPACE: &str = "io.kubernetes.pod.namespace";

/// The start of the labels that hold those of its namespace.
const NAMESPACE_LABELS: &str = "io.cilium.k8s.namespace.labels.";

/// The label that holds the ServiceAccount of a Pod.
pub(super) const SERVICE_ACCOUNT: &str = "io.cilium.k8s.policy.serviceaccount";

/// The label that holds the name of the cluster.
pub(super) const CLUSTER: &str = "io.cilium.k8s.policy.cluster";

/// The start of the labels Cilium does not keep, unless it is set to.
const IGNORED: [&str; 14] = [
    "io.kubernetes",
    "kubernetes.io",
    "k8s.io",
    "statefulset.kubernetes.io/pod-name",
    "apps.kubernetes.io/pod-index",
    "batch.kubernetes.io/job-completion-index",
    "batch.kubernetes.io/controller-uid",
    "topology.kubernetes.io",
    "pod-template-generation",
    "pod-template-hash",
    "controller-revision-hash",
    "controller-uid",
    "annotation",
    "etcd_node",
];

/// Whether Cilium leaves the label `key` of a Pod out of what the rules look at.
pub(super) fn is_ignored(key: &str) -> bool {
    key.contains("beta.kubernetes.io") || IGNORED.iter().any(|start| key.starts_with(start))
}

/// What one object holds.
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct Read {
    /// Its rules: `spec`, then each of `specs`.
    pub(super) policies: Vec<Policy>,
    /// Cilium refused it as not valid: it does not count.
    pub(super) invalid: Option<ObjectKey>,
    /// It has rules for the Nodes themselves.
    pub(super) for_nodes: bool,
}

/// Reads a CiliumNetworkPolicy, or a CiliumClusterwideNetworkPolicy when it has no namespace.
pub(super) fn read(object: &Value) -> Read {
    let mut found = Read::default();
    let text = |pointer: &str| object.pointer(pointer).and_then(Value::as_str);
    let Some(name) = text("/metadata/name") else {
        return found;
    };
    let namespace = text("/metadata/namespace").filter(|namespace| !namespace.is_empty());
    let key = match namespace {
        Some(namespace) => {
            ObjectKey::namespaced(Kind::Resource(cilium_policies()), namespace, name)
        }
        None => ObjectKey::cluster(Kind::Resource(cilium_cluster_policies()), name),
    };
    let is_refused = entries(object.pointer("/status/conditions"))
        .iter()
        .any(|condition| {
            condition.get("type").and_then(Value::as_str) == Some("Valid")
                && condition.get("status").and_then(Value::as_str) == Some("False")
        });
    if is_refused {
        found.invalid = Some(key);
        return found;
    }
    let specs = present(object, "spec")
        .into_iter()
        .chain(entries(object.get("specs")));
    for spec in specs {
        if present(spec, "nodeSelector").is_some() {
            found.for_nodes = true;
        }
        let Some(selector) = present(spec, "endpointSelector") else {
            continue;
        };
        let (labels, namespaces) = split(selector);
        found.policies.push(Policy {
            key: key.clone(),
            selects: Peer::Pods {
                labels: Some(labels),
                // One of a namespace never selects a Pod of another.
                namespaces: match namespace {
                    Some(_) => None,
                    None => Some(namespaces.unwrap_or_default()),
                },
            },
            ingress: section(spec, "ingress", &INGRESS, namespace.is_none()),
            egress: section(spec, "egress", &EGRESS, namespace.is_none()),
        });
    }
    found
}

/// The names of the fields of one direction.
struct Fields {
    denies: &'static str,
    endpoints: &'static str,
    cidr: &'static str,
    cidr_set: &'static str,
    entities: &'static str,
    /// Fields that never mean a Pod and that the app does not read.
    elsewhere: [&'static str; 2],
    /// Fields that limit the others.
    requires: &'static str,
}

const INGRESS: Fields = Fields {
    denies: "ingressDeny",
    endpoints: "fromEndpoints",
    cidr: "fromCIDR",
    cidr_set: "fromCIDRSet",
    entities: "fromEntities",
    elsewhere: ["fromNodes", "fromGroups"],
    requires: "fromRequires",
};

const EGRESS: Fields = Fields {
    denies: "egressDeny",
    endpoints: "toEndpoints",
    cidr: "toCIDR",
    cidr_set: "toCIDRSet",
    entities: "toEntities",
    elsewhere: ["toNodes", "toGroups"],
    requires: "toRequires",
};

fn present<'v>(value: &'v Value, field: &str) -> Option<&'v Value> {
    value.get(field).filter(|value| !value.is_null())
}

fn entries(value: Option<&Value>) -> &[Value] {
    let entries = value.and_then(Value::as_array);
    entries.map(Vec::as_slice).unwrap_or_default()
}

fn strings(value: &Value) -> Vec<String> {
    let texts = entries(Some(value)).iter().filter_map(Value::as_str);
    texts.map(clean).collect()
}

fn section(spec: &Value, name: &str, fields: &Fields, cluster: bool) -> Section {
    let allowed = entries(spec.get(name));
    let denied = entries(spec.get(fields.denies));
    let asked = spec
        .get("enableDefaultDeny")
        .and_then(|deny| deny.get(name))
        .and_then(Value::as_bool);
    let mut rules = Vec::new();
    for (list, denies) in [(allowed, false), (denied, true)] {
        for rule in list {
            read_rule(rule, fields, cluster, denies, &mut rules);
        }
    }
    Section {
        isolates: asked.unwrap_or(!allowed.is_empty() || !denied.is_empty()),
        rules,
    }
}

/// Adds what one entry says to `rules`: its ports that let everything through, then those that
/// look into the requests.
fn read_rule(rule: &Value, fields: &Fields, cluster: bool, denies: bool, rules: &mut Vec<Rule>) {
    let ports = present(rule, "toPorts").map(|ports| entries(Some(ports)));
    let icmp = present(rule, "icmps").is_some_and(|icmps| !entries(Some(icmps)).is_empty());
    let limited = ports.is_some_and(|ports| !ports.is_empty()) || icmp;
    let peers = read_peers(rule, fields, cluster, limited);
    let mut add = |ports: Vec<PortRule>, filters: bool| {
        rules.push(Rule {
            peers: peers.clone(),
            ports,
            denies,
            filters,
        });
    };
    if !limited {
        add(Vec::new(), false);
        return;
    }
    let (mut whole, mut filtered) = (Vec::new(), Vec::new());
    for entry in ports.unwrap_or_default() {
        let list = entries(entry.get("ports")).iter().map(read_port);
        if looks_into(entry) {
            filtered.extend(list);
        } else {
            whole.extend(list);
        }
    }
    if icmp {
        whole.push(no_port("ICMP"));
    }
    if whole.is_empty() && filtered.is_empty() {
        // `toPorts` without a port opens nothing.
        whole.push(no_port("-"));
    }
    if !whole.is_empty() {
        add(whole, false);
    }
    if !filtered.is_empty() {
        add(filtered, true);
    }
}

/// Whether an entry of `toPorts` looks into the requests. The rules about the DNS do not
/// count: they are how Cilium learns the names, and nearly always let every name through.
fn looks_into(entry: &Value) -> bool {
    let rules = entry.get("rules").and_then(Value::as_object);
    rules.is_some_and(|rules| {
        rules
            .iter()
            .any(|(kind, rules)| kind != "dns" && !entries(Some(rules)).is_empty())
    })
}

/// Something that is not a port of the three protocols.
fn no_port(text: &str) -> PortRule {
    PortRule {
        protocols: Vec::new(),
        port: PortRef::All,
        text: text.to_string(),
    }
}

fn read_port(entry: &Value) -> PortRule {
    let written = entry.get("protocol").and_then(Value::as_str);
    let any = written.is_none_or(|text| text.is_empty() || text.eq_ignore_ascii_case("ANY"));
    let protocols: Vec<TalkProtocol> = if any {
        TalkProtocol::ALL.to_vec()
    } else {
        written.and_then(TalkProtocol::parse).into_iter().collect()
    };
    let name = if any {
        "ANY".to_string()
    } else {
        clean(written.unwrap_or_default()).to_uppercase()
    };
    // The port is a text here, a number as well as a name.
    let port = entry
        .get("port")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let last = entry.get("endPort").and_then(Value::as_u64);
    let last = last
        .and_then(|port| u16::try_from(port).ok())
        .filter(|port| *port > 0);
    let port = match port.parse::<u16>() {
        // Port 0 is every port of the protocol.
        Ok(0) => PortRef::All,
        Ok(first) => match last {
            Some(last) if last < first => PortRef::Unreadable,
            last => PortRef::Range(first, last.unwrap_or(first)),
        },
        Err(_) if port.is_empty() => PortRef::Unreadable,
        Err(_) => PortRef::Named(clean(&port.to_lowercase())),
    };
    let text = match (&port, protocols.as_slice()) {
        (PortRef::All, _) => name,
        (PortRef::Range(first, last), [one]) => range_text(*first, *last, *one),
        (PortRef::Range(first, last), _) if first == last => format!("{first}/{name}"),
        (PortRef::Range(first, last), _) => format!("{first}-{last}/{name}"),
        (PortRef::Named(port), _) => format!("{port}/{name}"),
        (PortRef::Unreadable, _) => format!("?/{name}"),
    };
    PortRule {
        protocols,
        port,
        text,
    }
}

/// Whom one entry is about. `limited`: it names ports.
fn read_peers(rule: &Value, fields: &Fields, cluster: bool, limited: bool) -> Vec<Peer> {
    if present(rule, fields.requires).is_some_and(|list| !entries(Some(list)).is_empty()) {
        return vec![Peer::Unreadable];
    }
    let mut lists: Vec<Vec<Peer>> = Vec::new();
    if let Some(endpoints) = present(rule, fields.endpoints) {
        let endpoints = entries(Some(endpoints)).iter();
        lists.push(
            endpoints
                .map(|endpoint| read_endpoint(endpoint, cluster))
                .collect(),
        );
    }
    if let Some(ranges) = present(rule, fields.cidr) {
        let ranges = entries(Some(ranges)).iter();
        lists.push(
            ranges
                .map(|range| read_range(range.as_str(), &[]))
                .collect(),
        );
    }
    if let Some(sets) = present(rule, fields.cidr_set) {
        lists.push(entries(Some(sets)).iter().map(read_set).collect());
    }
    if let Some(entities) = present(rule, fields.entities) {
        let names = strings(entities);
        lists.push(if names.is_empty() {
            Vec::new()
        } else {
            vec![Peer::Entities(names)]
        });
    }
    for field in fields.elsewhere {
        if present(rule, field).is_some() {
            lists.push(vec![Peer::Elsewhere(field.to_string())]);
        }
    }
    if let Some(names) = present(rule, "toFQDNs") {
        let names = entries(Some(names)).iter().filter_map(|name| {
            let name = name.get("matchName").or_else(|| name.get("matchPattern"))?;
            name.as_str().map(clean)
        });
        lists.push(vec![Peer::Names(names.collect())]);
    }
    if let Some(services) = present(rule, "toServices") {
        let services = entries(Some(services)).iter().map(read_service);
        lists.push(vec![Peer::Services(services.collect())]);
    }
    match (lists.len(), lists.pop()) {
        // A rule that names nobody is about everybody only when it names ports.
        (_, None) if limited => vec![Peer::Everybody],
        (_, None) => vec![Peer::Nobody],
        // The comments of Cilium and its code do not say the same of an empty list with ports.
        (1, Some(peers)) if peers.is_empty() && limited => vec![Peer::Unreadable],
        (1, Some(peers)) if peers.is_empty() => vec![Peer::Nobody],
        (1, Some(peers)) => peers,
        // Cilium refuses two of them in one rule.
        _ => vec![Peer::Unreadable],
    }
}

fn read_endpoint(selector: &Value, cluster: bool) -> Peer {
    let labels = selector.get("matchLabels").and_then(Value::as_object);
    let expressions = entries(selector.get("matchExpressions"));
    let reserved = |key: &String| key.strip_prefix("reserved:").map(clean);
    let entities: Vec<String> = labels
        .into_iter()
        .flat_map(Map::keys)
        .filter_map(reserved)
        .collect();
    let others = labels.map_or(0, Map::len) - entities.len() + expressions.len();
    let is_reserved = expressions
        .iter()
        .filter_map(|term| term.get("key").and_then(Value::as_str))
        .any(|key| key.starts_with("reserved:"));
    match (entities.len(), others) {
        _ if is_reserved => return Peer::Unreadable,
        (0, _) => {}
        (1, 0) => return Peer::Entities(entities),
        _ => return Peer::Unreadable,
    }
    let (labels, namespaces) = split(selector);
    Peer::Pods {
        labels: (!labels.is_empty()).then_some(labels),
        // Without a namespace, it is the one of the policy; one of the cluster means them all.
        namespaces: match namespaces {
            None if cluster => Some(Selector::default()),
            namespaces => namespaces,
        },
    }
}

/// The terms about the Pod, and those about its namespace when there are some.
fn split(selector: &Value) -> (Selector, Option<Selector>) {
    let mut pod = (Map::new(), Vec::new());
    let mut namespace = (Map::new(), Vec::new());
    let labels = selector.get("matchLabels").and_then(Value::as_object);
    for (key, value) in labels.into_iter().flatten() {
        match read_key(key) {
            Key::Pod(key) => pod.0.insert(key, value.clone()),
            Key::Namespace(key) => namespace.0.insert(key, value.clone()),
        };
    }
    for term in entries(selector.get("matchExpressions")) {
        let key = term.get("key").and_then(Value::as_str).unwrap_or_default();
        let mut term = term.clone();
        let (key, terms) = match read_key(key) {
            Key::Pod(key) => (key, &mut pod.1),
            Key::Namespace(key) => (key, &mut namespace.1),
        };
        if let Some(own) = term.get_mut("key") {
            *own = Value::String(key);
        }
        terms.push(term);
    }
    let build = |(labels, terms): (Map<String, Value>, Vec<Value>)| {
        let selector = serde_json::json!({"matchLabels": labels, "matchExpressions": terms});
        Selector::from_label_selector(Some(&selector))
    };
    let namespace = build(namespace);
    (build(pod), (!namespace.is_empty()).then_some(namespace))
}

enum Key {
    Pod(String),
    Namespace(String),
}

/// A key without where it comes from: `k8s:app`, `any:app` and `app` are the label `app`.
/// Another source is kept, and no Pod has it.
fn read_key(written: &str) -> Key {
    let key = written
        .strip_prefix("k8s:")
        .or_else(|| written.strip_prefix("any:"))
        .unwrap_or(written);
    if key == POD_NAMESPACE {
        return Key::Namespace(NAMESPACE_NAME.to_string());
    }
    match key.strip_prefix(NAMESPACE_LABELS) {
        Some(label) => Key::Namespace(label.to_string()),
        None => Key::Pod(key.to_string()),
    }
}

fn read_range(cidr: Option<&str>, except: &[Value]) -> Peer {
    // One address alone is a range of one.
    let parse = |text: &str| {
        Cidr::parse(text).or_else(|| {
            let bits = if text.contains(':') { 128 } else { 32 };
            Cidr::parse(&format!("{text}/{bits}"))
        })
    };
    let except: Option<Vec<Cidr>> = except.iter().map(|range| parse(range.as_str()?)).collect();
    match (cidr.and_then(parse), except) {
        (Some(cidr), Some(except)) => Peer::Block(Block { cidr, except }),
        _ => Peer::Unreadable,
    }
}

fn read_set(set: &Value) -> Peer {
    let except = entries(set.get("except"));
    match (present(set, "cidr"), present(set, "cidrGroupRef")) {
        (Some(cidr), _) => read_range(cidr.as_str(), except),
        (None, Some(group)) => {
            let group = group.as_str().unwrap_or_default();
            Peer::Elsewhere(format!("CiliumCIDRGroup {}", clean(group)))
        }
        (None, None) if present(set, "cidrGroupSelector").is_some() => {
            Peer::Elsewhere("CiliumCIDRGroup".to_string())
        }
        (None, None) => Peer::Unreadable,
    }
}

fn read_service(service: &Value) -> (Option<String>, Option<String>) {
    let (by_name, by_labels) = (service.get("k8sService"), service.get("k8sServiceSelector"));
    let text = |value: Option<&Value>, field: &str| {
        let text = value?.get(field)?.as_str()?;
        (!text.is_empty()).then(|| clean(text))
    };
    let namespace = text(by_name, "namespace").or_else(|| text(by_labels, "namespace"));
    (namespace, text(by_name, "serviceName"))
}
