//! What the cluster says of the way of a request, one short read after another. See the
//! rules of [`super`].

use std::collections::{BTreeMap, BTreeSet};

use futures_util::future::{join, join_all, join3};
use http::{HeaderValue, header};
use kd_api::codes::Code;
use kd_api::reach::{
    IngressHop, MAX_ROUTES, MAX_SERVICES, MAX_TLS_SECRETS, PortHop, Route, RouteTo, TlsHop,
    WorkloadHop, http_routes, ingress_classes, ingresses, services,
};
use kd_api::resources::ResourceId;
use kd_api::resources::cert_manager::ChainRead;
use kd_api::text::display_safe;
use kd_api::{Kind, ObjectKey};
use kube_core::Request;
use kube_core::params::ListParams;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::gateway::{Grant, RouteFacts};
use super::versions::GatewayVersions;
use crate::kinds::{SERVICE_NAME_LABEL, Selector};
use crate::live::{ApiTransport, HasCode, ResourceSpec, code_for_status};
use crate::watch::{GetOutcome, get_metadata, get_object};

/// The most bytes of one object read.
const MAX_OBJECT_BYTES: usize = 3 * 1024 * 1024;

/// The most bytes of one list read.
const MAX_LIST_BYTES: usize = 32 * 1024 * 1024;

/// EndpointSlices asked for: one holds up to 100 addresses.
const SLICES_LIMIT: u32 = 500;

/// NetworkPolicies asked for.
const POLICIES_LIMIT: u32 = 200;

/// Deployments, then StatefulSets, asked for.
const WORKLOADS_LIMIT: u32 = 500;

/// IngressClasses asked for, to find the default one.
const CLASSES_LIMIT: u32 = 100;

/// One list has this deadline (a GET has its own).
const LIST_DEADLINE: std::time::Duration = std::time::Duration::from_secs(30);

/// The older way to name the class of an Ingress.
const CLASS_ANNOTATION: &str = "kubernetes.io/ingress.class";

/// The annotation of the default IngressClass.
const DEFAULT_CLASS_ANNOTATION: &str = "ingressclass.kubernetes.io/is-default-class";

/// The answer of one step: what it says, or why it could not be read.
pub(crate) type Step<T> = Result<T, ChainRead>;

/// The reads the cluster refused (403) since the detail opened, each with its namespace
/// (`None` for a kind without one): each is asked once.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Refusals(BTreeSet<(&'static str, String, Option<String>)>);

impl Refusals {
    /// The refusal to say again instead of asking.
    pub(crate) fn known(
        &self,
        verb: &'static str,
        resource: &str,
        namespace: Option<&str>,
    ) -> Option<ChainRead> {
        let asked = (verb, resource.to_string(), namespace.map(str::to_string));
        self.0.contains(&asked).then(|| forbidden(verb, resource))
    }

    /// Notes a refusal of `step`, asked in `namespace`.
    pub(super) fn note<T>(&mut self, step: &Step<T>, namespace: Option<&str>) {
        if let Err(read) = step {
            self.note_read(read, namespace);
        }
    }

    /// Notes `read` when it is a refusal.
    pub(crate) fn note_read(&mut self, read: &ChainRead, namespace: Option<&str>) {
        if let ChainRead::Forbidden { verb, resource } = read {
            let verb = if verb == "list" { "list" } else { "get" };
            let asked = (verb, resource.clone(), namespace.map(str::to_string));
            self.0.insert(asked);
        }
    }
}

/// What the cluster said of the way from one object.
#[derive(Debug, Clone, PartialEq)]
pub struct ReachFacts {
    pub(super) start: ObjectKey,
    pub(super) ingress: Option<IngressFacts>,
    pub(super) route: Option<RouteFacts>,
    pub(super) services: Vec<ServiceRead>,
    pub(super) more_services: u32,
    /// What was read in each namespace a Service is in.
    pub(super) spaces: BTreeMap<String, SpaceFacts>,
    /// What was refused, for the next read.
    pub refused: Refusals,
}

/// What was read once in one namespace, for all its Services.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct SpaceFacts {
    /// The addresses of each Service, by name; and whether the list was cut.
    pub(super) slices: Step<(BTreeMap<String, SliceFacts>, bool)>,
    /// The NetworkPolicies that limit what comes in, with what they select.
    pub(super) policies: Step<Vec<(String, Selector)>>,
    /// The ReferenceGrants, and whether the list was cut; `None`: none is needed.
    pub(super) grants: Option<Step<(Vec<Grant>, bool)>>,
}

/// What stands behind the start: its Services, and what was read in their namespaces.
pub(super) struct Behind {
    pub(super) services: Vec<ServiceRead>,
    pub(super) more_services: u32,
    pub(super) spaces: BTreeMap<String, SpaceFacts>,
}

/// One Service an Ingress or an HTTPRoute sends to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Wanted {
    namespace: String,
    name: String,
    /// The ports asked for, once each.
    asked: Vec<String>,
    /// Nothing is sent to it: its weight is 0 everywhere.
    idle: bool,
}

/// Adds one backend to the Services `wanted`: a Service is followed once, whatever the
/// number of routes to it. What a backend of weight 0 asks for counts only while nothing
/// else is sent to its Service.
pub(super) fn want(
    wanted: &mut Vec<Wanted>,
    namespace: &str,
    name: &str,
    port: Option<String>,
    idle: bool,
) {
    let at = wanted
        .iter()
        .position(|known| known.namespace == namespace && known.name == name);
    let Some(known) = at.and_then(|at| wanted.get_mut(at)) else {
        wanted.push(Wanted {
            namespace: namespace.to_string(),
            name: name.to_string(),
            asked: port.into_iter().collect(),
            idle,
        });
        return;
    };
    match (known.idle, idle) {
        (false, true) => return,
        (true, false) => {
            known.idle = false;
            known.asked.clear();
        }
        _ => {}
    }
    if let Some(port) = port
        && !known.asked.contains(&port)
    {
        known.asked.push(port);
    }
}

/// An Ingress as read.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct IngressFacts {
    pub(super) hop: IngressHop,
    /// The class it names was looked for and does not exist.
    pub(super) class_missing: bool,
}

/// One Service as read.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ServiceRead {
    pub(super) key: ObjectKey,
    /// The ports the Ingress or the HTTPRoute asks for.
    pub(super) asked: Vec<String>,
    /// Nothing is sent to it: its weight is 0 everywhere.
    pub(super) idle: bool,
    /// `None`: it does not exist.
    pub(super) step: Step<Option<ServiceFacts>>,
}

/// The fields of a Service this module reads.
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct ServiceFacts {
    pub(super) service_type: String,
    pub(super) headless: bool,
    pub(super) external_name: Option<String>,
    pub(super) selector: Vec<(String, String)>,
    pub(super) publishes_not_ready: bool,
    pub(super) ports: Vec<PortHop>,
    /// A LoadBalancer without an address.
    pub(super) pending_address: bool,
}

/// The addresses of one Service.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct SliceFacts {
    pub(super) names: Vec<String>,
    /// What is behind each address (a Pod, else the address), and whether it is ready.
    pub(super) targets: BTreeMap<String, bool>,
}

/// The workloads of some namespaces, as read.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkloadFacts {
    pub(super) spaces: BTreeMap<String, SpaceWorkloads>,
    /// What was refused, for the next read.
    pub refused: Refusals,
}

impl WorkloadFacts {
    /// Whether the workloads of `namespace` were asked for.
    pub fn holds(&self, namespace: &str) -> bool {
        self.spaces.contains_key(namespace)
    }
}

/// The workloads of one namespace.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct SpaceWorkloads {
    /// Each with the labels of its Pod template.
    pub(super) workloads: Vec<(WorkloadHop, BTreeMap<String, String>)>,
    /// Why one of the two lists could not be read.
    pub(super) read: ChainRead,
}

/// How a read ended.
#[derive(Debug, Clone, PartialEq)]
pub enum ReadOutcome {
    /// It was read; a step inside can have failed.
    Read(Box<ReachFacts>),
    /// The start does not exist.
    Gone,
    /// The start cannot be read.
    Unread(ChainRead),
}

/// Reads the way of a request from `start`, a Service, an Ingress or an HTTPRoute, whose
/// kinds the cluster serves in `versions`. What `refused` holds is not asked again.
pub async fn read(
    transport: &dyn ApiTransport,
    start: &ObjectKey,
    versions: &GatewayVersions,
    refused: &Refusals,
) -> ReadOutcome {
    let reader = Reader { transport, refused };
    let Some(namespace) = start.namespace.as_deref() else {
        return ReadOutcome::Gone;
    };
    match start.kind {
        Kind::Resource(id) if id == services() => reader.way_of_service(start, namespace).await,
        Kind::Resource(id) if id == ingresses() => reader.way_of_ingress(start, namespace).await,
        Kind::Resource(id) if id == http_routes() => {
            reader.way_of_route(start, namespace, versions).await
        }
        _ => ReadOutcome::Gone,
    }
}

/// Reads the Deployments and the StatefulSets of `namespaces`: their replicas and the labels
/// of their Pods, and nothing else of them is kept.
pub async fn read_workloads(
    transport: &dyn ApiTransport,
    namespaces: &[String],
    refused: &Refusals,
) -> WorkloadFacts {
    let reader = Reader { transport, refused };
    let found = join_all(namespaces.iter().map(|namespace| {
        join(
            reader.workloads(namespace, "deployments", "Deployment"),
            reader.workloads(namespace, "statefulsets", "StatefulSet"),
        )
    }))
    .await;
    let mut facts = WorkloadFacts {
        spaces: BTreeMap::new(),
        refused: refused.clone(),
    };
    for (namespace, (deployments, stateful_sets)) in namespaces.iter().zip(found) {
        let mut space = SpaceWorkloads {
            workloads: Vec::new(),
            read: ChainRead::Listed,
        };
        for step in [stateful_sets, deployments] {
            facts.refused.note(&step, Some(namespace));
            match step {
                Ok(found) => space.workloads.extend(found),
                Err(read) => space.read = read,
            }
        }
        facts.spaces.insert(namespace.clone(), space);
    }
    facts
}

pub(crate) fn forbidden(verb: &str, resource: &str) -> ChainRead {
    ChainRead::Forbidden {
        verb: verb.to_string(),
        resource: resource.to_string(),
    }
}

pub(crate) fn spec(kind: Kind, group: &str, plural: &str, namespaced: bool) -> ResourceSpec {
    ResourceSpec {
        kind,
        group: group.to_string(),
        version: "v1".to_string(),
        plural: plural.to_string(),
        namespaced,
        metadata_only: false,
    }
}

/// `plural.group`, as `kubectl auth can-i` takes it.
pub(crate) fn resource_name(spec: &ResourceSpec) -> String {
    if spec.group.is_empty() {
        spec.plural.clone()
    } else {
        format!("{}.{}", spec.plural, spec.group)
    }
}

/// Asks one thing at a time, and says of each how it ended.
pub(crate) struct Reader<'a> {
    pub(crate) transport: &'a dyn ApiTransport,
    /// What is not asked again.
    pub(crate) refused: &'a Refusals,
}

impl Reader<'_> {
    async fn way_of_service(&self, start: &ObjectKey, namespace: &str) -> ReadOutcome {
        let service = match self.service(namespace, &start.name).await {
            Ok(Some(service)) => service,
            Ok(None) => return ReadOutcome::Gone,
            Err(read) => return ReadOutcome::Unread(read),
        };
        // An alias has no address, and only the Pods of a selector can meet a policy.
        let alias = service.external_name.is_some();
        let names: &[&str] = if alias { &[] } else { &[&start.name] };
        let selects = !alias && !service.selector.is_empty();
        let space = self.space(namespace, names, selects, None).await;
        let mut refused = self.refused.clone();
        space.note(&mut refused, namespace);
        ReadOutcome::Read(Box::new(ReachFacts {
            start: start.clone(),
            ingress: None,
            route: None,
            services: vec![ServiceRead {
                key: start.clone(),
                asked: Vec::new(),
                idle: false,
                step: Ok(Some(service)),
            }],
            more_services: 0,
            spaces: BTreeMap::from([(namespace.to_string(), space)]),
            refused,
        }))
    }

    async fn way_of_ingress(&self, start: &ObjectKey, namespace: &str) -> ReadOutcome {
        let ingress = spec(start.kind, "networking.k8s.io", "ingresses", true);
        let object = match self.object(&ingress, Some(namespace), &start.name).await {
            Ok(Some(object)) => object,
            Ok(None) => return ReadOutcome::Gone,
            Err(read) => return ReadOutcome::Unread(read),
        };
        let mut hop = ingress_hop(&object, namespace);
        let mut wanted: Vec<Wanted> = Vec::new();
        for route in all_routes(&object, namespace) {
            if let RouteTo::Service { name, port, .. } = route.to {
                want(&mut wanted, namespace, &name, port, false);
            }
        }
        let secrets: Vec<String> = hop.tls.iter().map(|tls| tls.secret.clone()).collect();
        let mut refused = self.refused.clone();
        let ((class_read, class_missing, default_class), tls, behind) = join3(
            self.class(&hop),
            join_all(secrets.iter().map(|name| self.secret(namespace, name))),
            self.behind(wanted, None),
        )
        .await;
        behind.note(&mut refused);
        tls.iter()
            .for_each(|step| refused.note(step, Some(namespace)));
        if let Some(read) = &class_read {
            refused.note_read(read, None);
        }
        hop.class_read = class_read;
        hop.default_class = default_class;
        for (hop, step) in hop.tls.iter_mut().zip(tls) {
            match step {
                Ok(exists) => {
                    hop.read = ChainRead::Listed;
                    hop.exists = exists;
                }
                Err(read) => hop.read = read,
            }
        }
        ReadOutcome::Read(Box::new(ReachFacts {
            start: start.clone(),
            ingress: Some(IngressFacts { hop, class_missing }),
            route: None,
            services: behind.services,
            more_services: behind.more_services,
            spaces: behind.spaces,
            refused,
        }))
    }

    /// The Services `wanted`, [`MAX_SERVICES`] at most, and what stands in their namespaces.
    /// `route`: the namespace of the HTTPRoute that sends to them, whose ReferenceGrants are
    /// read in every other one, and the version they are served in.
    pub(super) async fn behind(
        &self,
        mut wanted: Vec<Wanted>,
        route: Option<(&str, &str)>,
    ) -> Behind {
        let more_services = count(wanted.len().saturating_sub(MAX_SERVICES));
        wanted.truncate(MAX_SERVICES);
        let mut names: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for service in &wanted {
            let known = names.entry(&service.namespace).or_default();
            known.push(&service.name);
        }
        let (found, spaces) = join(
            join_all(
                wanted
                    .iter()
                    .map(|service| self.service(&service.namespace, &service.name)),
            ),
            join_all(names.iter().map(|(namespace, names)| {
                let grants = route.filter(|(own, _)| own != namespace);
                self.space(namespace, names, true, grants.map(|(_, version)| version))
            })),
        )
        .await;
        let spaces = names
            .keys()
            .map(|namespace| namespace.to_string())
            .zip(spaces)
            .collect();
        let services = wanted
            .into_iter()
            .zip(found)
            .map(|(service, step)| ServiceRead {
                key: ObjectKey::namespaced(
                    Kind::Resource(services()),
                    &service.namespace,
                    &service.name,
                ),
                asked: service.asked,
                idle: service.idle,
                step,
            })
            .collect();
        Behind {
            services,
            more_services,
            spaces,
        }
    }

    /// What is read once in `namespace` for its Services `names`. `grants`: the version of
    /// the ReferenceGrants, when they matter.
    async fn space(
        &self,
        namespace: &str,
        names: &[&str],
        selects: bool,
        grants: Option<&str>,
    ) -> SpaceFacts {
        let read_grants = async {
            match grants {
                Some(version) => Some(self.grants(namespace, version).await),
                None => None,
            }
        };
        let (slices, policies, grants) = join3(
            self.slices(namespace, names),
            self.policies(namespace, selects),
            read_grants,
        )
        .await;
        SpaceFacts {
            slices,
            policies,
            grants,
        }
    }

    /// GETs one object: `None` when it does not exist.
    pub(crate) async fn object(
        &self,
        spec: &ResourceSpec,
        namespace: Option<&str>,
        name: &str,
    ) -> Step<Option<Value>> {
        let resource = resource_name(spec);
        if let Some(read) = self.refused.known("get", &resource, namespace) {
            return Err(read);
        }
        match get_object(self.transport, spec, namespace, name, MAX_OBJECT_BYTES).await {
            GetOutcome::Found(raw) => {
                serde_json::from_str(raw.json())
                    .map(Some)
                    .map_err(|_| ChainRead::Failed {
                        code: Code::WatchError,
                    })
            }
            GetOutcome::Absent => Ok(None),
            GetOutcome::Forbidden => Err(forbidden("get", &resource)),
            GetOutcome::Failed(failure) => Err(ChainRead::Failed { code: failure.code }),
        }
    }

    async fn service(&self, namespace: &str, name: &str) -> Step<Option<ServiceFacts>> {
        let spec = spec(Kind::Resource(services()), "", "services", true);
        let object = self.object(&spec, Some(namespace), name).await?;
        Ok(object.as_ref().map(service_facts))
    }

    /// Whether a Secret exists: its metadata is asked for, and dropped at once.
    async fn secret(&self, namespace: &str, name: &str) -> Step<bool> {
        if let Some(read) = self.refused.known("get", "secrets", Some(namespace)) {
            return Err(read);
        }
        let spec = ResourceSpec::secrets_metadata();
        match get_metadata(self.transport, &spec, Some(namespace), name).await {
            GetOutcome::Found(_) => Ok(true),
            GetOutcome::Absent => Ok(false),
            GetOutcome::Forbidden => Err(forbidden("get", "secrets")),
            GetOutcome::Failed(failure) => Err(ChainRead::Failed { code: failure.code }),
        }
    }

    /// The class of an Ingress: how it was read, whether the one it names is missing, and
    /// the default one when it names none. A class of the older annotation needs no
    /// IngressClass: nothing is asked.
    async fn class(&self, hop: &IngressHop) -> (Option<ChainRead>, bool, Option<String>) {
        if hop.class_annotation {
            return (None, false, None);
        }
        let spec = spec(
            Kind::Resource(ingress_classes()),
            "networking.k8s.io",
            "ingressclasses",
            false,
        );
        if let Some(class) = &hop.class {
            return match self.object(&spec, None, class).await {
                Ok(found) => (Some(ChainRead::Listed), found.is_none(), None),
                Err(read) => (Some(read), false, None),
            };
        }
        let params = ListParams::default().limit(CLASSES_LIMIT);
        match self.list::<Value>(&spec, None, params).await {
            Ok((classes, _)) => {
                let default = classes.iter().find(|class| {
                    class
                        .pointer("/metadata/annotations")
                        .and_then(|annotations| annotations.get(DEFAULT_CLASS_ANNOTATION))
                        .and_then(Value::as_str)
                        == Some("true")
                });
                let name = default.and_then(|class| text(class, "/metadata/name"));
                (Some(ChainRead::Listed), false, name)
            }
            Err(read) => (Some(read), false, None),
        }
    }

    /// The addresses of the Services `names`, in one list.
    async fn slices(
        &self,
        namespace: &str,
        names: &[&str],
    ) -> Step<(BTreeMap<String, SliceFacts>, bool)> {
        if names.is_empty() {
            return Ok((BTreeMap::new(), false));
        }
        let selector = match names {
            [name] => format!("{SERVICE_NAME_LABEL}={name}"),
            names => format!("{SERVICE_NAME_LABEL} in ({})", names.join(",")),
        };
        let spec = spec(Kind::Owner, "discovery.k8s.io", "endpointslices", true);
        let params = ListParams::default().labels(&selector).limit(SLICES_LIMIT);
        let (slices, cut) = self
            .list::<WireSlice>(&spec, Some(namespace), params)
            .await?;
        let mut found: BTreeMap<String, SliceFacts> = BTreeMap::new();
        for slice in slices {
            let Some(service) = slice.metadata.labels.get(SERVICE_NAME_LABEL) else {
                continue;
            };
            let facts = found.entry(service.clone()).or_default();
            facts
                .names
                .push(display_safe(&slice.metadata.name).into_owned());
            for endpoint in slice.endpoints.unwrap_or_default() {
                // A Pod with an IPv4 and an IPv6 address is in two slices: once.
                let target = endpoint
                    .target_ref
                    .and_then(|target| target.name)
                    .or_else(|| endpoint.addresses.into_iter().next())
                    .unwrap_or_default();
                // No `ready` is to be read as ready.
                let ready = endpoint.conditions.ready.unwrap_or(true);
                *facts.targets.entry(target).or_default() |= ready;
            }
        }
        found.values_mut().for_each(|facts| facts.names.sort());
        Ok((found, cut))
    }

    /// The NetworkPolicies of `namespace` that limit what comes in; nothing is asked when no
    /// Service `selects` Pods.
    async fn policies(&self, namespace: &str, selects: bool) -> Step<Vec<(String, Selector)>> {
        if !selects {
            return Ok(Vec::new());
        }
        let spec = spec(Kind::Owner, "networking.k8s.io", "networkpolicies", true);
        let params = ListParams::default().limit(POLICIES_LIMIT);
        let (policies, _) = self.list::<Value>(&spec, Some(namespace), params).await?;
        Ok(policies
            .iter()
            .filter(|policy| {
                let types = policy
                    .pointer("/spec/policyTypes")
                    .and_then(Value::as_array);
                types.is_none_or(|types| types.iter().any(|kind| kind == "Ingress"))
            })
            .filter_map(|policy| {
                let selector = Selector::from_label_selector(policy.pointer("/spec/podSelector"));
                Some((text(policy, "/metadata/name")?, selector))
            })
            .collect())
    }

    async fn workloads(
        &self,
        namespace: &str,
        plural: &str,
        kind_name: &str,
    ) -> Step<Vec<(WorkloadHop, BTreeMap<String, String>)>> {
        let kind = Kind::Resource(ResourceId::of("apps", plural));
        let spec = spec(kind, "apps", plural, true);
        let params = ListParams::default().limit(WORKLOADS_LIMIT);
        let (workloads, _) = self
            .list::<WireWorkload>(&spec, Some(namespace), params)
            .await?;
        Ok(workloads
            .into_iter()
            .map(|workload| {
                let hop = WorkloadHop {
                    key: ObjectKey::namespaced(kind, namespace, &workload.metadata.name),
                    kind_name: kind_name.to_string(),
                    // Kubernetes writes 1 when nothing is asked.
                    replicas: workload.spec.replicas.unwrap_or(1),
                };
                (hop, workload.spec.template.metadata.labels)
            })
            .collect())
    }

    /// One page of a list, and whether the cluster holds more.
    pub(crate) async fn list<T: DeserializeOwned>(
        &self,
        spec: &ResourceSpec,
        namespace: Option<&str>,
        params: ListParams,
    ) -> Step<(Vec<T>, bool)> {
        let resource = resource_name(spec);
        if let Some(read) = self.refused.known("list", &resource, namespace) {
            return Err(read);
        }
        let failed = |code: Code| ChainRead::Failed { code };
        let mut request = spec
            .collection_path(namespace)
            .ok()
            .and_then(|collection| Request::new(collection).list(&params).ok())
            .ok_or_else(|| failed(Code::WatchError))?;
        request
            .headers_mut()
            .insert(header::ACCEPT, HeaderValue::from_static("application/json"));
        request.headers_mut().remove(header::CONTENT_TYPE);
        let exchange = async {
            let response = self
                .transport
                .send(request)
                .await
                .map_err(|error| failed(error.code()))?;
            let status = response.status();
            if status == http::StatusCode::FORBIDDEN {
                return Err(forbidden("list", &resource));
            }
            if status == http::StatusCode::NOT_FOUND {
                return Err(ChainRead::Unavailable {
                    resource: resource.clone(),
                });
            }
            if !status.is_success() {
                return Err(failed(code_for_status(status).unwrap_or(Code::WatchError)));
            }
            response
                .into_body()
                .collect_limited(MAX_LIST_BYTES)
                .await
                .map_err(|error| failed(error.code()))
        };
        let body = tokio::time::timeout(LIST_DEADLINE, exchange)
            .await
            .unwrap_or(Err(failed(Code::WatchUnreachable)))?;
        let list: WireList<T> =
            serde_json::from_slice(&body).map_err(|_| failed(Code::WatchError))?;
        let cut = list
            .metadata
            .continue_token
            .is_some_and(|token| !token.is_empty());
        Ok((list.items.unwrap_or_default(), cut))
    }
}

impl SpaceFacts {
    /// Notes what was refused in `namespace`.
    fn note(&self, refused: &mut Refusals, namespace: &str) {
        refused.note(&self.slices, Some(namespace));
        refused.note(&self.policies, Some(namespace));
        if let Some(grants) = &self.grants {
            refused.note(grants, Some(namespace));
        }
    }
}

impl Behind {
    /// Notes what was refused behind the start.
    pub(super) fn note(&self, refused: &mut Refusals) {
        for (namespace, space) in &self.spaces {
            space.note(refused, namespace);
        }
        for service in &self.services {
            refused.note(&service.step, service.key.namespace.as_deref());
        }
    }
}

pub(crate) fn count(len: usize) -> u32 {
    u32::try_from(len).unwrap_or(u32::MAX)
}

/// The text at a JSON pointer, safe to show.
pub(crate) fn text(object: &Value, pointer: &str) -> Option<String> {
    object
        .pointer(pointer)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(|text| display_safe(text).into_owned())
}

/// A port of a spec: a name or a number.
pub(super) fn port_text(value: Option<&Value>) -> Option<(String, bool)> {
    match value? {
        Value::Number(number) => Some((number.to_string(), false)),
        Value::String(name) if !name.is_empty() => {
            // Kubernetes takes the number in quotes too.
            Some((
                display_safe(name).into_owned(),
                name.parse::<u16>().is_err(),
            ))
        }
        _ => None,
    }
}

fn service_facts(object: &Value) -> ServiceFacts {
    let service_type = text(object, "/spec/type").unwrap_or_else(|| "ClusterIP".to_string());
    let mut selector: Vec<(String, String)> = object
        .pointer("/spec/selector")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(label, value)| Some((label.clone(), value.as_str()?.to_string())))
        .collect();
    selector.sort();
    let ports = object
        .pointer("/spec/ports")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|port| {
            let number = u16::try_from(port.get("port")?.as_u64()?).ok()?;
            let (target, by_name) = port_text(port.get("targetPort"))
                .filter(|(target, _)| target != "0")
                .unwrap_or_else(|| (number.to_string(), false));
            Some(PortHop {
                name: text(port, "/name"),
                port: number,
                protocol: text(port, "/protocol").unwrap_or_else(|| "TCP".to_string()),
                target,
                by_name,
                declared_by: 0,
            })
        })
        .collect();
    let external_name =
        text(object, "/spec/externalName").filter(|_| service_type == "ExternalName");
    ServiceFacts {
        headless: object.pointer("/spec/clusterIP").and_then(Value::as_str) == Some("None"),
        external_name,
        selector,
        publishes_not_ready: object
            .pointer("/spec/publishNotReadyAddresses")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        ports,
        pending_address: service_type == "LoadBalancer" && addresses(object).is_empty(),
        service_type,
    }
}

/// `status.loadBalancer.ingress`: IPs and host names, joined.
fn addresses(object: &Value) -> String {
    object
        .pointer("/status/loadBalancer/ingress")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| text(entry, "/ip").or_else(|| text(entry, "/hostname")))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Every route of an Ingress, in the order of its spec, the default backend last.
fn all_routes(object: &Value, namespace: &str) -> Vec<Route> {
    let port_of = |backend: &Value| {
        let port = backend.pointer("/service/port")?;
        port_text(port.get("name"))
            .or_else(|| port_text(port.get("number")))
            .map(|(port, _)| port)
    };
    let service = |backend: &Value| {
        Some(RouteTo::Service {
            namespace: namespace.to_string(),
            name: text(backend, "/service/name")?,
            port: port_of(backend),
            weight: None,
        })
    };
    let route = |from: String, backend: Option<&Value>| Route {
        from,
        to: backend
            .and_then(service)
            .unwrap_or(RouteTo::Other { name: None }),
    };
    let mut routes = Vec::new();
    for rule in object
        .pointer("/spec/rules")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let host = text(rule, "/host").unwrap_or_else(|| "*".to_string());
        for path in rule
            .pointer("/http/paths")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let from = format!("{host}{}", text(path, "/path").unwrap_or_default());
            routes.push(route(from, path.get("backend")));
        }
    }
    if let Some(backend) = object.pointer("/spec/defaultBackend") {
        routes.push(route("*".to_string(), Some(backend)));
    }
    routes
}

fn ingress_hop(object: &Value, namespace: &str) -> IngressHop {
    let annotation = object
        .pointer("/metadata/annotations")
        .and_then(|annotations| annotations.get(CLASS_ANNOTATION))
        .and_then(Value::as_str)
        .map(|class| display_safe(class).into_owned());
    let class = text(object, "/spec/ingressClassName");
    let mut routes = all_routes(object, namespace);
    let more_routes = count(routes.len().saturating_sub(MAX_ROUTES));
    routes.truncate(MAX_ROUTES);
    let mut tls: Vec<TlsHop> = Vec::new();
    for secret in object
        .pointer("/spec/tls")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| text(entry, "/secretName"))
    {
        if tls.len() < MAX_TLS_SECRETS && tls.iter().all(|known| known.secret != secret) {
            tls.push(TlsHop {
                secret,
                read: ChainRead::Loading,
                exists: false,
            });
        }
    }
    IngressHop {
        class_annotation: class.is_none() && annotation.is_some(),
        class: class.or(annotation),
        class_read: None,
        default_class: None,
        addresses: addresses(object),
        routes,
        more_routes,
        tls,
    }
}

// ------------------------------------------------------------------ the wire

#[derive(Deserialize)]
struct WireList<T> {
    #[serde(default)]
    metadata: WireListMeta,
    #[serde(default = "Option::default")]
    items: Option<Vec<T>>,
}

#[derive(Default, Deserialize)]
struct WireListMeta {
    #[serde(default, rename = "continue")]
    continue_token: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct WireMeta {
    name: String,
    #[serde(deserialize_with = "nullable")]
    labels: BTreeMap<String, String>,
}

/// `null` is an empty map.
fn nullable<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, String>, D::Error> {
    Ok(Option::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct WireSlice {
    metadata: WireMeta,
    endpoints: Option<Vec<WireEndpoint>>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct WireEndpoint {
    addresses: Vec<String>,
    conditions: WireConditions,
    target_ref: Option<WireTarget>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct WireConditions {
    ready: Option<bool>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct WireTarget {
    name: Option<String>,
}

/// A Deployment or a StatefulSet: only its replicas and the labels of its Pods.
#[derive(Default, Deserialize)]
#[serde(default)]
struct WireWorkload {
    metadata: WireMeta,
    spec: WireWorkloadSpec,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct WireWorkloadSpec {
    replicas: Option<u32>,
    template: WireTemplate,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct WireTemplate {
    metadata: WireMeta,
}
