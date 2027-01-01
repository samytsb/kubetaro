//! What the cluster is asked for an answer: the NetworkPolicies and the labels of the
//! namespaces of the two ends, the Service or the workload an end is, the network of the Pod
//! each end is judged by, and how many policies of another kind can change the answer.
//!
//! - **Bounded**: one page for a list, and past it the answer says it is not whole.
//! - **A refusal is not an empty list**: it is a step that names the right that is missing.
//! - **Nothing is kept of an object but what the rules look at**: of a Pod, its addresses and
//!   whether it is on the network of its Node.

use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;

use futures_util::future::{join_all, join5};
use kd_api::reach::services;
use kd_api::resources::cert_manager::ChainRead;
use kd_api::resources::{KindList, ResourceId, ResourceKind};
use kd_api::talk::{
    TalkEnd, TalkGap, TalkPort, TalkProtocol, TalkQuery, TalkWay, cilium_cluster_policies,
    cilium_policies, network_policies,
};
use kd_api::{Kind, ObjectKey};
use kube_core::params::ListParams;
use serde_json::Value;

use super::cilium;
use super::ends::{addresses, is_service, named, representative, workload_spec};
use super::evaluate::{Declared, PodParty, Policies};
use super::policy::{Policy, clean};
use crate::kinds::Selector;
use crate::live::{ApiTransport, ResourceSpec};
use crate::model::State;
use crate::reach::{Reader, Refusals, Step, resource_name, spec};
use crate::workload_pods::pods_of;

/// The NetworkPolicies asked for in one namespace.
const POLICIES_LIMIT: u32 = 500;

/// The policies of another kind asked for: only whether there are some counts.
const OTHERS_LIMIT: u32 = 50;

/// The namespace whose Istio policies count for the whole cluster.
const ISTIO_ROOT: &str = "istio-system";

/// A kind of policy the app does not read, and what it can do to an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct OtherKind {
    group: &'static str,
    plural: &'static str,
    /// It can open what the NetworkPolicies close.
    opens: bool,
    /// The one direction it is about; `None`: both.
    way: Option<TalkWay>,
    /// A namespace whose objects count everywhere.
    root: Option<&'static str>,
}

const fn other(group: &'static str, plural: &'static str) -> OtherKind {
    OtherKind {
        group,
        plural,
        opens: true,
        way: None,
        root: None,
    }
}

const OTHER_KINDS: [OtherKind; 12] = [
    other("policy.networking.k8s.io", "adminnetworkpolicies"),
    other("policy.networking.k8s.io", "baselineadminnetworkpolicies"),
    other("policy.networking.k8s.io", "clusternetworkpolicies"),
    other("projectcalico.org", "networkpolicies"),
    other("projectcalico.org", "globalnetworkpolicies"),
    other("crd.antrea.io", "networkpolicies"),
    other("crd.antrea.io", "clusternetworkpolicies"),
    other("networking.k8s.aws", "clusternetworkpolicies"),
    other("networking.k8s.aws", "applicationnetworkpolicies"),
    OtherKind {
        way: Some(TalkWay::Out),
        ..other("networking.gke.io", "fqdnnetworkpolicies")
    },
    OtherKind {
        opens: false,
        way: Some(TalkWay::Out),
        ..other("k8s.ovn.org", "egressfirewalls")
    },
    OtherKind {
        opens: false,
        way: Some(TalkWay::In),
        root: Some(ISTIO_ROOT),
        ..other("security.istio.io", "authorizationpolicies")
    },
];

/// Where Calico keeps its policies when its own API is not served.
const CALICO: (&str, &str) = ("projectcalico.org", "crd.projectcalico.org");

/// How Calico names the NetworkPolicies of Kubernetes it shows among its own.
const CALICO_COPY: &str = "knp.default.";

/// The kinds of policy the cluster serves beside the NetworkPolicies.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OtherKinds {
    /// Those of Cilium, which are read.
    cilium: Vec<ResourceSpec>,
    /// The others, which are only counted.
    served: Vec<(ResourceSpec, String, usize)>,
    /// The app does not know which kinds the cluster serves.
    unknown: bool,
}

impl OtherKinds {
    /// Those `kinds`, what the cluster said it serves, holds.
    pub fn served(kinds: &KindList) -> OtherKinds {
        let cilium = [cilium_policies(), cilium_cluster_policies()]
            .into_iter()
            .filter_map(|id| kinds.get(id).filter(|kind| kind.can_list))
            .map(resource_spec)
            .collect();
        let mut served = Vec::new();
        for (at, known) in OTHER_KINDS.iter().enumerate() {
            let get = |group: &str| {
                let kind = kinds.get(ResourceId::of(group, known.plural));
                kind.filter(|kind| kind.can_list)
            };
            let kind = get(known.group)
                .or_else(|| (known.group == CALICO.0).then(|| get(CALICO.1)).flatten());
            if let Some(kind) = kind {
                served.push((resource_spec(kind), clean(&kind.name), at));
            }
        }
        OtherKinds {
            cilium,
            served,
            unknown: kinds.discovered_at.is_none() || kinds.failure.is_some(),
        }
    }

    /// Whether the app knows which kinds the cluster serves.
    pub fn known(&self) -> bool {
        !self.unknown
    }
}

fn resource_spec(kind: &ResourceKind) -> ResourceSpec {
    ResourceSpec {
        kind: kind.kind,
        group: kind.group.clone(),
        version: kind.version.clone(),
        plural: kind.plural.clone(),
        namespaced: kind.namespaced,
        metadata_only: false,
    }
}

/// What an answer needs of the cluster.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Wanted {
    /// The namespaces whose policies and labels count.
    namespaces: BTreeSet<String>,
    /// The Services, and the workloads without a Pod.
    objects: BTreeSet<ObjectKey>,
}

impl Wanted {
    /// What `query` needs, beside the Pods the app holds in `state`.
    pub fn of(query: &TalkQuery, state: &State) -> Wanted {
        let mut wanted = Wanted::default();
        for end in query.ends() {
            let TalkEnd::Object { key } = end else {
                continue;
            };
            wanted.namespaces.extend(key.namespace.clone());
            let holds_pods = || pods_of(state, key).iter().any(|pod| !pod.has_ended());
            if key.kind != Kind::Pod && (is_service(key) || !holds_pods()) {
                wanted.objects.insert(key.clone());
            }
        }
        wanted
    }

    /// Whether there is nothing to ask.
    pub fn is_empty(&self) -> bool {
        self.namespaces.is_empty() && self.objects.is_empty()
    }
}

/// What a Service, or a workload, says of its Pods.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum ObjectFacts {
    Service {
        selector: Selector,
        ports: Vec<ServicePort>,
    },
    Workload {
        /// The Pod its template makes, but for its namespace.
        template: PodParty,
    },
}

/// One port of a Service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ServicePort {
    pub(super) name: Option<String>,
    pub(super) port: TalkPort,
    /// The port of the Pod: its number, or its name.
    pub(super) target: Result<u16, String>,
}

/// The network of a Pod.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct PodFacts {
    pub(super) host_network: bool,
    pub(super) addresses: Vec<IpAddr>,
    pub(super) node_addresses: Vec<IpAddr>,
}

/// Objects as read, and whether there are more of them.
#[derive(Debug, Clone, PartialEq)]
struct Listed<T> {
    list: Vec<T>,
    cut: bool,
}

/// What was read in one namespace.
#[derive(Debug, Clone, PartialEq)]
struct SpaceFacts {
    policies: Step<Listed<Policy>>,
    /// `None`: the namespace does not exist.
    labels: Step<Option<BTreeMap<String, String>>>,
}

/// How many policies of another kind were found.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct OtherFacts {
    /// Its place in [`OTHER_KINDS`].
    at: usize,
    pub(super) kind: String,
    pub(super) group: String,
    pub(super) resource: String,
    pub(super) namespace: Option<String>,
    pub(super) found: Step<(u32, bool)>,
}

impl OtherFacts {
    /// Whether it can change what the Pods of `namespace` let through for `way`; `closed`:
    /// the NetworkPolicies let nothing through.
    pub(super) fn counts(&self, namespace: &str, way: TalkWay, closed: bool) -> bool {
        let Some(known) = OTHER_KINDS.get(self.at) else {
            return false;
        };
        let here = self
            .namespace
            .as_deref()
            .is_none_or(|own| own == namespace || known.root == Some(own));
        here && known.way.is_none_or(|own| own == way) && (known.opens || !closed)
    }
}

/// What the cluster said.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TalkFacts {
    spaces: BTreeMap<String, SpaceFacts>,
    objects: BTreeMap<ObjectKey, Step<Option<ObjectFacts>>>,
    pods: BTreeMap<ObjectKey, Step<Option<PodFacts>>>,
    /// The policies of Cilium by namespace; `None`: those of the whole cluster. Empty when
    /// the cluster does not serve them.
    cilium: BTreeMap<Option<String>, (String, Step<Listed<cilium::Read>>)>,
    pub(super) others: Vec<OtherFacts>,
    pub(super) kinds_unknown: bool,
}

impl TalkFacts {
    /// What of `wanted` is not read yet.
    pub fn missing(&self, wanted: Wanted) -> Wanted {
        let Wanted {
            mut namespaces,
            mut objects,
        } = wanted;
        namespaces.retain(|namespace| !self.spaces.contains_key(namespace));
        objects.retain(|key| !self.objects.contains_key(key));
        Wanted {
            namespaces,
            objects,
        }
    }

    /// Whether the app did not know which kinds the cluster serves when this was read.
    pub fn missed_kinds(&self) -> bool {
        self.kinds_unknown
    }

    /// Adds what another reading found.
    pub fn absorb(&mut self, more: TalkFacts) {
        self.spaces.extend(more.spaces);
        self.objects.extend(more.objects);
        self.pods.extend(more.pods);
        self.cilium.extend(more.cilium);
        for other in more.others {
            let is_same = |known: &OtherFacts| {
                known.resource == other.resource && known.namespace == other.namespace
            };
            if !self.others.iter().any(is_same) {
                self.others.push(other);
            }
        }
        self.kinds_unknown |= more.kinds_unknown;
    }

    /// Whether nothing that was asked for could be read.
    pub fn nothing_read(&self) -> bool {
        let spaces = self.spaces.values();
        let mut spaces = spaces.map(|space| space.policies.is_ok() || space.labels.is_ok());
        let answered = spaces.any(|read| read)
            || self.objects.values().any(Result::is_ok)
            || self.pods.values().any(Result::is_ok)
            || self.cilium.values().any(|(_, read)| read.is_ok())
            || self.others.iter().any(|other| other.found.is_ok());
        !answered
    }

    /// Whether the cluster serves the policies of Cilium.
    pub(super) fn serves_cilium(&self) -> bool {
        !self.cilium.is_empty()
    }

    /// The Pods the ends of `query` are judged by whose network is not read yet.
    pub fn missing_pods(&self, query: &TalkQuery, state: &State) -> Vec<ObjectKey> {
        let mut wanted: Vec<ObjectKey> = Vec::new();
        for end in query.ends() {
            let shown = representative(end, self, state, wanted.first());
            wanted.extend(shown.map(|pod| pod.meta.key(Kind::Pod)));
        }
        wanted.retain(|key| !self.pods.contains_key(key));
        wanted.dedup();
        wanted
    }

    pub(super) fn object(&self, key: &ObjectKey) -> Option<&Step<Option<ObjectFacts>>> {
        self.objects.get(key)
    }

    pub(super) fn pod(&self, key: &ObjectKey) -> Option<&Step<Option<PodFacts>>> {
        self.pods.get(key)
    }

    /// The policies that can select the Pods of `namespace`; `cilium`: it applies them, and
    /// its own count too.
    pub(super) fn policies(&self, namespace: &str, cilium: bool) -> Policies<'_> {
        let mut found = Policies {
            cilium,
            ..Policies::default()
        };
        match self.spaces.get(namespace).map(|space| &space.policies) {
            Some(Ok(read)) => {
                found.list.extend(&read.list);
                found.cut = read.cut;
            }
            Some(Err(read)) => found.unread = Some(read.clone()),
            None => found.unread = Some(ChainRead::Loading),
        }
        let own = [Some(namespace.to_string()), None];
        for (_, step) in own.iter().filter_map(|own| self.cilium.get(own)) {
            if !cilium {
                break;
            }
            match step {
                Ok(read) => {
                    for object in &read.list {
                        found.list.extend(&object.policies);
                        found.invalid.extend(object.invalid.clone());
                        found.for_nodes |= object.for_nodes;
                    }
                    // Those that are missing may refuse as well as open.
                    if read.cut && found.unread.is_none() {
                        found.unread = Some(ChainRead::Listed);
                    }
                }
                Err(read) if found.unread.is_none() => found.unread = Some(read.clone()),
                Err(_) => {}
            }
        }
        found
    }

    /// The labels of `namespace`; `None`: they could not be read.
    pub(super) fn namespace_labels(&self, namespace: &str) -> Option<BTreeMap<String, String>> {
        let labels = self.spaces.get(namespace)?.labels.as_ref().ok()?;
        let mut all = named(namespace);
        all.extend(labels.clone().unwrap_or_default());
        Some(all)
    }

    /// What was not read whole and counts for the namespaces `own`; `labels`: a rule asks for
    /// a label of a namespace.
    pub(super) fn not_whole(&self, own: &[&str], labels: bool, cilium: bool) -> Vec<TalkGap> {
        let mut found = Vec::new();
        let mut note = |resource: &str, namespace: Option<&str>, read: &ChainRead| {
            found.push(TalkGap {
                resource: resource.to_string(),
                namespace: namespace.map(str::to_string),
                read: read.clone(),
            });
        };
        let policies = resource_name(&policies_spec());
        for (namespace, space) in &self.spaces {
            if !own.contains(&namespace.as_str()) {
                continue;
            }
            match &space.policies {
                Ok(read) if !read.cut => {}
                Ok(_) => note(&policies, Some(namespace), &ChainRead::Listed),
                Err(read) => note(&policies, Some(namespace), read),
            }
            if let Err(read) = &space.labels
                && labels
            {
                note("namespaces", Some(namespace), read);
            }
        }
        for (key, step) in &self.pods {
            let namespace = key.namespace.as_deref();
            if let Err(read) = step
                && namespace.is_some_and(|namespace| own.contains(&namespace))
            {
                note("pods", namespace, read);
            }
        }
        for (namespace, (resource, step)) in &self.cilium {
            let namespace = namespace.as_deref();
            if !cilium || namespace.is_some_and(|namespace| !own.contains(&namespace)) {
                continue;
            }
            match step {
                Ok(read) if !read.cut => {}
                Ok(_) => note(resource, namespace, &ChainRead::Listed),
                Err(read) => note(resource, namespace, read),
            }
        }
        for other in &self.others {
            let namespace = other.namespace.as_deref();
            let ways = [TalkWay::In, TalkWay::Out];
            let counts = own
                .iter()
                .any(|own| ways.iter().any(|way| other.counts(own, *way, false)));
            if let Err(read) = &other.found
                && counts
            {
                note(&other.resource, namespace, read);
            }
        }
        found
    }
}

/// Reads `wanted`, and in its namespaces the policies of the kinds `others`.
pub async fn read(transport: &dyn ApiTransport, wanted: &Wanted, others: &OtherKinds) -> TalkFacts {
    let refused = Refusals::default();
    let reader = Reader {
        transport,
        refused: &refused,
    };
    let reader = &reader;
    let (policies, labels, objects, others_found, cilium) = join5(
        join_all(
            wanted
                .namespaces
                .iter()
                .map(|space| policies_of(reader, space)),
        ),
        join_all(
            wanted
                .namespaces
                .iter()
                .map(|space| labels_of(reader, space)),
        ),
        join_all(wanted.objects.iter().map(|key| object_of(reader, key))),
        others_in(reader, &wanted.namespaces, others),
        cilium_in(reader, &wanted.namespaces, others),
    )
    .await;
    TalkFacts {
        spaces: wanted
            .namespaces
            .iter()
            .cloned()
            .zip(policies.into_iter().zip(labels))
            .map(|(space, (policies, labels))| (space, SpaceFacts { policies, labels }))
            .collect(),
        objects: wanted.objects.iter().cloned().zip(objects).collect(),
        pods: BTreeMap::new(),
        cilium,
        others: others_found,
        kinds_unknown: others.unknown,
    }
}

/// Reads the network of the Pods `keys`.
pub async fn read_pods(transport: &dyn ApiTransport, keys: &[ObjectKey]) -> TalkFacts {
    let refused = Refusals::default();
    let reader = Reader {
        transport,
        refused: &refused,
    };
    let reader = &reader;
    let found = join_all(keys.iter().map(|key| async move {
        let spec = spec(Kind::Pod, "", "pods", true);
        let object = reader
            .object(&spec, key.namespace.as_deref(), &key.name)
            .await?;
        Ok(object.as_ref().map(pod_facts))
    }))
    .await;
    TalkFacts {
        pods: keys.iter().cloned().zip(found).collect(),
        ..TalkFacts::default()
    }
}

fn policies_spec() -> ResourceSpec {
    let kind = Kind::Resource(network_policies());
    spec(kind, "networking.k8s.io", "networkpolicies", true)
}

async fn policies_of(reader: &Reader<'_>, namespace: &str) -> Step<Listed<Policy>> {
    let params = ListParams::default().limit(POLICIES_LIMIT);
    let (items, cut) = reader
        .list::<Value>(&policies_spec(), Some(namespace), params)
        .await?;
    Ok(Listed {
        list: items.iter().filter_map(Policy::read).collect(),
        cut,
    })
}

/// The policies of Cilium of `namespaces`, and those of the whole cluster.
async fn cilium_in(
    reader: &Reader<'_>,
    namespaces: &BTreeSet<String>,
    others: &OtherKinds,
) -> BTreeMap<Option<String>, (String, Step<Listed<cilium::Read>>)> {
    let mut asked: Vec<(&ResourceSpec, Option<&str>)> = Vec::new();
    for spec in &others.cilium {
        if spec.namespaced {
            asked.extend(namespaces.iter().map(|own| (spec, Some(own.as_str()))));
        } else if !namespaces.is_empty() {
            asked.push((spec, None));
        }
    }
    let found = join_all(asked.into_iter().map(|(spec, namespace)| async move {
        let params = ListParams::default().limit(POLICIES_LIMIT);
        let read = match reader.list::<Value>(spec, namespace, params).await {
            Ok((items, cut)) => Ok(Listed {
                list: items.iter().map(cilium::read).collect(),
                cut,
            }),
            // Known a moment ago, and not served any more: there is none.
            Err(ChainRead::Unavailable { .. }) => Ok(Listed {
                list: Vec::new(),
                cut: false,
            }),
            Err(read) => Err(read),
        };
        (namespace.map(str::to_string), (resource_name(spec), read))
    }))
    .await;
    found.into_iter().collect()
}

async fn labels_of(reader: &Reader<'_>, namespace: &str) -> Step<Option<BTreeMap<String, String>>> {
    let spec = spec(
        Kind::Resource(ResourceId::of("", "namespaces")),
        "",
        "namespaces",
        false,
    );
    let object = reader.object(&spec, None, namespace).await?;
    Ok(object.map(|object| pairs(object.pointer("/metadata/labels"))))
}

async fn object_of(reader: &Reader<'_>, key: &ObjectKey) -> Step<Option<ObjectFacts>> {
    let Some(spec) = object_spec(key) else {
        return Ok(None);
    };
    let object = reader
        .object(&spec, key.namespace.as_deref(), &key.name)
        .await?;
    Ok(object.map(|object| {
        if is_service(key) {
            service_facts(&object)
        } else {
            ObjectFacts::Workload {
                template: template_party(&object),
            }
        }
    }))
}

fn object_spec(key: &ObjectKey) -> Option<ResourceSpec> {
    if is_service(key) {
        return Some(spec(Kind::Resource(services()), "", "services", true));
    }
    let (group, plural) = workload_spec(key.kind)?;
    Some(spec(key.kind, group, plural, true))
}

async fn others_in(
    reader: &Reader<'_>,
    namespaces: &BTreeSet<String>,
    others: &OtherKinds,
) -> Vec<OtherFacts> {
    let mut asked: Vec<(&ResourceSpec, &String, usize, Option<&str>)> = Vec::new();
    for (spec, kind, at) in &others.served {
        if namespaces.is_empty() {
            break;
        }
        if !spec.namespaced {
            asked.push((spec, kind, *at, None));
            continue;
        }
        let root = OTHER_KINDS.get(*at).and_then(|known| known.root);
        let mut places: BTreeSet<&str> = namespaces.iter().map(String::as_str).collect();
        places.extend(root);
        asked.extend(
            places
                .into_iter()
                .map(|place| (spec, kind, *at, Some(place))),
        );
    }
    join_all(
        asked
            .into_iter()
            .map(|(spec, kind, at, namespace)| async move {
                let params = ListParams::default().limit(OTHERS_LIMIT);
                let found = reader.list::<Value>(spec, namespace, params).await;
                OtherFacts {
                    at,
                    kind: kind.clone(),
                    group: clean(&spec.group),
                    resource: resource_name(spec),
                    namespace: namespace.map(str::to_string),
                    found: match found {
                        Ok((items, more)) => {
                            let own = items.iter().filter(|item| {
                                let name = item.pointer("/metadata/name").and_then(Value::as_str);
                                name.is_none_or(|name| !name.starts_with(CALICO_COPY))
                            });
                            Ok((u32::try_from(own.count()).unwrap_or(u32::MAX), more))
                        }
                        // The kind is known, and none of its objects can be: it is not served any more.
                        Err(ChainRead::Unavailable { .. }) => Ok((0, false)),
                        Err(read) => Err(read),
                    },
                }
            }),
    )
    .await
}

fn pairs(value: Option<&Value>) -> BTreeMap<String, String> {
    let pairs = value.and_then(Value::as_object).into_iter().flatten();
    pairs
        .filter_map(|(key, value)| Some((key.clone(), value.as_str()?.to_string())))
        .collect()
}

fn array<'v>(value: &'v Value, pointer: &str) -> impl Iterator<Item = &'v Value> {
    let entries = value.pointer(pointer).and_then(Value::as_array);
    entries.into_iter().flatten()
}

fn text<'v>(value: &'v Value, field: &str) -> Option<&'v str> {
    let text = value.get(field).and_then(Value::as_str);
    text.filter(|text| !text.is_empty())
}

fn number(value: Option<&Value>) -> Option<u16> {
    let number = value?
        .as_u64()
        .and_then(|number| u16::try_from(number).ok());
    number.filter(|number| *number > 0)
}

fn protocol(value: &Value) -> Option<TalkProtocol> {
    TalkProtocol::parse(text(value, "protocol").unwrap_or("TCP"))
}

fn service_facts(object: &Value) -> ObjectFacts {
    // An alias sends elsewhere, whatever its selector says.
    let alias = object.pointer("/spec/type").and_then(Value::as_str) == Some("ExternalName");
    let selector = object.pointer("/spec/selector").filter(|_| !alias);
    let ports = array(object, "/spec/ports").filter_map(|port| {
        let own = TalkPort {
            number: number(port.get("port"))?,
            protocol: protocol(port)?,
        };
        let target = port.get("targetPort");
        Some(ServicePort {
            name: text(port, "name").map(clean),
            port: own,
            target: match (number(target), target.and_then(Value::as_str)) {
                (Some(number), _) => Ok(number),
                (None, Some(name)) if !name.is_empty() => Err(clean(name)),
                _ => Ok(own.number),
            },
        })
    });
    ObjectFacts::Service {
        ports: ports.collect(),
        selector: Selector::from_map(selector),
    }
}

/// The Pod the template of a workload makes.
fn template_party(object: &Value) -> PodParty {
    let Some(template) = object.pointer("/spec/template") else {
        return PodParty::default();
    };
    let sidecars = array(template, "/spec/initContainers")
        .filter(|container| text(container, "restartPolicy") == Some("Always"));
    let ports = array(template, "/spec/containers")
        .chain(sidecars)
        .flat_map(|container| array(container, "/ports"))
        .filter_map(|port| {
            Some(Declared {
                name: text(port, "name").map(clean),
                port: TalkPort {
                    number: number(port.get("containerPort"))?,
                    protocol: protocol(port)?,
                },
            })
        });
    PodParty {
        labels: pairs(template.pointer("/metadata/labels")),
        ports: ports.collect(),
        host_network: template.pointer("/spec/hostNetwork") == Some(&Value::Bool(true)),
        service_account: Some(
            template
                .pointer("/spec/serviceAccountName")
                .and_then(Value::as_str)
                .filter(|name| !name.is_empty())
                .unwrap_or("default")
                .to_string(),
        ),
        ..PodParty::default()
    }
}

fn pod_facts(object: &Value) -> PodFacts {
    let status = |field: &str| {
        object
            .pointer(&format!("/status/{field}"))
            .and_then(Value::as_str)
    };
    let ips = |list: &str| {
        let ips = array(object, list).filter_map(|entry| text(entry, "ip"));
        ips.collect::<Vec<_>>()
    };
    PodFacts {
        host_network: object.pointer("/spec/hostNetwork") == Some(&Value::Bool(true)),
        addresses: addresses(status("podIP").into_iter().chain(ips("/status/podIPs"))),
        node_addresses: addresses(status("hostIP").into_iter().chain(ips("/status/hostIPs"))),
    }
}
