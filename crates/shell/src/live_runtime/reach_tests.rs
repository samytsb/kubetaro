//! The way of a request to a Service and through a Gateway, from the detail to the cluster, over
//! the in-process fake cluster: opening the detail reads it, a step that is refused leaves the
//! rest, and nothing but `GET`s is sent, none of them to the Service itself.

use http::Method;
use kd_api::reach::{BreakKind, Reach, ReachState, http_routes, services};
use kd_api::resources::cert_manager::ChainRead;
use kd_api::{Command, Event, Kind, ObjectKey};
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use serde_json::json;

use super::protected_tests::{CONTEXT, capture_turn, next_matching, send};
use super::tests::{Fixture, dataset_pods, pods_cluster, start_live, wait_live};

const SERVICE: &str = "/api/v1/namespaces/shop/services/web";
const SLICES: &str = "/apis/discovery.k8s.io/v1/namespaces/shop/endpointslices";
const POLICIES: &str = "/apis/networking.k8s.io/v1/namespaces/shop/networkpolicies";

/// Opens the detail of `key` and waits for its way; only `GET`s are sent for it.
fn opened(server: &FakeApiServer, key: &ObjectKey) -> Reach {
    let fixture = Fixture::new();
    let host = start_live(fixture.config(Some(CONTEXT)), server);
    wait_live(&host, |status| status.connection.identity.is_confirmed());
    send(&host, Command::OpenDetail { key: key.clone() });
    let mut seen = Vec::new();
    let read = next_matching(
        &host,
        &mut seen,
        |event| matches!(event, Event::ReachUpdated { state, .. } if *state != ReachState::Reading),
    );
    let Event::ReachUpdated {
        object,
        state: ReachState::Read { reach },
    } = read
    else {
        panic!("{read:?}");
    };
    assert_eq!(object, *key);
    host.shutdown().expect("host stops");
    for sent in server.requests() {
        // Who am I is a POST, and the only one.
        assert!(
            sent.method == Method::GET || sent.path.contains("selfsubject"),
            "{sent:?}"
        );
        assert!(!sent.path.contains("/proxy"), "{sent:?}");
    }
    *reach
}

#[test]
fn the_detail_of_a_service_follows_a_request_to_its_pods() {
    // Not while another test counts the log lines of its requests.
    let _turn = capture_turn();
    let mut pods = dataset_pods(1);
    pods[0]["metadata"]["namespace"] = json!("shop");
    pods[0]["metadata"]["labels"] = json!({"app": "web", "tier": "back"});
    let server = pods_cluster("jane", &pods);
    let service = json!({"apiVersion": "v1", "kind": "Service",
        "metadata": {"name": "web", "namespace": "shop"},
        "spec": {"type": "ClusterIP", "selector": {"app": "web", "tier": "front"},
            "ports": [{"port": 80, "targetPort": 8080}]}});
    server.always(
        RouteMatch::get(SERVICE),
        FakeResponse::json(200, &service.to_string()),
    );
    server.always(
        RouteMatch::get(SLICES),
        FakeResponse::json(200, &json!({"metadata": {}, "items": []}).to_string()),
    );
    server.always(
        RouteMatch::get(POLICIES),
        FakeResponse::kube_status(403, "Forbidden", "no"),
    );
    let key = ObjectKey::namespaced(Kind::Resource(services()), "shop", "web");
    let Reach {
        breaks, services, ..
    } = opened(&server, &key);
    assert_eq!(breaks[0].what, BreakKind::NoPodSelected);
    let near = services[0]
        .pods
        .near
        .as_ref()
        .expect("the Pod that nearly matches");
    assert_eq!(
        (near.label.as_str(), near.found.as_deref()),
        ("tier", Some("back"))
    );
    assert!(matches!(
        services[0].policies.read,
        ChainRead::Forbidden { .. }
    ));
}

#[test]
fn the_detail_of_an_http_route_finds_the_gateway_that_is_missing() {
    let _turn = capture_turn();
    let server = pods_cluster("jane", &dataset_pods(1));
    let group = "/apis/gateway.networking.k8s.io/v1";
    let route = json!({"apiVersion": "gateway.networking.k8s.io/v1", "kind": "HTTPRoute",
        "metadata": {"name": "shop", "namespace": "shop"},
        "spec": {"parentRefs": [{"name": "public", "namespace": "infra"}],
            "rules": [{"backendRefs": [{"name": "web", "port": 80}]}]}});
    server.always(
        RouteMatch::get(&format!("{group}/namespaces/shop/httproutes/shop")),
        FakeResponse::json(200, &route.to_string()),
    );
    for absent in [
        format!("{group}/namespaces/infra/gateways/public"),
        SERVICE.to_string(),
    ] {
        server.always(
            RouteMatch::get(&absent),
            FakeResponse::kube_status(404, "NotFound", "no"),
        );
    }
    let key = ObjectKey::namespaced(Kind::Resource(http_routes()), "shop", "shop");
    let reach = opened(&server, &key);
    let breaks: Vec<&BreakKind> = reach.breaks.iter().map(|found| &found.what).collect();
    assert_eq!(
        breaks,
        [&BreakKind::GatewayMissing, &BreakKind::ServiceMissing]
    );
}
