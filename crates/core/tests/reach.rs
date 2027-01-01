//! Where a request to a Service or through an Ingress stops, over `FakeApiServer`: what is
//! asked, one test for each break and for each thing that is normal, and a step that is
//! refused.

use http::Method;
use kd_api::freshness::Freshness;
use kd_api::reach::{Backing, BreakGravity, BreakKind, Reach, ingresses, services};
use kd_api::resources::cert_manager::ChainRead;
use kd_api::rows::Severity;
use kd_api::{Code, Kind, ObjectKey, Scope};
use kd_core::decode_pod::decode_pod;
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use kd_core::model::{FirstList, Interner, State};
use kd_core::reach::{
    GatewayVersions, ReachFacts, ReadOutcome, Refusals, WorkloadFacts, explain, needs_workloads,
    pods_mark, read_workloads,
};
use serde_json::{Value, json};

#[path = "reach/route.rs"]
mod route;

const SERVICE: &str = "/api/v1/namespaces/shop/services/web";
const API_SERVICE: &str = "/api/v1/namespaces/shop/services/api";
const INGRESS: &str = "/apis/networking.k8s.io/v1/namespaces/shop/ingresses/shop";
const CLASSES: &str = "/apis/networking.k8s.io/v1/ingressclasses";
const NGINX: &str = "/apis/networking.k8s.io/v1/ingressclasses/nginx";
const SLICES: &str = "/apis/discovery.k8s.io/v1/namespaces/shop/endpointslices";
const POLICIES: &str = "/apis/networking.k8s.io/v1/namespaces/shop/networkpolicies";
const DEPLOYMENTS: &str = "/apis/apps/v1/namespaces/shop/deployments";
const STATEFUL_SETS: &str = "/apis/apps/v1/namespaces/shop/statefulsets";
const TLS: &str = "/api/v1/namespaces/shop/secrets/shop-tls";

fn key(id: kd_api::resources::ResourceId, name: &str) -> ObjectKey {
    ObjectKey::namespaced(Kind::Resource(id), "shop", name)
}

fn ok(object: &Value) -> FakeResponse {
    let mut object = object.clone();
    object["kind"] = json!("Object");
    FakeResponse::json(200, &object.to_string())
}

/// The metadata of a Secret.
fn metadata(name: &str) -> FakeResponse {
    let object = json!({"kind": "PartialObjectMetadata", "metadata": {"name": name}});
    FakeResponse::json(200, &object.to_string())
}

fn list(items: &[Value]) -> FakeResponse {
    ok(&json!({"metadata": {}, "items": items}))
}

fn refused() -> FakeResponse {
    FakeResponse::kube_status(403, "Forbidden", "no")
}

fn service() -> Value {
    json!({
        "metadata": {"name": "web", "namespace": "shop"},
        "spec": {
            "type": "ClusterIP", "clusterIP": "10.0.0.7",
            "selector": {"app": "web", "tier": "front"},
            "ports": [{"name": "http", "port": 80, "protocol": "TCP", "targetPort": "web"}],
        },
    })
}

fn ingress() -> Value {
    json!({
        "metadata": {"name": "shop", "namespace": "shop"},
        "spec": {
            "ingressClassName": "nginx",
            "tls": [{"hosts": ["shop.example.com"], "secretName": "shop-tls"}],
            "rules": [{"host": "shop.example.com", "http": {"paths": [
                {"path": "/", "pathType": "Prefix",
                    "backend": {"service": {"name": "web", "port": {"name": "http"}}}},
            ]}}],
        },
        "status": {"loadBalancer": {"ingress": [{"ip": "203.0.113.4"}]}},
    })
}

fn slice(service: &str, endpoints: &[(&str, bool)]) -> Value {
    let endpoints: Vec<Value> = endpoints
        .iter()
        .map(|(pod, ready)| {
            json!({"addresses": ["10.1.0.1"], "conditions": {"ready": ready},
                "targetRef": {"kind": "Pod", "name": pod}})
        })
        .collect();
    json!({
        "metadata": {"name": format!("{service}-abcde"),
            "labels": {"kubernetes.io/service-name": service}},
        "endpoints": endpoints,
    })
}

fn workload(name: &str, replicas: u32) -> Value {
    json!({
        "metadata": {"name": name},
        "spec": {"replicas": replicas, "template": {"metadata": {
            "labels": {"app": "web", "tier": "front", "version": "2"}}}},
    })
}

/// A Pod with its labels, ready or in a crash loop, whose container declares `ports`.
fn pod(name: &str, labels: &Value, ready: bool, ports: &Value) -> Value {
    let waiting = json!({"waiting": {"reason": "CrashLoopBackOff"}});
    json!({
        "metadata": {"name": name, "namespace": "shop", "labels": labels,
            "uid": "0b7c1d4e-5f60-4a1b-9c2d-3e4f5a6b7c8d"},
        "spec": {"containers": [{"name": "app", "ports": ports}]},
        "status": {
            "phase": "Running",
            "conditions": [{"type": "Ready", "status": if ready { "True" } else { "False" }}],
            "containerStatuses": [{"name": "app", "ready": ready, "restartCount": 0,
                "state": if ready { json!({"running": {}}) } else { waiting }}],
        },
    })
}

fn front() -> Value {
    json!({"app": "web", "tier": "front"})
}

fn web_port() -> Value {
    json!([{"name": "web", "containerPort": 8080, "protocol": "TCP"}])
}

fn web_pod(name: &str, ready: bool) -> Value {
    pod(name, &front(), ready, &web_port())
}

fn state_with(pods: &[Value], freshness: Freshness) -> State {
    let mut state = State::new();
    let mut interner = Interner::default();
    for pod in pods {
        state.upsert_pod(decode_pod(&pod.to_string(), &mut interner).expect("a Pod"));
    }
    let scope = Scope {
        kind: Kind::Pod,
        namespace: None,
    };
    state.set_freshness(scope, freshness);
    state
}

fn state(pods: &[Value]) -> State {
    state_with(pods, Freshness::Live)
}

/// A cluster where the way from the Ingress to the Pod `web-1` is whole, but for the `other`
/// answers.
fn cluster(other: Vec<(&str, FakeResponse)>) -> FakeApiServer {
    let server = FakeApiServer::new();
    let whole = vec![
        (INGRESS, ok(&ingress())),
        (SERVICE, ok(&service())),
        (NGINX, ok(&json!({"metadata": {"name": "nginx"}}))),
        (TLS, metadata("shop-tls")),
        (SLICES, list(&[slice("web", &[("web-1", true)])])),
        (POLICIES, list(&[])),
        (DEPLOYMENTS, list(&[])),
        (STATEFUL_SETS, list(&[])),
    ];
    for (path, response) in whole.into_iter().chain(other) {
        server.always(RouteMatch::get(path), response);
    }
    server
}

/// Reads from a cluster that has a recent Gateway API.
async fn read(server: &FakeApiServer, start: &ObjectKey, refused: &Refusals) -> ReadOutcome {
    kd_core::reach::read(server, start, &GatewayVersions::default(), refused).await
}

async fn facts(server: &FakeApiServer, start: &ObjectKey) -> ReachFacts {
    match read(server, start, &Refusals::default()).await {
        ReadOutcome::Read(facts) => *facts,
        other => panic!("not read: {other:?}"),
    }
}

/// The way from `start`, the workloads read when they are needed.
async fn way(server: &FakeApiServer, start: &ObjectKey, state: &State) -> Reach {
    let facts = facts(server, start).await;
    let namespaces = needs_workloads(&facts, state);
    let workloads: Option<WorkloadFacts> = if namespaces.is_empty() {
        None
    } else {
        Some(read_workloads(server, &namespaces, &facts.refused).await)
    };
    explain(&facts, workloads.as_ref(), state, 1_000)
}

async fn from_service(other: Vec<(&str, FakeResponse)>, pods: &[Value]) -> Reach {
    way(&cluster(other), &key(services(), "web"), &state(pods)).await
}

async fn from_ingress(other: Vec<(&str, FakeResponse)>, pods: &[Value]) -> Reach {
    way(&cluster(other), &key(ingresses(), "shop"), &state(pods)).await
}

/// The first break: what, how bad, whether it is certain.
fn first(reach: &Reach) -> (&BreakKind, BreakGravity, bool) {
    let found = reach.breaks.first().expect("a break");
    (&found.what, found.gravity, found.certain)
}

fn no_address() -> (&'static str, FakeResponse) {
    (SLICES, list(&[]))
}

fn changed(mut object: Value, at: &str, to: Value) -> FakeResponse {
    *object.pointer_mut(at).expect("a field") = to;
    ok(&object)
}

// --------------------------------------------------------------- what is asked

#[tokio::test]
async fn a_service_is_three_reads_and_nothing_is_sent_to_it() {
    let server = cluster(Vec::new());
    let reach = way(
        &server,
        &key(services(), "web"),
        &state(&[web_pod("web-1", true)]),
    )
    .await;
    let sent: Vec<(String, Option<String>)> = server
        .requests()
        .into_iter()
        .map(|sent| {
            assert_eq!(sent.method, Method::GET);
            (sent.path, sent.query)
        })
        .collect();
    let slices = "&labelSelector=kubernetes.io%2Fservice-name%3Dweb&limit=500";
    assert_eq!(
        sent,
        [
            (SERVICE.to_string(), None),
            (SLICES.to_string(), Some(slices.to_string())),
            (POLICIES.to_string(), Some("&limit=200".to_string())),
        ]
    );
    assert_eq!((reach.breaks.len(), reach.fails()), (0, false));
    let hop = &reach.services[0];
    assert_eq!(hop.selector, "app=web,tier=front");
    assert_eq!((hop.pods.selected, hop.pods.ready), (1, 1));
    assert_eq!((hop.slices.ready, hop.slices.not_ready), (1, 0));
    assert_eq!(hop.pods.declared, ["web 8080/TCP"]);
    assert_eq!(hop.ports[0].declared_by, 1);
}

#[tokio::test]
async fn an_ingress_asks_for_what_it_names_and_a_secret_only_in_metadata_form() {
    let server = cluster(Vec::new());
    let start = key(ingresses(), "shop");
    let reach = way(&server, &start, &state(&[web_pod("web-1", true)])).await;
    assert!(reach.breaks.is_empty(), "{:?}", reach.breaks);
    let mut paths: Vec<String> = server
        .requests()
        .into_iter()
        .map(|sent| sent.path)
        .collect();
    paths.sort();
    let mut expected = [INGRESS, SERVICE, NGINX, TLS, SLICES, POLICIES];
    expected.sort_unstable();
    assert_eq!(paths, expected);
    let secrets = server.requests_to(TLS);
    let accept = secrets[0].accept().unwrap_or_default();
    assert!(accept.contains("as=PartialObjectMetadata"), "{accept}");
    let ingress = reach.ingress.expect("the Ingress");
    assert_eq!(ingress.addresses, "203.0.113.4");
    assert_eq!(ingress.routes[0].from, "shop.example.com/");
    assert!(ingress.tls[0].exists);
    assert_eq!(reach.services[0].asked, ["http"]);
}

#[tokio::test]
async fn the_services_of_an_ingress_are_read_once_each_and_their_addresses_in_one_list() {
    let paths: Vec<Value> = (0..12)
        .flat_map(|service| {
            // Two routes to each Service.
            (0..2).map(move |path| {
                json!({"path": format!("/{service}/{path}"),
                    "backend": {"service": {"name": format!("s{service}"),
                        "port": {"number": 80}}}})
            })
        })
        .collect();
    let object = changed(ingress(), "/spec/rules/0/http/paths", json!(paths));
    let server = cluster(vec![(INGRESS, object)]);
    let reach = way(&server, &key(ingresses(), "shop"), &state(&[])).await;
    assert_eq!((reach.services.len(), reach.more_services), (10, 2));
    let hop = reach.ingress.as_ref().expect("the Ingress");
    assert_eq!((hop.routes.len(), hop.more_routes), (20, 4));
    let read = server
        .requests()
        .iter()
        .filter(|sent| sent.path.starts_with("/api/v1/namespaces/shop/services/"))
        .count();
    assert_eq!(read, 10);
    let slices = server.requests_to(SLICES);
    assert_eq!(slices.len(), 1);
    assert_eq!(
        slices[0].query_value("labelSelector").as_deref(),
        Some("kubernetes.io/service-name in (s0,s1,s2,s3,s4,s5,s6,s7,s8,s9)")
    );
    assert_eq!(reach.breaks.len(), 10, "each of them is missing");
}

#[tokio::test]
async fn an_object_that_is_gone_or_refused_says_so() {
    let start = key(services(), "web");
    let server = FakeApiServer::new();
    let refusals = Refusals::default();
    assert_eq!(read(&server, &start, &refusals).await, ReadOutcome::Gone);
    let server = cluster(vec![(SERVICE, refused())]);
    assert_eq!(
        read(&server, &start, &refusals).await,
        ReadOutcome::Unread(ChainRead::Forbidden {
            verb: "get".to_string(),
            resource: "services".to_string(),
        })
    );
    let down = FakeResponse::kube_status(500, "InternalError", "etcd is gone");
    let server = cluster(vec![(SERVICE, down)]);
    assert_eq!(
        read(&server, &start, &refusals).await,
        ReadOutcome::Unread(ChainRead::Failed {
            code: Code::ReadFailed,
        })
    );
}

// --------------------------------------------------------------- the Ingress

#[tokio::test]
async fn a_backend_service_that_does_not_exist() {
    let missing = FakeResponse::kube_status(404, "NotFound", "no");
    let reach = from_ingress(vec![(SERVICE, missing), no_address()], &[]).await;
    let expected = (&BreakKind::ServiceMissing, BreakGravity::Critical, true);
    assert_eq!(first(&reach), expected);
    assert_eq!(reach.breaks[0].service, Some(0));
    assert!(reach.fails() && !reach.services[0].exists);
}

#[tokio::test]
async fn a_port_the_service_does_not_have() {
    for (port, broken) in [
        (json!({"name": "https"}), Some("https")),
        (json!({"number": 8080}), Some("8080")),
        (json!({"number": 80}), None),
        (json!({"name": "http"}), None),
    ] {
        let at = "/spec/rules/0/http/paths/0/backend/service/port";
        let reach = from_ingress(
            vec![(INGRESS, changed(ingress(), at, port))],
            &[web_pod("web-1", true)],
        )
        .await;
        match broken {
            Some(port) => {
                let what = BreakKind::PortMissing {
                    port: port.to_string(),
                };
                assert_eq!(first(&reach), (&what, BreakGravity::Critical, true));
            }
            None => assert!(reach.breaks.is_empty(), "{:?}", reach.breaks),
        }
    }
}

#[tokio::test]
async fn a_class_that_does_not_exist() {
    let missing = FakeResponse::kube_status(404, "NotFound", "no");
    let mut object = ingress();
    object["status"] = json!({});
    let reach = from_ingress(
        vec![(NGINX, missing), (INGRESS, ok(&object))],
        &[web_pod("web-1", true)],
    )
    .await;
    let what = BreakKind::ClassMissing {
        class: "nginx".to_string(),
    };
    assert_eq!(first(&reach), (&what, BreakGravity::Critical, true));
    // No address: nobody takes it. One break, not two.
    assert_eq!(reach.breaks.len(), 1);
}

#[tokio::test]
async fn an_ingress_without_a_class_or_without_an_address_is_a_lead() {
    let mut object = ingress();
    object["spec"]["ingressClassName"] = Value::Null;
    let pods = [web_pod("web-1", true)];
    let class = |default: &str| {
        list(&[json!({"metadata": {"name": "nginx",
            "annotations": {"ingressclass.kubernetes.io/is-default-class": default}}})])
    };
    let reach = from_ingress(
        vec![(INGRESS, ok(&object)), (CLASSES, class("false"))],
        &pods,
    )
    .await;
    let expected = (&BreakKind::NoClass, BreakGravity::Attention, false);
    assert_eq!(first(&reach), expected);
    assert!(!reach.fails());
    let reach = from_ingress(
        vec![(INGRESS, ok(&object)), (CLASSES, class("true"))],
        &pods,
    )
    .await;
    assert!(reach.breaks.is_empty());
    let hop = reach.ingress.expect("the Ingress");
    assert_eq!(hop.default_class.as_deref(), Some("nginx"));

    // The older annotation needs no IngressClass: nothing is asked.
    object["metadata"]["annotations"] = json!({"kubernetes.io/ingress.class": "legacy"});
    object["status"] = json!({});
    let server = cluster(vec![(INGRESS, ok(&object))]);
    let reach = way(&server, &key(ingresses(), "shop"), &state(&pods)).await;
    assert!(
        server
            .requests()
            .iter()
            .all(|sent| !sent.path.contains("ingressclasses"))
    );
    let expected = (&BreakKind::NoIngressAddress, BreakGravity::Attention, false);
    assert_eq!(first(&reach), expected);
    let hop = reach.ingress.expect("the Ingress");
    assert!(hop.class_annotation && hop.class.as_deref() == Some("legacy"));
}

#[tokio::test]
async fn a_tls_secret_that_does_not_exist_comes_after_what_stops_a_request() {
    let missing = || FakeResponse::kube_status(404, "NotFound", "no");
    let what = BreakKind::TlsSecretMissing {
        secret: "shop-tls".to_string(),
    };
    let reach = from_ingress(vec![(TLS, missing())], &[web_pod("web-1", true)]).await;
    assert_eq!(first(&reach), (&what, BreakGravity::Attention, true));
    let reach = from_ingress(vec![(TLS, missing()), (SERVICE, missing())], &[]).await;
    assert_eq!(first(&reach).0, &BreakKind::ServiceMissing);
    assert_eq!(reach.breaks[1].what, what);
}

// --------------------------------------------------------------- the selector

#[tokio::test]
async fn a_selector_that_matches_no_pod_says_which_label_differs() {
    let pods = [
        pod(
            "web-1",
            &json!({"app": "web", "tier": "frontend"}),
            true,
            &web_port(),
        ),
        pod(
            "web-2",
            &json!({"app": "web", "tier": "frontend"}),
            true,
            &web_port(),
        ),
        pod(
            "db-1",
            &json!({"app": "db", "tier": "front"}),
            true,
            &web_port(),
        ),
        pod(
            "db-2",
            &json!({"app": "db", "tier": "front"}),
            true,
            &web_port(),
        ),
        pod(
            "db-3",
            &json!({"app": "db", "tier": "front"}),
            true,
            &web_port(),
        ),
        pod("job", &json!({"app": "job"}), true, &web_port()),
    ];
    let reach = from_service(vec![no_address()], &pods).await;
    let expected = (&BreakKind::NoPodSelected, BreakGravity::Critical, true);
    assert_eq!(first(&reach), expected);
    let hop = &reach.services[0];
    assert_eq!(hop.workloads_read, Some(ChainRead::Listed));
    // The value that looks like the one asked for, before the most numerous.
    let near = hop.pods.near.as_ref().expect("Pods that nearly match");
    assert_eq!(
        (near.label.as_str(), near.wanted.as_str()),
        ("tier", "front")
    );
    assert_eq!((near.found.as_deref(), near.count), (Some("frontend"), 2));
    assert_eq!(near.pods[0].name, "web-1");
}

#[tokio::test]
async fn a_selector_of_one_label_names_a_pod_only_when_its_value_looks_alike() {
    let object = changed(service(), "/spec/selector", json!({"app": "frontend"}));
    let pods = |value: &str| [pod("p-1", &json!({"app": value}), true, &web_port())];
    let answers = || vec![(SERVICE, object.clone()), no_address()];
    let reach = from_service(answers(), &pods("front-end")).await;
    let near = reach.services[0].pods.near.as_ref().expect("a near Pod");
    assert_eq!(near.found.as_deref(), Some("front-end"));
    let reach = from_service(answers(), &pods("database")).await;
    assert_eq!(first(&reach).0, &BreakKind::NoPodSelected);
    assert_eq!(reach.services[0].pods.near, None);
}

#[tokio::test]
async fn a_workload_scaled_to_0_is_said_as_such() {
    let to = |replicas| (DEPLOYMENTS, list(&[workload("web", replicas)]));
    let reach = from_service(vec![to(0), no_address()], &[]).await;
    let (what, gravity, certain) = first(&reach);
    let BreakKind::ScaledToZero { workload } = what else {
        panic!("{what:?}");
    };
    assert_eq!((workload.key.name.as_str(), workload.replicas), ("web", 0));
    assert_eq!((gravity, certain), (BreakGravity::Expected, true));
    assert!(!reach.fails(), "wanted: no red dot");

    let reach = from_service(vec![to(2), no_address()], &[]).await;
    assert!(matches!(first(&reach).0, BreakKind::NoPodCreated { .. }));
    assert!(reach.fails());
}

#[tokio::test]
async fn pods_that_ended_get_no_request() {
    let mut ended = web_pod("web-1", false);
    ended["status"]["phase"] = json!("Succeeded");
    let reach = from_service(vec![no_address()], &[ended]).await;
    assert_eq!(first(&reach).0, &BreakKind::NoPodSelected);
    let pods = &reach.services[0].pods;
    assert_eq!((pods.selected, pods.ended, pods.in_namespace), (0, 1, 0));
}

// --------------------------------------------------------------- the ports

#[tokio::test]
async fn a_target_port_by_name_that_no_pod_declares_is_certain() {
    let pods = [pod(
        "web-1",
        &front(),
        true,
        &json!([{"name": "http", "containerPort": 8080}]),
    )];
    let what = BreakKind::TargetPortUnknown {
        port: 80,
        target: "web".to_string(),
    };
    let reach = from_service(vec![no_address()], &pods).await;
    assert_eq!(first(&reach), (&what, BreakGravity::Critical, true));
    // Not two breaks for the same cause.
    assert_eq!(reach.breaks.len(), 1);
    assert_eq!(reach.services[0].pods.declared, ["http 8080/TCP"]);

    // The same name for another protocol does not count.
    let udp = json!([{"name": "web", "containerPort": 8080, "protocol": "UDP"}]);
    let reach = from_service(vec![no_address()], &[pod("w", &front(), true, &udp)]).await;
    assert_eq!(first(&reach).0, &what);
}

#[tokio::test]
async fn one_port_of_several_does_not_stop_every_request() {
    let ports = json!([
        {"name": "http", "port": 80, "targetPort": "web"},
        {"name": "metrics", "port": 9090, "targetPort": "prom"},
    ]);
    let object = || changed(service(), "/spec/ports", ports.clone());
    let pods = [web_pod("web-1", true)];
    let reach = from_service(vec![(SERVICE, object())], &pods).await;
    let what = BreakKind::TargetPortUnknown {
        port: 9090,
        target: "prom".to_string(),
    };
    assert_eq!(first(&reach), (&what, BreakGravity::Attention, true));
    // The Ingress asks for the other port: it is not on the way.
    let reach = from_ingress(vec![(SERVICE, object())], &pods).await;
    assert!(reach.breaks.is_empty(), "{:?}", reach.breaks);
}

#[tokio::test]
async fn a_break_of_an_old_list_of_pods_keeps_its_place() {
    let ports = json!([
        {"name": "http", "port": 80, "targetPort": "web"},
        {"name": "grpc", "port": 81, "targetPort": 9000},
        {"name": "metrics", "port": 9090, "targetPort": "prom"},
    ]);
    let server = cluster(vec![(SERVICE, changed(service(), "/spec/ports", ports))]);
    let read = async |freshness: Freshness| {
        let state = state_with(&[web_pod("web-1", true)], freshness);
        way(&server, &key(services(), "web"), &state).await
    };
    let live = read(Freshness::Live).await;
    let old = read(Freshness::PossiblyStale { last_proof: 1 }).await;
    let kinds = |reach: &Reach| -> Vec<BreakKind> {
        let breaks = reach.breaks.iter();
        breaks.map(|found| found.what.clone()).collect()
    };
    assert_eq!(kinds(&live).len(), 2);
    assert_eq!(kinds(&old), kinds(&live));
    let sure = |reach: &Reach| [first(reach).2, reach.breaks[1].certain];
    assert_eq!((sure(&live), sure(&old)), ([true, false], [false, false]));
    assert!(live.fails() && old.fails());
}

#[tokio::test]
async fn a_target_port_by_number_that_no_pod_declares_is_only_a_lead() {
    let at = "/spec/ports/0/targetPort";
    let object = || changed(service(), at, json!(9000));
    let reach = from_service(vec![(SERVICE, object())], &[web_pod("web-1", true)]).await;
    let what = BreakKind::TargetPortUndeclared {
        port: 80,
        target: "9000".to_string(),
    };
    assert_eq!(first(&reach), (&what, BreakGravity::Attention, false));
    assert!(!reach.fails());
    // Pods that declare no port at all say nothing.
    let silent = [pod("web-1", &front(), true, &json!([]))];
    let reach = from_service(vec![(SERVICE, object())], &silent).await;
    assert!(reach.breaks.is_empty());
}

#[tokio::test]
async fn the_port_of_a_sidecar_counts() {
    let mut pod = pod("web-1", &front(), true, &json!([]));
    pod["spec"]["initContainers"] =
        json!([{"name": "proxy", "restartPolicy": "Always", "ports": web_port()}]);
    let reach = from_service(Vec::new(), &[pod]).await;
    assert!(reach.breaks.is_empty(), "{:?}", reach.breaks);
}

// --------------------------------------------------------------- the Pods

#[tokio::test]
async fn pods_that_are_not_ready_are_named_the_worst_first() {
    let mut pending = web_pod("web-1", false);
    pending["status"] = json!({"phase": "Pending"});
    let slices = list(&[slice("web", &[("web-1", false), ("web-2", false)])]);
    let reach = from_service(vec![(SLICES, slices)], &[pending, web_pod("web-2", false)]).await;
    let expected = (&BreakKind::NoPodReady, BreakGravity::Critical, true);
    assert_eq!(first(&reach), expected);
    let hop = &reach.services[0];
    let named: Vec<(&str, &str, Severity)> = hop
        .pods
        .not_ready
        .iter()
        .map(|pod| (pod.key.name.as_str(), pod.status.as_str(), pod.severity))
        .collect();
    assert_eq!(
        named,
        [
            ("web-2", "CrashLoopBackOff", Severity::Failing),
            ("web-1", "Pending", Severity::Progressing),
        ]
    );
    assert_eq!((hop.slices.ready, hop.slices.not_ready), (0, 2));
}

#[tokio::test]
async fn a_pod_being_deleted_gets_nothing_and_one_ready_pod_is_enough() {
    let mut leaving = web_pod("web-1", true);
    leaving["metadata"]["deletionTimestamp"] = json!("2026-12-25T08:00:00Z");
    let reach = from_service(vec![no_address()], &[leaving.clone()]).await;
    assert_eq!(first(&reach).0, &BreakKind::NoPodReady);
    let reach = from_service(Vec::new(), &[leaving, web_pod("web-2", true)]).await;
    assert!(reach.breaks.is_empty());
    let pods = &reach.services[0].pods;
    assert_eq!((pods.selected, pods.ready, pods.not_ready.len()), (2, 1, 1));
}

#[tokio::test]
async fn a_service_that_publishes_pods_that_are_not_ready_has_no_break() {
    let mut object = service();
    object["spec"]["publishNotReadyAddresses"] = json!(true);
    let reach = from_service(vec![(SERVICE, ok(&object))], &[web_pod("web-1", false)]).await;
    assert!(reach.breaks.is_empty(), "{:?}", reach.breaks);
}

#[tokio::test]
async fn ready_pods_without_an_address() {
    let reach = from_service(vec![no_address()], &[web_pod("web-1", true)]).await;
    let expected = (&BreakKind::NoEndpoint, BreakGravity::Critical, true);
    assert_eq!(first(&reach), expected);
}

// --------------------------------------------------------------- what is normal

#[tokio::test]
async fn a_load_balancer_without_an_address() {
    let mut object = service();
    object["spec"]["type"] = json!("LoadBalancer");
    let pods = [web_pod("web-1", true)];
    let reach = from_service(vec![(SERVICE, ok(&object))], &pods).await;
    let expected = (&BreakKind::NoExternalAddress, BreakGravity::Attention, true);
    assert_eq!(first(&reach), expected);
    // An Ingress reaches the Pods without it.
    let reach = from_ingress(vec![(SERVICE, ok(&object))], &pods).await;
    assert!(reach.breaks.is_empty());
    object["status"] = json!({"loadBalancer": {"ingress": [{"hostname": "lb.example.com"}]}});
    let reach = from_service(vec![(SERVICE, ok(&object))], &pods).await;
    assert!(reach.breaks.is_empty());
}

#[tokio::test]
async fn an_external_name_and_a_headless_service_are_normal() {
    let alias = json!({
        "metadata": {"name": "web"},
        "spec": {"type": "ExternalName", "externalName": "db.example.com"},
    });
    let server = cluster(vec![(SERVICE, ok(&alias))]);
    let reach = way(&server, &key(services(), "web"), &state(&[])).await;
    assert!(reach.breaks.is_empty());
    let host = "db.example.com".to_string();
    assert_eq!(reach.services[0].backing, Backing::ExternalName { host });
    assert_eq!(server.requests().len(), 1, "an alias has nothing behind it");

    let object = changed(service(), "/spec/clusterIP", json!("None"));
    let ports = json!([{"name": "http", "containerPort": 8080}]);
    let pods = [pod("web-1", &front(), true, &ports)];
    let reach = from_service(vec![(SERVICE, object)], &pods).await;
    assert!(reach.services[0].headless && !reach.fails());
    assert!(
        !reach.breaks[0].certain,
        "its name still gives the addresses"
    );
}

#[tokio::test]
async fn a_service_without_a_selector_is_normal_and_a_dead_end_for_an_ingress() {
    let object = || changed(service(), "/spec/selector", Value::Null);
    let server = cluster(vec![(SERVICE, object())]);
    let reach = way(&server, &key(services(), "web"), &state(&[])).await;
    assert!(reach.breaks.is_empty());
    assert_eq!(reach.services[0].backing, Backing::Manual);
    assert!(server.requests_to(POLICIES).is_empty(), "no Pod to select");
    let reach = from_service(vec![(SERVICE, object()), no_address()], &[]).await;
    let expected = (&BreakKind::NoEndpoint, BreakGravity::Attention, false);
    assert_eq!(first(&reach), expected);
    let reach = from_ingress(vec![(SERVICE, object()), no_address()], &[]).await;
    let expected = (&BreakKind::NoEndpoint, BreakGravity::Critical, true);
    assert_eq!(first(&reach), expected);
}

#[tokio::test]
async fn the_network_policies_of_the_pods_are_named_and_are_no_break() {
    let policy = |name: &str, spec: Value| json!({"metadata": {"name": name}, "spec": spec});
    let policies = list(&[
        policy(
            "deny-all",
            json!({"podSelector": {}, "policyTypes": ["Ingress", "Egress"]}),
        ),
        policy(
            "web",
            json!({"podSelector": {"matchLabels": {"app": "web"}}}),
        ),
        policy(
            "egress",
            json!({"podSelector": {}, "policyTypes": ["Egress"]}),
        ),
        policy("db", json!({"podSelector": {"matchLabels": {"app": "db"}}})),
    ]);
    let reach = from_service(vec![(POLICIES, policies)], &[web_pod("web-1", true)]).await;
    assert!(reach.breaks.is_empty());
    assert_eq!(reach.services[0].policies.names, ["deny-all", "web"]);
}

// --------------------------------------------------------------- what is not known

#[tokio::test]
async fn a_refused_step_says_so_keeps_the_rest_and_is_asked_once() {
    let other = || {
        vec![
            (SLICES, refused()),
            (POLICIES, refused()),
            (TLS, refused()),
            (NGINX, refused()),
            (DEPLOYMENTS, refused()),
        ]
    };
    let server = cluster(other());
    let start = key(ingresses(), "shop");
    let state = state(&[]);
    let first_read = facts(&server, &start).await;
    let shop = ["shop".to_string()];
    let workloads = read_workloads(&server, &shop, &first_read.refused).await;
    let reach = explain(&first_read, Some(&workloads), &state, 1_000);
    let denied = |verb: &str, resource: &str| ChainRead::Forbidden {
        verb: verb.to_string(),
        resource: resource.to_string(),
    };
    let hop = &reach.services[0];
    assert_eq!(
        hop.slices.read,
        denied("list", "endpointslices.discovery.k8s.io")
    );
    assert_eq!(
        hop.policies.read,
        denied("list", "networkpolicies.networking.k8s.io")
    );
    assert_eq!(hop.workloads_read, Some(denied("list", "deployments.apps")));
    let ingress = reach.ingress.as_ref().expect("the Ingress");
    assert_eq!(
        ingress.class_read,
        Some(denied("get", "ingressclasses.networking.k8s.io"))
    );
    assert_eq!(ingress.tls[0].read, denied("get", "secrets"));
    // Only what is proven: the selector.
    assert_eq!(first(&reach).0, &BreakKind::NoPodSelected);
    assert_eq!(reach.breaks.len(), 1);

    let before = server.requests().len();
    let ReadOutcome::Read(again) = read(&server, &start, &workloads.refused).await else {
        panic!("not read");
    };
    read_workloads(&server, &shop, &workloads.refused).await;
    let paths: Vec<String> = server.requests()[before..]
        .iter()
        .map(|sent| sent.path.clone())
        .collect();
    assert_eq!(paths, [INGRESS, SERVICE, STATEFUL_SETS]);
    let again = explain(&again, Some(&workloads), &state, 1_000);
    assert_eq!(again, reach);
}

#[tokio::test]
async fn pods_that_cannot_be_read_leave_the_addresses_to_say_it() {
    let start = key(services(), "web");
    let state = state_with(&[], Freshness::Forbidden { at: 1 });
    let reach = way(&cluster(Vec::new()), &start, &state).await;
    assert!(reach.breaks.is_empty());
    assert!(matches!(
        reach.services[0].pods.read,
        ChainRead::Forbidden { .. }
    ));
    let server = cluster(vec![no_address()]);
    let reach = way(&server, &start, &state).await;
    assert_eq!(
        first(&reach),
        (&BreakKind::NoEndpoint, BreakGravity::Critical, true)
    );
    assert!(server.requests_to(DEPLOYMENTS).is_empty());
}

#[tokio::test]
async fn a_list_of_pods_that_is_not_live_proves_nothing_alone() {
    let start = key(services(), "web");
    let old = |pods: &[Value]| state_with(pods, Freshness::PossiblyStale { last_proof: 1 });
    // The fresh addresses win over an old list.
    let reach = way(
        &cluster(Vec::new()),
        &start,
        &old(&[web_pod("web-1", false)]),
    )
    .await;
    assert!(reach.breaks.is_empty(), "{:?}", reach.breaks);
    let reach = way(&cluster(Vec::new()), &start, &old(&[])).await;
    assert!(reach.breaks.is_empty(), "{:?}", reach.breaks);
    // Without the addresses, it is a lead; with them, it is proven.
    let server = cluster(vec![(SLICES, refused())]);
    let reach = way(&server, &start, &old(&[web_pod("web-1", false)])).await;
    let expected = (&BreakKind::NoPodReady, BreakGravity::Critical, false);
    assert_eq!(first(&reach), expected);
    assert!(reach.fails(), "as bad as when the list was read");
    let reach = way(&cluster(vec![no_address()]), &start, &old(&[])).await;
    let expected = (&BreakKind::NoPodSelected, BreakGravity::Critical, true);
    assert_eq!(first(&reach), expected);
}

#[tokio::test]
async fn the_first_service_that_breaks_is_said_with_its_place() {
    let mut object = ingress();
    object["spec"]["defaultBackend"] = json!({"service": {"name": "api", "port": {"number": 80}}});
    let mut api = service();
    api["metadata"]["name"] = json!("api");
    api["spec"]["selector"] = json!({"app": "api"});
    let reach = from_ingress(
        vec![(INGRESS, ok(&object)), (API_SERVICE, ok(&api))],
        &[web_pod("web-1", true)],
    )
    .await;
    assert_eq!(first(&reach).0, &BreakKind::NoPodSelected);
    assert_eq!(reach.breaks[0].service, Some(1));
    assert_eq!(reach.services[1].key.name, "api");
    // Half of the way is whole: the Service `web` has no break.
    assert_eq!(reach.breaks.len(), 1);
}

#[tokio::test]
async fn the_mark_changes_with_the_pods_of_the_service_only() {
    let facts = facts(&cluster(Vec::new()), &key(services(), "web")).await;
    let other = pod("job", &json!({"app": "job"}), true, &web_port());
    let ready = web_pod("web-1", true);
    let mark = |pods: &[Value]| pods_mark(&facts, &state(pods));
    let before = mark(std::slice::from_ref(&ready));
    assert_eq!(before, mark(&[ready.clone(), other]));
    assert_ne!(before, mark(&[web_pod("web-1", false)]));
    assert_ne!(before, mark(&[ready, web_pod("web-2", true)]));
}

/// A list of Pods that failed from the start proves nothing, and is not one the app leaves out.
#[tokio::test]
async fn pods_that_could_not_be_listed_are_said_unread() {
    let everywhere = Scope {
        kind: Kind::Pod,
        namespace: None,
    };
    let own = Scope {
        kind: Kind::Pod,
        namespace: Some("shop".to_string()),
    };
    let server = cluster(Vec::new());
    let web = key(services(), "web");
    let facts = facts(&server, &web).await;
    let mut state = state_with(&[], Freshness::Untracked);
    state.awaited.insert(everywhere.clone(), FirstList::Reading);
    let reading = way(&server, &web, &state).await;
    assert_eq!(reading.services[0].pods.read, ChainRead::Loading);
    let mark = pods_mark(&facts, &state);

    let unread = ChainRead::Failed {
        code: Code::ReadFailed,
    };
    state.awaited.insert(everywhere.clone(), FirstList::Failed);
    let failed = way(&server, &web, &state).await;
    assert_eq!(failed.services[0].pods.read, unread);
    assert!(failed.breaks.is_empty(), "{:?}", failed.breaks);
    assert_ne!(pods_mark(&facts, &state), mark, "the page says it");

    // The whole list was refused, and the one of the namespace failed.
    let mut state = state_with(&[], Freshness::Forbidden { at: 1 });
    state.set_freshness(own.clone(), Freshness::Untracked);
    state.awaited.insert(own, FirstList::Failed);
    let failed = way(&server, &web, &state).await;
    assert_eq!(failed.services[0].pods.read, unread);
}
