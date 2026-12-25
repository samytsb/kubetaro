//! What the cluster says of the way of a request, one short read after another. See the
//! rules of [`super`].

use std::collections::{BTreeMap, BTreeSet};

use futures_util::future::{join, join_all, join4};
use http::{HeaderValue, header};
use kd_api::codes::Code;
use kd_api::reach::{
    IngressHop, MAX_ROUTES, MAX_SERVICES, MAX_TLS_SECRETS, PortHop, Route, TlsHop, WorkloadHop,
    ingress_classes, ingresses, services,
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
pub(super) type Step<T> = Result<T, ChainRead>;

/// The reads the cluster refused (403) since the detail opened: each is asked once.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Refusals(BTreeSet<(&'static str, String)>);

impl Refusals {
    /// The refusal to say again instead of asking.
    fn known(&self, verb: &'static str, resource: &str) -> Option<ChainRead> {
        self.0
            .contains(&(verb, resource.to_string()))
            .then(|| forbidden(verb, resource))
    }

    /// Notes a refusal of `step`.
    fn note<T>(&mut self, step: &Step<T>) {
        if let Err(ChainRead::Forbidden { verb, resource }) = step {
            let verb = if verb == "list" { "list" } else { "get" };
            self.0.insert((verb, resource.clone()));
        }
    }
}

/// What the cluster said of the way from one object.
#[derive(Debug, Clone, PartialEq)]
pub struct ReachFacts {
    pub(super) start: ObjectKey,
    pub(super) ingress: Option<IngressFacts>,
    pub(super) services: Vec<ServiceRead>,
    pub(super) more_services: u32,
    /// The addresses of each Service, by name; and whether the list was cut.
    pub(super) slices: Step<(BTreeMap<String, SliceFacts>, bool)>,
    /// The NetworkPolicies that limit what comes in, with what they select.
    pub(super) policies: Step<Vec<(String, Selector)>>,
    /// What was refused, for the next read.
    pub refused: Refusals,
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
    /// The ports the Ingress asks for.
    pub(super) asked: Vec<String>,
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

/// The workloads of a namespace, as read.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkloadFacts {
    /// Each with the labels of its Pod template.
    pub(super) workloads: Vec<(WorkloadHop, BTreeMap<String, String>)>,
    /// Why one of the two lists could not be read.
    pub(super) read: ChainRead,
    /// What was refused, for the next read.
    pub refused: Refusals,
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

/// Reads the way of a request from `start`, a Service or an Ingress. What `refused` holds is
/// not asked again.
pub async fn read(
    transport: &dyn ApiTransport,
    start: &ObjectKey,
    refused: &Refusals,
) -> ReadOutcome {
    let reader = Reader { transport, refused };
    let Some(namespace) = start.namespace.as_deref() else {
        return ReadOutcome::Gone;
    };
    match start.kind {
        Kind::Resource(id) if id == services() => reader.way_of_service(start, namespace).await,
        Kind::Resource(id) if id == ingresses() => reader.way_of_ingress(start, namespace).await,
        _ => ReadOutcome::Gone,
    }
}

/// Reads the Deployments and the StatefulSets of `namespace`: their replicas and the labels
/// of their Pods, and nothing else of them is kept.
pub async fn read_workloads(
    transport: &dyn ApiTransport,
    namespace: &str,
    refused: &Refusals,
) -> WorkloadFacts {
    let reader = Reader { transport, refused };
    let (deployments, stateful_sets) = join(
        reader.workloads(namespace, "deployments", "Deployment"),
        reader.workloads(namespace, "statefulsets", "StatefulSet"),
    )
    .await;
    let mut facts = WorkloadFacts {
        workloads: Vec::new(),
        read: ChainRead::Listed,
        refused: refused.clone(),
    };
    for step in [stateful_sets, deployments] {
        facts.refused.note(&step);
        match step {
            Ok(found) => facts.workloads.extend(found),
            Err(read) => facts.read = read,
        }
    }
    facts
}

fn forbidden(verb: &str, resource: &str) -> ChainRead {
    ChainRead::Forbidden {
        verb: verb.to_string(),
        resource: resource.to_string(),
    }
}

fn spec(kind: Kind, group: &str, plural: &str, namespaced: bool) -> ResourceSpec {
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
fn resource_name(spec: &ResourceSpec) -> String {
    if spec.group.is_empty() {
        spec.plural.clone()
    } else {
        format!("{}.{}", spec.plural, spec.group)
    }
}

struct Reader<'a> {
    transport: &'a dyn ApiTransport,
    refused: &'a Refusals,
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
        let (slices, policies) = join(
            self.slices(namespace, names),
            self.policies(namespace, selects),
        )
        .await;
        let mut refused = self.refused.clone();
        refused.note(&slices);
        refused.note(&policies);
        ReadOutcome::Read(Box::new(ReachFacts {
            start: start.clone(),
            ingress: None,
            services: vec![ServiceRead {
                key: start.clone(),
                asked: Vec::new(),
                step: Ok(Some(service)),
            }],
            more_services: 0,
            slices,
            policies,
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
        let mut hop = ingress_hop(&object);
        let mut wanted: Vec<(String, Vec<String>)> = Vec::new();
        for route in all_routes(&object) {
            let Some(name) = route.service else {
                continue;
            };
            let at = match wanted.iter().position(|(known, _)| *known == name) {
                Some(at) => at,
                None => {
                    wanted.push((name, Vec::new()));
                    wanted.len() - 1
                }
            };
            if let (Some((_, asked)), Some(port)) = (wanted.get_mut(at), route.port)
                && !asked.contains(&port)
            {
                asked.push(port);
            }
        }
        let more_services = count(wanted.len().saturating_sub(MAX_SERVICES));
        wanted.truncate(MAX_SERVICES);
        let names: Vec<&str> = wanted.iter().map(|(name, _)| name.as_str()).collect();
        let secrets: Vec<String> = hop.tls.iter().map(|tls| tls.secret.clone()).collect();
        let (((class_read, class_missing, default_class), tls), found, slices, policies) = join4(
            join(
                self.class(&hop),
                join_all(secrets.iter().map(|name| self.secret(namespace, name))),
            ),
            join_all(names.iter().map(|name| self.service(namespace, name))),
            self.slices(namespace, &names),
            self.policies(namespace, !names.is_empty()),
        )
        .await;
        let mut refused = self.refused.clone();
        refused.note(&slices);
        refused.note(&policies);
        found.iter().for_each(|step| refused.note(step));
        tls.iter().for_each(|step| refused.note(step));
        if let Some(read) = &class_read {
            refused.note::<()>(&Err(read.clone()));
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
        let services = wanted
            .iter()
            .zip(found)
            .map(|((name, asked), step)| ServiceRead {
                key: ObjectKey::namespaced(Kind::Resource(services()), namespace, name),
                asked: asked.clone(),
                step,
            })
            .collect();
        ReadOutcome::Read(Box::new(ReachFacts {
            start: start.clone(),
            ingress: Some(IngressFacts { hop, class_missing }),
            services,
            more_services,
            slices,
            policies,
            refused,
        }))
    }

    /// GETs one object: `None` when it does not exist.
    async fn object(
        &self,
        spec: &ResourceSpec,
        namespace: Option<&str>,
        name: &str,
    ) -> Step<Option<Value>> {
        let resource = resource_name(spec);
        if let Some(read) = self.refused.known("get", &resource) {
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
        if let Some(read) = self.refused.known("get", "secrets") {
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
    async fn list<T: DeserializeOwned>(
        &self,
        spec: &ResourceSpec,
        namespace: Option<&str>,
        params: ListParams,
    ) -> Step<(Vec<T>, bool)> {
        let resource = resource_name(spec);
        if let Some(read) = self.refused.known("list", &resource) {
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

fn count(len: usize) -> u32 {
    u32::try_from(len).unwrap_or(u32::MAX)
}

/// The text at a JSON pointer, safe to show.
fn text(object: &Value, pointer: &str) -> Option<String> {
    object
        .pointer(pointer)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(|text| display_safe(text).into_owned())
}

/// A port of a spec: a name or a number.
fn port_text(value: Option<&Value>) -> Option<(String, bool)> {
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
fn all_routes(object: &Value) -> Vec<Route> {
    let route = |from: String, backend: Option<&Value>| Route {
        from,
        service: backend.and_then(|backend| text(backend, "/service/name")),
        port: backend.and_then(|backend| {
            let port = backend.pointer("/service/port")?;
            port_text(port.get("name"))
                .or_else(|| port_text(port.get("number")))
                .map(|(port, _)| port)
        }),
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

fn ingress_hop(object: &Value) -> IngressHop {
    let annotation = object
        .pointer("/metadata/annotations")
        .and_then(|annotations| annotations.get(CLASS_ANNOTATION))
        .and_then(Value::as_str)
        .map(|class| display_safe(class).into_owned());
    let class = text(object, "/spec/ingressClassName");
    let mut routes = all_routes(object);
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
