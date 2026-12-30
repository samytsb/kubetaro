//! Fixture data of the way of a request: an Ingress or an HTTPRoute with its Gateways, its
//! Services, their EndpointSlices and their Pods, whole or broken at one place. Every name, host
//! and address is invented.

use kd_api::reach::{
    Backing, BreakGravity, BreakKind, GATEWAY_GROUP, GatewayHop, IngressHop, NearHop, PodHop,
    PodsHop, PoliciesHop, PortHop, Reach, ReachBreak, ReachState, Route, RouteHop, RouteTo,
    ServiceHop, SlicesHop, TlsHop, Verdict, WorkloadHop, gateways, http_routes, ingresses,
    services,
};
use kd_api::resources::cert_manager::ChainRead;
use kd_api::resources::{KindCategory, ResourceId, ResourceKind};
use kd_api::rows::Severity;
use kd_api::{Kind, ObjectKey};

use super::NOW;
use crate::reach::ReachData;
use crate::source::Fixture;

/// The namespace of every object here.
pub const NAMESPACE: &str = "shop";

/// A Service.
pub fn service(name: &str) -> ObjectKey {
    ObjectKey::namespaced(Kind::Resource(services()), NAMESPACE, name)
}

/// The Ingress.
pub fn ingress() -> ObjectKey {
    ObjectKey::namespaced(Kind::Resource(ingresses()), NAMESPACE, "shop")
}

/// The HTTPRoute.
pub fn http_route() -> ObjectKey {
    ObjectKey::namespaced(Kind::Resource(http_routes()), NAMESPACE, "shop")
}

/// A Gateway of the namespace `infra`, that is ready and took the HTTPRoute.
pub fn gateway(name: &str) -> GatewayHop {
    GatewayHop {
        key: ObjectKey::namespaced(Kind::Resource(gateways()), "infra", name),
        read: ChainRead::Listed,
        exists: true,
        class: "envoy".to_string(),
        class_read: None,
        programmed: true,
        addresses: "203.0.113.10".to_string(),
        asked: Vec::new(),
        listeners: vec![
            "http 80/HTTP".to_string(),
            "https 443/HTTPS *.example.com".to_string(),
        ],
        accepted: true,
    }
}

/// What a controller says.
pub fn verdict(condition: &str, reason: &str, message: &str) -> Verdict {
    Verdict {
        condition: condition.to_string(),
        reason: reason.to_string(),
        message: message.to_string(),
    }
}

/// A Pod.
pub fn pod(name: &str) -> ObjectKey {
    ObjectKey::namespaced(Kind::Pod, NAMESPACE, name)
}

/// A Deployment asking for `replicas`.
pub fn deployment(name: &str, replicas: u32) -> WorkloadHop {
    let kind = Kind::Resource(ResourceId::of("apps", "deployments"));
    WorkloadHop {
        key: ObjectKey::namespaced(kind, NAMESPACE, name),
        kind_name: "Deployment".to_string(),
        replicas,
    }
}

/// A refusal of the cluster.
pub fn refused(verb: &str, resource: &str) -> ChainRead {
    ChainRead::Forbidden {
        verb: verb.to_string(),
        resource: resource.to_string(),
    }
}

/// A Service whose two Pods are ready: port 80 to their port `http`.
pub fn hop(name: &str) -> ServiceHop {
    ServiceHop {
        exists: true,
        service_type: "ClusterIP".to_string(),
        selector: format!("app={name}"),
        ports: vec![PortHop {
            name: Some("web".to_string()),
            port: 80,
            protocol: "TCP".to_string(),
            target: "http".to_string(),
            by_name: true,
            declared_by: 2,
        }],
        pods: PodsHop {
            read: ChainRead::Listed,
            live: true,
            in_namespace: 6,
            selected: 2,
            ready: 2,
            ready_pods: vec![
                pod(&format!("{name}-7d9f6b5c4-2xkqp")),
                pod(&format!("{name}-7d9f6b5c4-9wz4t")),
            ],
            declared: vec!["http 8080/TCP".to_string()],
            ..PodsHop::default()
        },
        slices: SlicesHop {
            read: ChainRead::Listed,
            names: vec![format!("{name}-x7k2p")],
            ready: 2,
            not_ready: 0,
        },
        policies: PoliciesHop {
            read: ChainRead::Listed,
            ..PoliciesHop::default()
        },
        ..ServiceHop::unread(service(name), ChainRead::Listed)
    }
}

/// The same Service with no Pod left.
pub fn without_pods(name: &str) -> ServiceHop {
    let mut hop = hop(name);
    hop.pods = PodsHop {
        read: ChainRead::Listed,
        live: true,
        in_namespace: 6,
        ..PodsHop::default()
    };
    hop.ports[0].declared_by = 0;
    (hop.slices.ready, hop.slices.names) = (0, Vec::new());
    hop.workloads_read = Some(ChainRead::Listed);
    hop
}

/// A Service whose Pods carry `tier=back` where its selector asks for `tier=front`.
pub fn wrong_label(name: &str) -> ServiceHop {
    let mut hop = without_pods(name);
    hop.selector = format!("app={name},tier=front");
    hop.pods.near = Some(NearHop {
        label: "tier".to_string(),
        wanted: "front".to_string(),
        found: Some("back".to_string()),
        pods: vec![
            pod(&format!("{name}-7d9f6b5c4-2xkqp")),
            pod(&format!("{name}-7d9f6b5c4-9wz4t")),
        ],
        count: 2,
    });
    hop
}

/// A Service whose Pods are not ready, the worst one first.
pub fn not_ready(name: &str) -> ServiceHop {
    let mut hop = hop(name);
    let waiting = |pod_name: &str, status: &str, severity| PodHop {
        key: pod(&format!("{name}-7d9f6b5c4-{pod_name}")),
        status: status.to_string(),
        severity,
    };
    hop.pods.ready = 0;
    hop.pods.ready_pods.clear();
    hop.pods.not_ready = vec![
        waiting("2xkqp", "CrashLoopBackOff", Severity::Failing),
        waiting("9wz4t", "Running", Severity::Warning),
    ];
    (hop.slices.ready, hop.slices.not_ready) = (0, 2);
    hop
}

/// One route to a Service of the namespace.
pub fn route(from: &str, service: &str, port: &str, weight: Option<u32>) -> Route {
    Route {
        from: from.to_string(),
        to: RouteTo::Service {
            namespace: NAMESPACE.to_string(),
            name: service.to_string(),
            port: Some(port.to_string()),
            weight,
        },
    }
}

/// The HTTPRoute with these Gateways and these routes.
pub fn route_hop(gateways: Vec<GatewayHop>, routes: Vec<Route>) -> RouteHop {
    RouteHop {
        gateways,
        routes,
        ..RouteHop::default()
    }
}

/// The Ingress with these routes: host and path, Service, port.
pub fn ingress_hop(routes: &[(&str, &str, &str)]) -> IngressHop {
    IngressHop {
        class: Some("nginx".to_string()),
        class_read: Some(ChainRead::Listed),
        addresses: "203.0.113.10".to_string(),
        routes: routes
            .iter()
            .map(|(from, service, port)| route(from, service, port, None))
            .collect(),
        tls: vec![TlsHop {
            secret: "shop-tls".to_string(),
            read: ChainRead::Listed,
            exists: true,
        }],
        ..IngressHop::default()
    }
}

/// A break of the Service at this index, or of the Ingress.
pub fn found(
    what: BreakKind,
    gravity: BreakGravity,
    certain: bool,
    service: Option<usize>,
) -> ReachBreak {
    ReachBreak {
        what,
        gravity,
        certain,
        dated: false,
        service,
        gateway: None,
    }
}

/// `found`, a lead only because the list of Pods is old.
pub fn dated(found: ReachBreak) -> ReachBreak {
    ReachBreak {
        certain: false,
        dated: true,
        ..found
    }
}

/// A break of the Gateway at this index.
pub fn at_gateway(
    what: BreakKind,
    gravity: BreakGravity,
    certain: bool,
    gateway: usize,
) -> ReachBreak {
    ReachBreak {
        gateway: Some(gateway),
        ..found(what, gravity, certain, None)
    }
}

/// A proven break that stops every request of the first Service.
pub fn stopped(what: BreakKind) -> ReachBreak {
    found(what, BreakGravity::Critical, true, Some(0))
}

/// The way to one Service.
pub fn to_service(hop: ServiceHop, breaks: Vec<ReachBreak>) -> Reach {
    Reach {
        start: hop.key.clone(),
        read_at: NOW,
        ingress: None,
        route: None,
        services: vec![hop],
        more_services: 0,
        breaks,
    }
}

/// The way from the Ingress.
pub fn from_ingress(hop: IngressHop, services: Vec<ServiceHop>, breaks: Vec<ReachBreak>) -> Reach {
    Reach {
        start: ingress(),
        read_at: NOW,
        ingress: Some(hop),
        route: None,
        services,
        more_services: 0,
        breaks,
    }
}

/// The way from the HTTPRoute.
pub fn from_route(hop: RouteHop, services: Vec<ServiceHop>, breaks: Vec<ReachBreak>) -> Reach {
    Reach {
        start: http_route(),
        read_at: NOW,
        ingress: None,
        route: Some(hop),
        services,
        more_services: 0,
        breaks,
    }
}

/// Serves the Services, their EndpointSlices, the Ingresses and the kinds of the Gateway API in
/// `fixture`, listable and watchable: their sidebar entries and the name of their kind show.
pub fn serve(fixture: &mut Fixture) {
    let kind = |id, name: &str, group: &str, plural: &str| ResourceKind {
        id,
        kind: Kind::Resource(id),
        name: name.to_string(),
        group: group.to_string(),
        version: "v1".to_string(),
        plural: plural.to_string(),
        namespaced: true,
        can_list: true,
        can_watch: true,
        category: KindCategory::Network,
        dedicated_page: false,
    };
    let mut kinds = (*fixture.kinds).clone();
    let group = "networking.k8s.io";
    let slices = ResourceId::of("discovery.k8s.io", "endpointslices");
    kinds.kinds.extend([
        kind(services(), "Service", "", "services"),
        kind(
            slices,
            "EndpointSlice",
            "discovery.k8s.io",
            "endpointslices",
        ),
        kind(ingresses(), "Ingress", group, "ingresses"),
        kind(http_routes(), "HTTPRoute", GATEWAY_GROUP, "httproutes"),
        kind(gateways(), "Gateway", GATEWAY_GROUP, "gateways"),
    ]);
    fixture.kinds = std::sync::Arc::new(kinds);
}

/// What the UI keeps of a way that was read.
pub fn data(reach: Reach) -> ReachData {
    ReachData {
        object: reach.start.clone(),
        state: ReachState::Read {
            reach: Box::new(reach),
        },
    }
}

/// A Service without a selector.
pub fn manual(name: &str) -> ServiceHop {
    let mut hop = hop(name);
    hop.backing = Backing::Manual;
    hop.selector.clear();
    hop.pods = PodsHop::default();
    hop
}
