//! The ends of a question: the Pods behind a workload or a Service, and what the rules see of
//! them. Pure.

use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;

use kd_api::reach::services;
use kd_api::resources::ResourceId;
use kd_api::resources::cert_manager::ChainRead;
use kd_api::talk::{
    SideState, Sure, TALK_MAX_CHOICES, TALK_MAX_PODS, TalkEnd, TalkEnforcer, TalkPort,
    TalkProtocol, TalkSide, TalkSidePort,
};
use kd_api::{Kind, ObjectKey};

use super::evaluate::{Asked, Declared, Forward, Party, PodParty};
use super::policy::{NAMESPACE_NAME, clean};
use super::ports::PortSet;
use super::read::{ObjectFacts, PodFacts, ServicePort, TalkFacts};
use crate::model::pod::ContainerPort;
use crate::model::{Pod, State};
use crate::reach::pods_read;
use crate::usage::workloads_of;
use crate::workload_pods::pods_of;

/// The label of the DNS Pods of a cluster, CoreDNS included.
const DNS_LABEL: (&str, &str) = ("k8s-app", "kube-dns");

/// The label of the cache of the DNS that runs on each Node.
const NODE_DNS: &str = "node-local-dns";

/// The port of the DNS.
pub(super) const DNS_PORT: TalkPort = TalkPort {
    number: 53,
    protocol: TalkProtocol::Udp,
};

/// The DaemonSets that apply the NetworkPolicies, or do not.
const ENFORCERS: [(&str, Sure); 15] = [
    ("calico-node", Sure::Yes),
    ("canal", Sure::Yes),
    ("rke2-canal", Sure::Yes),
    ("cilium", Sure::Yes),
    ("anetd", Sure::Yes),
    ("antrea-agent", Sure::Yes),
    ("kube-router", Sure::Yes),
    ("weave-net", Sure::Yes),
    ("ovnkube-node", Sure::Yes),
    ("kube-network-policies", Sure::Yes),
    ("azure-npm", Sure::Yes),
    ("aws-node", Sure::Unknown),
    ("kindnet", Sure::Unknown),
    ("kube-flannel", Sure::No),
    ("kube-flannel-ds", Sure::No),
];

/// The DaemonSets of Cilium: its own, and the one of Google Cloud.
const CILIUM: [&str; 2] = ["cilium", "anetd"];

/// The workloads whose Pods the app finds: their Kubernetes kind, their group and plural.
const WORKLOADS: [(&str, &str, &str); 5] = [
    ("Deployment", "apps", "deployments"),
    ("ReplicaSet", "apps", "replicasets"),
    ("StatefulSet", "apps", "statefulsets"),
    ("DaemonSet", "apps", "daemonsets"),
    ("Job", "batch", "jobs"),
];

/// The group and the plural of a workload of `kind`.
pub(super) fn workload_spec(kind: Kind) -> Option<(&'static str, &'static str)> {
    WORKLOADS
        .into_iter()
        .map(|(_, group, plural)| (group, plural))
        .find(|(group, plural)| kind == Kind::Resource(ResourceId::of(group, plural)))
}

/// One end, with the Pods the rules are read against.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct End {
    pub(super) side: TalkSide,
    /// Its Pods, the one shown first; empty when none is known.
    pub(super) parties: Vec<Party>,
    /// Its Service sends here.
    pub(super) forwards: Vec<Forward>,
}

impl End {
    /// What a question about `port` asks of the Pods of this end.
    pub(super) fn asked(&self, port: Option<TalkPort>) -> Asked {
        let is_service = matches!(&self.side.end, TalkEnd::Object { key } if is_service(key));
        let mut asked = match port {
            Some(port) => {
                let behind = self.forwards.iter().find(|forward| forward.service == port);
                Asked::one(TalkPort {
                    number: behind.map_or(port.number, |forward| forward.pod),
                    ..port
                })
            }
            // Only the ports of the Service lead to its Pods.
            None if is_service && !self.forwards.is_empty() => {
                let mut asked = Asked::all();
                asked.ports = self
                    .forwards
                    .iter()
                    .fold(PortSet::none(), |ports, forward| {
                        ports.or(&PortSet::one(forward.behind()))
                    });
                asked
            }
            None => Asked::all(),
        };
        asked.forwards.clone_from(&self.forwards);
        asked.service = match &self.side.end {
            TalkEnd::Object { key } if is_service => Some(key.clone()),
            _ => None,
        };
        asked
    }
}

impl Forward {
    /// The port of the Pod.
    fn behind(&self) -> TalkPort {
        TalkPort {
            number: self.pod,
            ..self.service
        }
    }
}

pub(super) fn is_service(key: &ObjectKey) -> bool {
    key.kind == Kind::Resource(services())
}

/// The Pods of `key`, the ones that have a network: the newest first.
fn live_pods<'s>(key: &ObjectKey, facts: &TalkFacts, state: &'s State) -> Vec<&'s Pod> {
    let mut pods = match (key.kind, facts.object(key)) {
        (Kind::Pod, _) => state.pods.get(key).into_iter().collect(),
        (_, Some(Ok(Some(ObjectFacts::Service { selector, .. })))) if !selector.is_empty() => {
            let mut pods: Vec<&Pod> = state
                .pods
                .iter()
                .filter(|(pod, _)| pod.namespace == key.namespace)
                .map(|(_, pod)| pod)
                .filter(|pod| selector.matches_pod(pod))
                .collect();
            pods.sort_by_key(|pod| std::cmp::Reverse(pod.meta.created_at));
            pods
        }
        _ if is_service(key) => Vec::new(),
        _ => pods_of(state, key),
    };
    pods.retain(|pod| !pod.has_ended());
    // One that is going away says less of the others than one that stays.
    pods.sort_by_key(|pod| pod.meta.deleted_at.is_some());
    pods
}

/// The Pod each end is judged by: its network is read by itself, as the app does not hold it.
/// `apart`: a Pod the other end is judged by already.
pub(super) fn representative<'s>(
    end: &TalkEnd,
    facts: &TalkFacts,
    state: &'s State,
    apart: Option<&ObjectKey>,
) -> Option<&'s Pod> {
    let TalkEnd::Object { key } = end else {
        return None;
    };
    let pods = live_pods(key, facts, state);
    let other = pods
        .iter()
        .find(|pod| apart.is_none_or(|apart| pod.meta.key(Kind::Pod) != *apart));
    other.or(pods.first()).copied()
}

/// The end `end`, from what was read and from the Pods the app holds.
pub(super) fn resolve(
    end: &TalkEnd,
    facts: &TalkFacts,
    state: &State,
    apart: Option<&ObjectKey>,
) -> End {
    let key = match end {
        TalkEnd::Address { address } => {
            return End {
                side: side(end, SideState::Known),
                parties: vec![Party::Address(*address)],
                forwards: Vec::new(),
            };
        }
        TalkEnd::Object { key } => key,
    };
    let namespace = key.namespace.as_deref().unwrap_or_default();
    let mut resolved = End {
        side: side(end, SideState::Known),
        parties: Vec::new(),
        forwards: Vec::new(),
    };
    let object = match facts.object(key) {
        Some(Err(read)) => {
            resolved.side.state = SideState::Unread { read: read.clone() };
            None
        }
        Some(Ok(None)) => {
            resolved.side.state = SideState::Gone;
            None
        }
        Some(Ok(Some(object))) => Some(object),
        None => None,
    };
    let mut pods = live_pods(key, facts, state);
    resolved.side.pods = u32::try_from(pods.len()).unwrap_or(u32::MAX);
    if let Some(shown) = representative(end, facts, state, apart) {
        pods.retain(|pod| pod.meta.name != shown.meta.name);
        pods.insert(0, shown);
        pods.truncate(TALK_MAX_PODS);
    }
    let first = pods.first().copied();
    let network = match first.and_then(|pod| facts.pod(&pod.meta.key(Kind::Pod))) {
        Some(Ok(Some(network))) => Some(network),
        _ => None,
    };
    let namespace_labels = facts.namespace_labels(namespace);
    resolved.parties = pods
        .iter()
        .map(|pod| {
            let mut party = party(pod, network, namespace_labels.clone());
            // The addresses that were read are those of the Node of the first one.
            if first.is_some_and(|first| first.node_name != pod.node_name) {
                party.node_addresses.clear();
            }
            Party::Pod(Box::new(party))
        })
        .collect();
    if let Some(pod) = first {
        // It has Pods: what could not be read of the object itself does not matter, but for a
        // Service, which has none then.
        resolved.side.state = SideState::Known;
        resolved.side.judged = Some(clean(pod.meta.name.as_str()));
    } else if resolved.side.state == SideState::Known {
        resolved.side.state = match (object, pods_read(state, key.namespace.as_deref())) {
            _ if state.pods.contains_key(key) => SideState::Ended,
            // Whatever the Pods are, it selects none.
            (Some(ObjectFacts::Service { selector, .. }), _) if selector.is_empty() => {
                SideState::NoPods
            }
            (Some(ObjectFacts::Service { .. }), ChainRead::Listed) => SideState::NoPods,
            (Some(ObjectFacts::Workload { template }), ChainRead::Listed) => {
                resolved.parties = vec![Party::Pod(Box::new(PodParty {
                    namespace: namespace.to_string(),
                    namespace_labels,
                    ..template.clone()
                }))];
                SideState::Known
            }
            (None, ChainRead::Listed) if key.kind == Kind::Pod => SideState::Gone,
            (None, ChainRead::Listed) => SideState::Unread {
                read: ChainRead::Loading,
            },
            (_, read) => SideState::Unread { read },
        };
    }
    if let Some(Party::Pod(pod)) = resolved.parties.first() {
        resolved.side.host_network = pod.host_network;
        match object {
            Some(ObjectFacts::Service { ports, .. }) => {
                for port in ports {
                    let behind = port.behind(pod);
                    resolved.side.ports.push(TalkSidePort {
                        name: port.name.clone(),
                        port: port.port,
                        pod: behind,
                    });
                    resolved.forwards.extend(behind.map(|pod| Forward {
                        service: port.port,
                        pod,
                    }));
                }
            }
            _ => {
                let mut seen = BTreeSet::new();
                for declared in &pod.ports {
                    if seen.insert(declared.port) {
                        resolved.side.ports.push(TalkSidePort {
                            name: declared.name.clone(),
                            port: declared.port,
                            pod: None,
                        });
                    }
                }
            }
        }
    }
    resolved
}

impl ServicePort {
    /// The port of `pod` this one sends to; `None`: the Pod has no port of that name.
    fn behind(&self, pod: &PodParty) -> Option<u16> {
        match &self.target {
            Ok(number) => Some(*number),
            Err(name) => pod
                .ports
                .iter()
                .find(|declared| {
                    declared.name.as_deref() == Some(name)
                        && declared.port.protocol == self.port.protocol
                })
                .map(|declared| declared.port.number),
        }
    }
}

fn side(end: &TalkEnd, state: SideState) -> TalkSide {
    TalkSide {
        end: end.clone(),
        state,
        pods: 0,
        judged: None,
        differ: Vec::new(),
        host_network: false,
        ports: Vec::new(),
    }
}

/// A Pod as the rules see it, its network not read.
pub(super) fn as_party(pod: &Pod, namespace_labels: Option<BTreeMap<String, String>>) -> PodParty {
    party(pod, None, namespace_labels)
}

/// A Pod as the rules see it. `network` is what was read of the one shown: the Pods of a
/// workload come from the same template.
fn party(
    pod: &Pod,
    network: Option<&PodFacts>,
    namespace_labels: Option<BTreeMap<String, String>>,
) -> PodParty {
    PodParty {
        name: Some(pod.meta.name.to_string()),
        namespace: pod
            .meta
            .namespace
            .as_ref()
            .map(ToString::to_string)
            .unwrap_or_default(),
        labels: pod
            .meta
            .labels
            .0
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect(),
        namespace_labels,
        ports: declared_by(pod),
        host_network: network.is_some_and(|network| network.host_network),
        addresses: network
            .map(|network| network.addresses.clone())
            .unwrap_or_default(),
        node: pod.node_name.as_ref().map(ToString::to_string),
        service_account: pod.service_account.as_ref().map(ToString::to_string),
        node_addresses: network
            .map(|network| network.node_addresses.clone())
            .unwrap_or_default(),
    }
}

/// The ports a Pod declares: those of its containers and of its sidecars.
fn declared_by(pod: &Pod) -> Vec<Declared> {
    let sidecars = pod
        .init_containers
        .iter()
        .filter(|container| container.is_restartable_init());
    pod.containers
        .iter()
        .chain(sidecars)
        .flat_map(|container| container.ports.iter())
        .filter_map(|port: &ContainerPort| {
            let protocol = port.protocol.as_deref().unwrap_or("TCP");
            Some(Declared {
                name: port
                    .name
                    .as_deref()
                    .filter(|name| !name.is_empty())
                    .map(clean),
                port: TalkPort {
                    number: port.port,
                    protocol: TalkProtocol::parse(protocol)?,
                },
            })
        })
        .collect()
}

// ------------------------------------------------------------------ what the Pods show

/// The workloads and the Pods without one, from the Pods the app holds.
pub fn choices(state: &State) -> Vec<ObjectKey> {
    let mut found = BTreeSet::new();
    for (key, pod) in &state.pods {
        if pod.has_ended() {
            continue;
        }
        found.insert(workload_of(pod).unwrap_or_else(|| key.clone()));
    }
    let mut choices: Vec<ObjectKey> = found.into_iter().collect();
    choices.sort_by(|a, b| (&a.namespace, &a.name, a.kind).cmp(&(&b.namespace, &b.name, b.kind)));
    choices.truncate(TALK_MAX_CHOICES);
    choices
}

/// How each list of Pods the app follows was read, by namespace (`None`: the one of the whole
/// cluster). When it changes, an answer and the choices may be other ones.
pub fn pods_lists(state: &State) -> BTreeMap<Option<String>, ChainRead> {
    let scopes = state.freshness.keys();
    scopes
        .filter(|scope| scope.kind == Kind::Pod)
        .map(|scope| {
            let read = pods_read(state, scope.namespace.as_deref());
            (scope.namespace.clone(), read)
        })
        .collect()
}

/// The workload the user knows a Pod by: the Deployment rather than its ReplicaSet.
pub(super) fn workload_of(pod: &Pod) -> Option<ObjectKey> {
    let workload = workloads_of(pod).into_iter().next_back()?;
    let (_, group, plural) = WORKLOADS
        .into_iter()
        .find(|(kind, _, _)| *kind == &*workload.kind)?;
    Some(ObjectKey::namespaced(
        Kind::Resource(ResourceId::of(group, plural)),
        &workload.namespace,
        &workload.name,
    ))
}

/// What applies the policies of the cluster, from the DaemonSets of the Pods the app holds.
/// One that applies them counts more than one that does not: Canal runs beside Flannel.
pub(super) fn enforcer(state: &State) -> Option<TalkEnforcer> {
    let mut best: Option<TalkEnforcer> = None;
    for pod in state.pods.values() {
        let Some(owner) = pod.meta.direct_owner() else {
            continue;
        };
        if owner.kind.as_str() != "DaemonSet" {
            continue;
        }
        let name = owner.name.as_str();
        let known = ENFORCERS.iter().find(|(known, _)| *known == name);
        if let Some((_, enforces)) = known
            && best.as_ref().is_none_or(|best| best.enforces < *enforces)
        {
            best = Some(TalkEnforcer {
                name: clean(name),
                enforces: *enforces,
            });
        }
    }
    best
}

/// Whether Cilium runs, from the DaemonSets of the Pods the app holds; `None`: none of them is
/// seen, and nothing else the app knows applies the policies.
pub(super) fn runs_cilium(state: &State) -> Option<bool> {
    let seen = state.pods.values().any(|pod| {
        pod.meta.direct_owner().is_some_and(|owner| {
            owner.kind.as_str() == "DaemonSet" && CILIUM.contains(&owner.name.as_str())
        })
    });
    let another = || enforcer(state).is_some_and(|found| found.enforces == Sure::Yes);
    if seen {
        Some(true)
    } else if another() {
        Some(false)
    } else {
        None
    }
}

/// The DNS of the cluster, as the Pods the app holds show it.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Dns {
    /// These Pods answer, on this port.
    Seen {
        name: String,
        party: Box<PodParty>,
        port: TalkPort,
    },
    /// A cache runs on each Node, which no policy closes.
    OnNodes,
    /// No Pod of it is held.
    Unseen,
}

pub(super) fn dns(state: &State) -> Dns {
    let label = |pod: &Pod| {
        let value = pod.meta.labels.get(DNS_LABEL.0);
        value.map(|value| value.as_str().to_string())
    };
    let mut seen = None;
    for (key, pod) in &state.pods {
        if pod.has_ended() {
            continue;
        }
        match label(pod).as_deref() {
            Some(NODE_DNS) => return Dns::OnNodes,
            Some(value) if value == DNS_LABEL.1 && seen.is_none() => seen = Some((key, pod)),
            _ => {}
        }
    }
    let Some((key, pod)) = seen else {
        return Dns::Unseen;
    };
    let namespace = key.namespace.as_deref().unwrap_or_default();
    // Its labels are not read: a rule that names another one than its name cannot be told.
    let party = PodParty {
        namespace: namespace.to_string(),
        ..party(pod, None, None)
    };
    let port = party
        .ports
        .iter()
        .find(|declared| {
            declared.port.protocol == TalkProtocol::Udp
                && declared
                    .name
                    .as_deref()
                    .is_some_and(|name| name.starts_with("dns"))
        })
        .map_or(DNS_PORT, |declared| declared.port);
    Dns::Seen {
        name: workload_of(pod).map_or_else(|| clean(&key.name), |workload| clean(&workload.name)),
        party: Box::new(party),
        port,
    }
}

/// The labels a namespace has for sure, whatever was read of it.
pub(super) fn named(namespace: &str) -> BTreeMap<String, String> {
    BTreeMap::from([(NAMESPACE_NAME.to_string(), namespace.to_string())])
}

/// The addresses written in `value`, each once.
pub(super) fn addresses<'a>(texts: impl Iterator<Item = &'a str>) -> Vec<IpAddr> {
    let mut found = Vec::new();
    for address in texts.filter_map(|text| text.parse().ok()) {
        if !found.contains(&address) {
            found.push(address);
        }
    }
    found
}
