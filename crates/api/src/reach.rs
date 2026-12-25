//! Why a Service or an Ingress does not answer: the way of a request, from the Ingress to
//! the Service, its EndpointSlices and its Pods, and where it stops.
//!
//! # What the UI receives
//!
//! While the detail of a Service or of an Ingress is open, the host reads what stands on
//! that way and sends [`crate::Event::ReachUpdated`] with a [`ReachState`]. The UI asks for
//! nothing.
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

/// Most Services of one Ingress that are followed; [`Reach::more_services`] counts the
/// others.
pub const MAX_SERVICES: usize = 10;

/// Most TLS Secrets of one Ingress that are looked for.
pub const MAX_TLS_SECRETS: usize = 10;

/// Most Pods named for one Service.
pub const MAX_PODS: usize = 20;

/// Most NetworkPolicies named for one Service.
pub const MAX_POLICIES: usize = 10;

/// Most routes of one Ingress listed; [`IngressHop::more_routes`] counts the others.
pub const MAX_ROUTES: usize = 20;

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

/// Whether the way of a request is followed from an object of `kind`: a Service or an
/// Ingress.
pub fn has_reach(kind: Kind) -> bool {
    matches!(kind, Kind::Resource(id) if id == services() || id == ingresses())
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
    /// The Service or the Ingress itself cannot be read: nothing can be followed.
    Unread {
        /// Why (never [`ChainRead::Listed`]).
        read: ChainRead,
    },
    /// The Service or the Ingress does not exist any more.
    Gone,
}

/// The way of a request, as read at one moment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reach {
    /// The Service or the Ingress the way starts from.
    pub start: ObjectKey,
    /// When it was read.
    pub read_at: UnixMillis,
    /// The Ingress, when the way starts from one.
    pub ingress: Option<IngressHop>,
    /// The Service, or the Services of the Ingress, at most [`MAX_SERVICES`].
    pub services: Vec<ServiceHop>,
    /// How many more Services the Ingress sends to.
    pub more_services: u32,
    /// Where a request stops, then the other leads.
    pub breaks: Vec<ReachBreak>,
}

impl Reach {
    /// Whether a request certainly meets a problem: what lights the dot of the Why tab.
    /// Neither a lead nor a workload scaled to 0 on purpose is one.
    pub fn fails(&self) -> bool {
        self.breaks
            .iter()
            .any(|found| found.certain && found.gravity != BreakGravity::Expected)
    }

    /// How every step of the way was read, in the order of the way.
    pub fn reads(&self) -> impl Iterator<Item = &ChainRead> {
        let ingress = self.ingress.iter().flat_map(|ingress| {
            ingress
                .class_read
                .iter()
                .chain(ingress.tls.iter().map(|tls| &tls.read))
        });
        ingress.chain(self.services.iter().flat_map(ServiceHop::reads))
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
    /// The Service it is about: its index in [`Reach::services`]; `None` for the Ingress
    /// itself.
    pub service: Option<usize>,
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
    /// The Service the Ingress sends to does not exist.
    ServiceMissing,
    /// The Ingress asks for a port the Service does not have.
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

/// One route of an Ingress.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Route {
    /// Host and path (`shop.example.com/api`, `*` without a host).
    pub from: String,
    /// The Service it sends to; `None`: the backend is another resource.
    pub service: Option<String>,
    /// The port it asks for, a name or a number.
    pub port: Option<String>,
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
    /// The ports the Ingress asks for, once each.
    pub asked: Vec<String>,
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
    fn a_way_starts_from_a_service_or_an_ingress() {
        assert!(has_reach(Kind::Resource(services())));
        assert!(has_reach(Kind::Resource(ingresses())));
        for kind in [
            Kind::Pod,
            Kind::Resource(endpoint_slices()),
            Kind::Resource(ingress_classes()),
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
            services: vec![ServiceHop::unread(key.clone(), ChainRead::Listed)],
            more_services: 0,
            breaks: vec![ReachBreak {
                what: BreakKind::NoPodReady,
                gravity,
                certain,
                service: Some(0),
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
