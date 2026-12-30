//! Why a Service, an Ingress or an HTTPRoute does not answer: the way of a request, from the
//! Ingress, or the Gateway and its HTTPRoute, to the Service, its EndpointSlices and its
//! Pods, and where it stops.
//!
//! # What the UI receives
//!
//! While the detail of one of them is open, the host reads what stands on that way and sends
//! [`crate::Event::ReachUpdated`] with a [`ReachState`]. The UI asks for nothing.
//!
//! # What it says, and what it does not
//!
//! - [`Reach::breaks`] is in the order of what matters: the first one is where a request
//!   stops, the others are other leads. A break is [`ReachBreak::certain`] when what the
//!   cluster says proves it, a lead otherwise.
//! - No request is ever sent to the Service: without a break, nothing proves that it
//!   answers.
//! - A step that could not be read says so ([`ChainRead`]) and proves nothing; the others
//!   stay.
//! - A TLS Secret is a name and whether it exists, never more.

use serde::{Deserialize, Serialize};

use crate::key::{Kind, ObjectKey};
use crate::resources::ResourceId;
use crate::resources::cert_manager::ChainRead;
use crate::rows::Severity;
use crate::time::UnixMillis;

/// Most Services of one Ingress or HTTPRoute that are followed; [`Reach::more_services`] counts the
/// others.
pub const MAX_SERVICES: usize = 10;

/// Most TLS Secrets of one Ingress that are looked for.
pub const MAX_TLS_SECRETS: usize = 10;

/// Most Pods named for one Service.
pub const MAX_PODS: usize = 20;

/// Most NetworkPolicies named for one Service.
pub const MAX_POLICIES: usize = 10;

/// Most routes of one Ingress or HTTPRoute listed; [`IngressHop::more_routes`] and
/// [`RouteHop::more_routes`] count the others.
pub const MAX_ROUTES: usize = 20;

/// Most Gateways of one HTTPRoute that are followed; [`RouteHop::more_gateways`] counts the
/// others.
pub const MAX_GATEWAYS: usize = 3;

/// Most listeners of one Gateway named.
pub const MAX_LISTENERS: usize = 20;

/// The group of the Gateway API.
pub const GATEWAY_GROUP: &str = "gateway.networking.k8s.io";

/// The id of the Services kind.
pub fn services() -> ResourceId {
    ResourceId::of("", "services")
}

/// The id of the Ingresses kind.
pub fn ingresses() -> ResourceId {
    ResourceId::of("networking.k8s.io", "ingresses")
}

/// The id of the IngressClasses kind.
pub fn ingress_classes() -> ResourceId {
    ResourceId::of("networking.k8s.io", "ingressclasses")
}

/// The id of the EndpointSlices kind.
pub fn endpoint_slices() -> ResourceId {
    ResourceId::of("discovery.k8s.io", "endpointslices")
}

/// The id of the HTTPRoutes kind.
pub fn http_routes() -> ResourceId {
    ResourceId::of(GATEWAY_GROUP, "httproutes")
}

/// The id of the Gateways kind.
pub fn gateways() -> ResourceId {
    ResourceId::of(GATEWAY_GROUP, "gateways")
}

/// The id of the GatewayClasses kind.
pub fn gateway_classes() -> ResourceId {
    ResourceId::of(GATEWAY_GROUP, "gatewayclasses")
}

/// The id of the ReferenceGrants kind.
pub fn reference_grants() -> ResourceId {
    ResourceId::of(GATEWAY_GROUP, "referencegrants")
}

/// Whether the way of a request is followed from an object of `kind`: a Service, an Ingress
/// or an HTTPRoute.
pub fn has_reach(kind: Kind) -> bool {
    matches!(kind, Kind::Resource(id)
        if id == services() || id == ingresses() || id == http_routes())
}

/// Where the reading of the way of a request stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ReachState {
    /// It is being read for the first time.
    Reading,
    /// It was read.
    Read {
        /// What it says.
        reach: Box<Reach>,
    },
    /// The object itself cannot be read: nothing can be followed.
    Unread {
        /// Why (never [`ChainRead::Listed`]).
        read: ChainRead,
    },
    /// The object does not exist any more.
    Gone,
}

/// The way of a request, as read at one moment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reach {
    /// The Service, the Ingress or the HTTPRoute the way starts from.
    pub start: ObjectKey,
    /// When it was read.
    pub read_at: UnixMillis,
    /// The Ingress, when the way starts from one.
    pub ingress: Option<IngressHop>,
    /// The HTTPRoute and its Gateways, when the way starts from one.
    pub route: Option<RouteHop>,
    /// The Service, or the Services of the Ingress or of the HTTPRoute, at most
    /// [`MAX_SERVICES`].
    pub services: Vec<ServiceHop>,
    /// How many more Services the Ingress or the HTTPRoute sends to.
    pub more_services: u32,
    /// Where a request stops, then the other leads.
    pub breaks: Vec<ReachBreak>,
}

impl Reach {
    /// Whether a request certainly meets a problem, or met one when the list of Pods was last
    /// read: what lights the dot of the Why tab. Neither another lead nor a workload scaled to
    /// 0 on purpose is one.
    pub fn fails(&self) -> bool {
        self.breaks
            .iter()
            .any(|found| found.was_proven() && found.gravity != BreakGravity::Expected)
    }

    /// How every step of the way was read, in the order of the way.
    pub fn reads(&self) -> impl Iterator<Item = &ChainRead> {
        let ingress = self.ingress.iter().flat_map(|ingress| {
            ingress
                .class_read
                .iter()
                .chain(ingress.tls.iter().map(|tls| &tls.read))
        });
        let gateways = self
            .route
            .iter()
            .flat_map(|route| &route.gateways)
            .flat_map(|gateway| std::iter::once(&gateway.read).chain(&gateway.class_read));
        ingress
            .chain(gateways)
            .chain(self.services.iter().flat_map(ServiceHop::reads))
    }

    /// The routes of the Ingress or of the HTTPRoute, and how many more there are; `None` for
    /// a Service.
    pub fn routes(&self) -> Option<(&[Route], u32)> {
        let ingress = self.ingress.as_ref();
        let route = self.route.as_ref();
        ingress
            .map(|hop| (hop.routes.as_slice(), hop.more_routes))
            .or_else(|| route.map(|hop| (hop.routes.as_slice(), hop.more_routes)))
    }
}

/// How bad a break is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BreakGravity {
    /// A request cannot get through.
    Critical,
    /// A part of the requests is concerned, or it is only a lead.
    Attention,
    /// Somebody wanted it so (a workload scaled to 0): said, not a problem.
    Expected,
}

/// One place where a request stops, or may stop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReachBreak {
    /// What is wrong there.
    pub what: BreakKind,
    /// How bad.
    pub gravity: BreakGravity,
    /// Proven by what the cluster says; `false`: a lead.
    pub certain: bool,
    /// A lead only because the list of Pods it comes from is old: it is as bad as when that
    /// list was read (rule W3).
    pub dated: bool,
    /// The Service it is about: its index in [`Reach::services`]; `None` for the Ingress or
    /// the HTTPRoute itself, and for a Gateway.
    pub service: Option<usize>,
    /// The Gateway it is about: its index in [`RouteHop::gateways`].
    pub gateway: Option<usize>,
}

impl ReachBreak {
    /// Whether it is proven, or was when the list of Pods was last read.
    pub fn was_proven(&self) -> bool {
        self.certain || self.dated
    }
}

/// What a controller of the Gateway API says of an object, in one of its conditions.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Verdict {
    /// The type of the condition (`Accepted`).
    pub condition: String,
    /// Its reason (`NotAllowedByListeners`).
    pub reason: String,
    /// Its message, as the controller wrote it.
    pub message: String,
}

/// What is wrong at one place of the way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "break", rename_all = "snake_case")]
pub enum BreakKind {
    /// The IngressClass the Ingress names does not exist: no controller takes it.
    ClassMissing {
        /// Its name.
        class: String,
    },
    /// The Ingress names no class and the cluster has no default one.
    NoClass,
    /// The Ingress has no address yet.
    NoIngressAddress,
    /// A TLS Secret of the Ingress does not exist.
    TlsSecretMissing {
        /// Its name.
        secret: String,
    },
    /// The HTTPRoute names no parent: no request comes in through it.
    NoGateway,
    /// The Gateway does not exist.
    GatewayMissing,
    /// The GatewayClass of the Gateway does not exist: no controller takes it.
    GatewayClassMissing {
        /// Its name.
        class: String,
    },
    /// The controller says that the Gateway itself is not ready (`Accepted` or `Programmed`
    /// is `False`).
    GatewayNotReady {
        /// What it says.
        verdict: Verdict,
    },
    /// The controller says that a listener the HTTPRoute comes in through is not ready.
    ListenerNotReady {
        /// The name of the listener.
        listener: String,
        /// What it says.
        verdict: Verdict,
    },
    /// The Gateway does not accept the HTTPRoute (`Accepted` is `False`).
    RouteNotAccepted {
        /// What its controller says.
        verdict: Verdict,
    },
    /// The status of the HTTPRoute says nothing yet of the Gateway: no controller has looked
    /// at it, or none runs.
    RouteUnanswered,
    /// A backend of the HTTPRoute cannot be used (`ResolvedRefs` is `False`), and what was
    /// read does not already say which.
    BackendRefused {
        /// What the controller says.
        verdict: Verdict,
    },
    /// The controller left some rules of the HTTPRoute out (`PartiallyInvalid`).
    RulesLeftOut {
        /// What it says.
        verdict: Verdict,
    },
    /// Rules of the HTTPRoute have neither a backend nor a redirect.
    NoBackend,
    /// The Service is in another namespace, where no ReferenceGrant lets the HTTPRoute use
    /// it.
    NotGranted,
    /// The Service the Ingress or the HTTPRoute sends to does not exist.
    ServiceMissing,
    /// The Ingress or the HTTPRoute asks for a port the Service does not have.
    PortMissing {
        /// The port asked for: a name or a number.
        port: String,
    },
    /// A LoadBalancer Service has no external address yet.
    NoExternalAddress,
    /// The selector of the Service matches no Pod ([`PodsHop::near`] says which label
    /// differs when one does).
    NoPodSelected,
    /// The workload whose Pods the Service selects is scaled to 0.
    ScaledToZero {
        /// The workload.
        workload: WorkloadHop,
    },
    /// The workload whose Pods the Service selects wants Pods and has none.
    NoPodCreated {
        /// The workload.
        workload: WorkloadHop,
    },
    /// No selected Pod is ready.
    NoPodReady,
    /// A port of the Service goes to a port name that no selected Pod declares.
    TargetPortUnknown {
        /// The port of the Service.
        port: u16,
        /// The name asked for.
        target: String,
    },
    /// A port of the Service goes to a number that no selected Pod declares, though they
    /// declare others: a lead only, since a container may listen without declaring it.
    TargetPortUndeclared {
        /// The port of the Service.
        port: u16,
        /// The number asked for.
        target: String,
    },
    /// The EndpointSlices of the Service hold no ready address.
    NoEndpoint,
}

/// The Ingress a request comes in through.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct IngressHop {
    /// `spec.ingressClassName`, or the older `kubernetes.io/ingress.class` annotation.
    pub class: Option<String>,
    /// Where the class came from an annotation: no IngressClass has to exist for it.
    pub class_annotation: bool,
    /// How the IngressClass was read; `None` when there was nothing to read.
    pub class_read: Option<ChainRead>,
    /// The default class of the cluster, when the Ingress names none.
    pub default_class: Option<String>,
    /// `status.loadBalancer.ingress`, joined.
    pub addresses: String,
    /// Its routes, in the order of the spec, at most [`MAX_ROUTES`].
    pub routes: Vec<Route>,
    /// How many more routes it has.
    pub more_routes: u32,
    /// Its TLS Secrets, at most [`MAX_TLS_SECRETS`].
    pub tls: Vec<TlsHop>,
}

/// The HTTPRoute a request follows, and the Gateways it comes in through.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RouteHop {
    /// Its Gateways, in the order of `spec.parentRefs`, at most [`MAX_GATEWAYS`].
    pub gateways: Vec<GatewayHop>,
    /// How many more Gateways it names.
    pub more_gateways: u32,
    /// Its parents that are not a Gateway (`Service shop/web`, for a mesh): named, not
    /// followed.
    pub other_parents: Vec<String>,
    /// Its routes, in the order of the spec, at most [`MAX_ROUTES`].
    pub routes: Vec<Route>,
    /// How many more routes it has.
    pub more_routes: u32,
}

/// One Gateway of an HTTPRoute.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayHop {
    /// The Gateway.
    pub key: ObjectKey,
    /// How it was read ([`ChainRead::Listed`]: the cluster answered).
    pub read: ChainRead,
    /// Whether it exists, once the cluster answered.
    pub exists: bool,
    /// `spec.gatewayClassName`.
    pub class: String,
    /// How its GatewayClass was read; `None`: a controller answered for the Gateway, so
    /// nothing was asked.
    pub class_read: Option<ChainRead>,
    /// Its controller says that it is ready (`Programmed`).
    pub programmed: bool,
    /// `status.addresses`, joined.
    pub addresses: String,
    /// The listeners the HTTPRoute asks for, by name or by port; empty: any of them.
    pub asked: Vec<String>,
    /// Its listeners (`https 443/HTTPS *.example.com`), at most [`MAX_LISTENERS`].
    pub listeners: Vec<String>,
    /// It accepted the HTTPRoute.
    pub accepted: bool,
}

/// One route of an Ingress or of an HTTPRoute.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Route {
    /// Host and path (`shop.example.com/api`, `*` without a host), then what else an
    /// HTTPRoute asks of a request (`(GET, header x-canary)`): a header by its name only.
    pub from: String,
    /// Where it goes.
    pub to: RouteTo,
}

/// Where a route goes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "to", rename_all = "snake_case")]
pub enum RouteTo {
    /// A Service.
    Service {
        /// Its namespace.
        namespace: String,
        /// Its name.
        name: String,
        /// The port asked for, a name or a number.
        port: Option<String>,
        /// Its weight, when it is not alone or gets nothing.
        weight: Option<u32>,
    },
    /// Something that is not a Service: named, not followed.
    Other {
        /// Its kind and its name (`InferencePool llm`), when the spec gives them.
        name: Option<String>,
    },
    /// The Gateway answers with a redirect.
    Redirect,
    /// Nothing: neither a backend nor a redirect.
    Nothing,
}

/// One TLS Secret of an Ingress.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TlsHop {
    /// The name of the Secret.
    pub secret: String,
    /// How it was looked for ([`ChainRead::Listed`]: the cluster answered).
    pub read: ChainRead,
    /// Whether it exists, once the cluster answered.
    pub exists: bool,
}

/// What a Service sends its requests to.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "backing", rename_all = "snake_case")]
pub enum Backing {
    /// The Pods its selector matches.
    #[default]
    Selector,
    /// It has no selector: something else writes its addresses.
    Manual,
    /// It is a DNS alias.
    ExternalName {
        /// `spec.externalName`.
        host: String,
    },
}

/// One Service on the way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceHop {
    /// The Service.
    pub key: ObjectKey,
    /// How it was read ([`ChainRead::Listed`]: the cluster answered).
    pub read: ChainRead,
    /// Whether it exists, once the cluster answered.
    pub exists: bool,
    /// `spec.type`.
    pub service_type: String,
    /// `clusterIP: None`: its name gives the addresses of the Pods.
    pub headless: bool,
    /// What it sends its requests to.
    pub backing: Backing,
    /// `spec.selector`, as kubectl writes it (`app=web,tier=front`).
    pub selector: String,
    /// `publishNotReadyAddresses`: a Pod that is not ready gets requests too.
    pub publishes_not_ready: bool,
    /// Its ports.
    pub ports: Vec<PortHop>,
    /// The ports the Ingress or the HTTPRoute asks for, once each.
    pub asked: Vec<String>,
    /// Every rule of the HTTPRoute gives it the weight 0: it gets no request, so nothing
    /// that is wrong behind it stops one.
    pub idle: bool,
    /// How the ReferenceGrants of its namespace were read; `None`: it is in the namespace of
    /// the HTTPRoute, or no HTTPRoute sends to it.
    pub grants_read: Option<ChainRead>,
    /// Its Pods.
    pub pods: PodsHop,
    /// Its EndpointSlices.
    pub slices: SlicesHop,
    /// How the workloads were read, when no Pod was selected; `None`: not asked.
    pub workloads_read: Option<ChainRead>,
    /// The NetworkPolicies that select its Pods: to check, never a cause.
    pub policies: PoliciesHop,
}

impl ServiceHop {
    /// A Service of which nothing is known but how its read went.
    pub fn unread(key: ObjectKey, read: ChainRead) -> ServiceHop {
        ServiceHop {
            key,
            read,
            exists: false,
            service_type: String::new(),
            headless: false,
            backing: Backing::Selector,
            selector: String::new(),
            publishes_not_ready: false,
            ports: Vec::new(),
            asked: Vec::new(),
            idle: false,
            grants_read: None,
            pods: PodsHop::default(),
            slices: SlicesHop::default(),
            workloads_read: None,
            policies: PoliciesHop::default(),
        }
    }

    /// How the Service, then each step behind it, was read: only the Service itself when it
    /// could not be, or does not exist.
    pub fn reads(&self) -> impl Iterator<Item = &ChainRead> {
        let behind = self
            .exists
            .then_some([&self.slices.read, &self.policies.read]);
        let pods = (self.exists && self.backing == Backing::Selector).then_some(&self.pods.read);
        std::iter::once(&self.read)
            .chain(&self.grants_read)
            .chain(behind.into_iter().flatten())
            .chain(pods)
            .chain(&self.workloads_read)
    }
}

/// One port of a Service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortHop {
    /// Its name.
    pub name: Option<String>,
    /// Its number.
    pub port: u16,
    /// `TCP`, `UDP` or `SCTP`.
    pub protocol: String,
    /// `targetPort`: a name or a number.
    pub target: String,
    /// The target is a name.
    pub by_name: bool,
    /// How many of the selected Pods declare the target.
    pub declared_by: u32,
}

/// The Pods of a Service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PodsHop {
    /// Whether the app follows the Pods of the namespace.
    pub read: ChainRead,
    /// Their list is live; `false`: it may be out of date, and what it says is a lead.
    pub live: bool,
    /// How many Pods of the namespace run (those that ended are left out).
    pub in_namespace: u32,
    /// How many the selector matches.
    pub selected: u32,
    /// How many of them are ready.
    pub ready: u32,
    /// How many Pods the selector matches that have ended: they get nothing.
    pub ended: u32,
    /// The selected Pods that are not ready, at most [`MAX_PODS`], the worst first.
    pub not_ready: Vec<PodHop>,
    /// The names of the ready ones, at most [`MAX_PODS`].
    pub ready_pods: Vec<ObjectKey>,
    /// The ports the selected Pods declare, once each (`web 8080/TCP`).
    pub declared: Vec<String>,
    /// The Pods that match all the selector but one label.
    pub near: Option<NearHop>,
}

impl Default for PodsHop {
    fn default() -> Self {
        PodsHop {
            read: ChainRead::Loading,
            live: false,
            in_namespace: 0,
            selected: 0,
            ready: 0,
            ended: 0,
            not_ready: Vec::new(),
            ready_pods: Vec::new(),
            declared: Vec::new(),
            near: None,
        }
    }
}

/// One Pod that gets no request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PodHop {
    /// The Pod.
    pub key: ObjectKey,
    /// Its status, as `kubectl get pods` shows it.
    pub status: String,
    /// How bad.
    pub severity: Severity,
}

/// The Pods that match every label of a selector but one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NearHop {
    /// The label that differs.
    pub label: String,
    /// What the selector asks for.
    pub wanted: String,
    /// What the Pods have; `None`: they do not have the label.
    pub found: Option<String>,
    /// The Pods, at most [`MAX_PODS`].
    pub pods: Vec<ObjectKey>,
    /// How many there are.
    pub count: u32,
}

/// The EndpointSlices of a Service: the addresses a request really goes to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlicesHop {
    /// How they were read.
    pub read: ChainRead,
    /// Their names.
    pub names: Vec<String>,
    /// How many ready addresses they hold.
    pub ready: u32,
    /// How many that are not ready.
    pub not_ready: u32,
}

impl Default for SlicesHop {
    fn default() -> Self {
        SlicesHop {
            read: ChainRead::Loading,
            names: Vec::new(),
            ready: 0,
            not_ready: 0,
        }
    }
}

/// A workload whose Pods a Service selects.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkloadHop {
    /// The workload.
    pub key: ObjectKey,
    /// Its kind (`Deployment`).
    pub kind_name: String,
    /// `spec.replicas`.
    pub replicas: u32,
}

/// The NetworkPolicies that select the Pods of a Service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PoliciesHop {
    /// How they were read.
    pub read: ChainRead,
    /// Those that limit what comes in, at most [`MAX_POLICIES`].
    pub names: Vec<String>,
    /// How many more there are.
    pub more: u32,
}

impl Default for PoliciesHop {
    fn default() -> Self {
        PoliciesHop {
            read: ChainRead::Loading,
            names: Vec::new(),
            more: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_way_starts_from_a_service_an_ingress_or_an_http_route() {
        for start in [services(), ingresses(), http_routes()] {
            assert!(has_reach(Kind::Resource(start)));
        }
        for kind in [
            Kind::Pod,
            Kind::Resource(endpoint_slices()),
            Kind::Resource(ingress_classes()),
            Kind::Resource(gateways()),
            Kind::Resource(ResourceId::of(GATEWAY_GROUP, "grpcroutes")),
            // The Service of Knative is another kind.
            Kind::Resource(ResourceId::of("serving.knative.dev", "services")),
        ] {
            assert!(!has_reach(kind), "{kind:?}");
        }
    }

    #[test]
    fn only_a_proven_problem_lights_the_dot() {
        let key = ObjectKey::namespaced(Kind::Resource(services()), "shop", "web");
        let reach = |gravity: BreakGravity, certain: bool| Reach {
            start: key.clone(),
            read_at: 1,
            ingress: None,
            route: None,
            services: vec![ServiceHop::unread(key.clone(), ChainRead::Listed)],
            more_services: 0,
            breaks: vec![ReachBreak {
                what: BreakKind::NoPodReady,
                gravity,
                certain,
                dated: false,
                service: Some(0),
                gateway: None,
            }],
        };
        assert!(reach(BreakGravity::Critical, true).fails());
        assert!(reach(BreakGravity::Attention, true).fails());
        assert!(!reach(BreakGravity::Critical, false).fails());
        assert!(!reach(BreakGravity::Expected, true).fails());
        let state = ReachState::Read {
            reach: Box::new(reach(BreakGravity::Critical, true)),
        };
        let json = serde_json::to_string(&state).unwrap_or_default();
        assert_eq!(serde_json::from_str::<ReachState>(&json).ok(), Some(state));
    }
}
