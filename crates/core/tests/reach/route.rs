//! The way of a request through a Gateway and its HTTPRoute: what is asked, one test for each
//! break between the two, and what is a lead only.

use kd_api::reach::{Route, RouteHop, RouteTo, Verdict, http_routes};
use kd_api::resources::{KindCategory, KindList, ResourceId, ResourceKind};

use super::*;

const ROUTE: &str = "/apis/gateway.networking.k8s.io/v1/namespaces/shop/httproutes/shop";
const GATEWAY: &str = "/apis/gateway.networking.k8s.io/v1/namespaces/infra/gateways/public";
const INTERNAL: &str = "/apis/gateway.networking.k8s.io/v1/namespaces/infra/gateways/internal";
const CLASS: &str = "/apis/gateway.networking.k8s.io/v1/gatewayclasses/envoy";
const GRANTS: &str = "/apis/gateway.networking.k8s.io/v1beta1/namespaces/pay/referencegrants";
const PAY_SERVICE: &str = "/api/v1/namespaces/pay/services/web";
const PAY_SLICES: &str = "/apis/discovery.k8s.io/v1/namespaces/pay/endpointslices";
const PAY_POLICIES: &str = "/apis/networking.k8s.io/v1/namespaces/pay/networkpolicies";
const PAY_DEPLOYMENTS: &str = "/apis/apps/v1/namespaces/pay/deployments";
const PAY_STATEFUL_SETS: &str = "/apis/apps/v1/namespaces/pay/statefulsets";

fn condition(kind: &str, status: &str, reason: &str, generation: i64) -> Value {
    json!({"type": kind, "status": status, "reason": reason, "observedGeneration": generation,
        "message": format!("{reason} says the controller")})
}

fn parent(name: &str) -> Value {
    json!({"name": name, "namespace": "infra"})
}

/// The answer of a controller for one `parentRef`.
fn answer(parent: &Value, conditions: &[Value]) -> Value {
    json!({"parentRef": parent, "controllerName": "example.com/gateway",
        "conditions": conditions})
}

fn taken(parent: &Value) -> Value {
    let conditions = [
        condition("Accepted", "True", "Accepted", 2),
        condition("ResolvedRefs", "True", "ResolvedRefs", 2),
    ];
    answer(parent, &conditions)
}

/// An HTTPRoute that its Gateway `public` took, to the port 80 of the Service `web`.
fn http_route() -> Value {
    json!({
        "metadata": {"name": "shop", "namespace": "shop", "generation": 2},
        "spec": {
            "parentRefs": [parent("public")],
            "hostnames": ["shop.example.com"],
            "rules": [{
                "matches": [{"path": {"type": "PathPrefix", "value": "/"}}],
                "backendRefs": [{"name": "web", "port": 80}],
            }],
        },
        "status": {"parents": [taken(&parent("public"))]},
    })
}

/// A Gateway that is ready, with a listener for HTTP and one for HTTPS.
fn gateway(name: &str) -> Value {
    json!({
        "metadata": {"name": name, "namespace": "infra", "generation": 5},
        "spec": {"gatewayClassName": "envoy", "listeners": [
            {"name": "http", "port": 80, "protocol": "HTTP"},
            {"name": "https", "port": 443, "protocol": "HTTPS", "hostname": "*.example.com"},
        ]},
        "status": {
            "addresses": [{"type": "IPAddress", "value": "203.0.113.4"}],
            "conditions": [
                condition("Accepted", "True", "Accepted", 5),
                condition("Programmed", "True", "Programmed", 5),
            ],
            "listeners": [
                {"name": "http", "conditions": [condition("Programmed", "True", "Programmed", 5)]},
                {"name": "https", "conditions": [condition("Programmed", "True", "Programmed", 5)]},
            ],
        },
    })
}

/// A Gateway no controller has looked at: what the API server writes by default.
fn silent_gateway() -> FakeResponse {
    let mut object = gateway("public");
    object["status"] = json!({"conditions": [
        condition("Accepted", "Unknown", "Pending", 5),
        condition("Programmed", "Unknown", "Pending", 5),
    ]});
    ok(&object)
}

fn missing() -> FakeResponse {
    FakeResponse::kube_status(404, "NotFound", "no")
}

fn pay_pod(ready: bool) -> Value {
    let mut pod = web_pod("web-1", ready);
    pod["metadata"]["namespace"] = json!("pay");
    pod
}

/// A cluster where the way from the Gateway to the Pod `web-1` is whole, but for the `other`
/// answers. The namespace `pay` has the same Service.
fn gateway_cluster(other: Vec<(&str, FakeResponse)>) -> FakeApiServer {
    let mut whole = vec![
        (ROUTE, ok(&http_route())),
        (GATEWAY, ok(&gateway("public"))),
        (INTERNAL, ok(&gateway("internal"))),
        (CLASS, ok(&json!({"metadata": {"name": "envoy"}}))),
        (GRANTS, list(&[])),
        (PAY_SERVICE, ok(&service())),
        (PAY_SLICES, list(&[slice("web", &[("web-1", true)])])),
        (PAY_POLICIES, list(&[])),
        (PAY_DEPLOYMENTS, list(&[])),
        (PAY_STATEFUL_SETS, list(&[])),
    ];
    whole.extend(other);
    cluster(whole)
}

fn start() -> ObjectKey {
    key(http_routes(), "shop")
}

async fn from_route(other: Vec<(&str, FakeResponse)>, pods: &[Value]) -> Reach {
    way(&gateway_cluster(other), &start(), &state(pods)).await
}

/// The same, everything behind the Service being fine.
async fn from_gateway(other: Vec<(&str, FakeResponse)>) -> Reach {
    from_route(other, &[web_pod("web-1", true)]).await
}

/// The route with `value` in its spec or its status.
fn with(at: &str, value: Value) -> (&'static str, FakeResponse) {
    (ROUTE, changed(http_route(), at, value))
}

/// The route to the backends `refs`.
fn to(refs: Value) -> (&'static str, FakeResponse) {
    with("/spec/rules/0/backendRefs", refs)
}

/// The same, sent to the namespace `pay`.
fn to_pay() -> (&'static str, FakeResponse) {
    to(json!([{"name": "web", "namespace": "pay", "port": 80}]))
}

fn hop(reach: &Reach) -> &RouteHop {
    reach.route.as_ref().expect("the HTTPRoute")
}

fn verdict(condition: &str, reason: &str) -> Verdict {
    Verdict {
        condition: condition.to_string(),
        reason: reason.to_string(),
        message: format!("{reason} says the controller"),
    }
}

fn paths(server: &FakeApiServer) -> Vec<String> {
    let mut paths: Vec<String> = server
        .requests()
        .into_iter()
        .map(|sent| {
            assert_eq!(sent.method, Method::GET);
            sent.path
        })
        .collect();
    paths.sort();
    paths
}

// --------------------------------------------------------------- what is asked

#[tokio::test]
async fn a_whole_way_asks_for_what_the_route_names_only() {
    let server = gateway_cluster(Vec::new());
    let reach = way(&server, &start(), &state(&[web_pod("web-1", true)])).await;
    assert_eq!((reach.breaks.len(), reach.fails()), (0, false));
    // Neither the class of a Gateway that was answered nor a ReferenceGrant: they say
    // nothing more here.
    let mut expected = [ROUTE, GATEWAY, SERVICE, SLICES, POLICIES];
    expected.sort_unstable();
    assert_eq!(paths(&server), expected);
    let gateway = &hop(&reach).gateways[0];
    assert!(gateway.exists && gateway.programmed && gateway.accepted);
    assert_eq!(gateway.class, "envoy");
    assert_eq!(gateway.addresses, "203.0.113.4");
    assert_eq!(
        gateway.listeners,
        ["http 80/HTTP", "https 443/HTTPS *.example.com"]
    );
    assert_eq!(reach.services[0].asked, ["80"]);
    assert_eq!(reach.services[0].grants_read, None);
}

#[tokio::test]
async fn the_kinds_are_asked_in_the_version_the_cluster_serves() {
    let served = |plural: &str| {
        let id = ResourceId::of("gateway.networking.k8s.io", plural);
        ResourceKind {
            id,
            kind: Kind::Resource(id),
            name: plural.to_string(),
            group: "gateway.networking.k8s.io".to_string(),
            version: "v1beta1".to_string(),
            plural: plural.to_string(),
            namespaced: true,
            can_list: true,
            can_watch: true,
            category: KindCategory::Network,
            dedicated_page: false,
        }
    };
    let kinds = KindList {
        kinds: vec![served("httproutes"), served("gateways")],
        ..KindList::default()
    };
    let old = |path: &str| path.replace("/v1/", "/v1beta1/");
    let server = gateway_cluster(Vec::new());
    server.always(RouteMatch::get(&old(ROUTE)), ok(&http_route()));
    server.always(RouteMatch::get(&old(GATEWAY)), silent_gateway());
    let versions = GatewayVersions::served(&kinds);
    let read = kd_core::reach::read(&server, &start(), &versions, &Refusals::default()).await;
    assert!(matches!(read, ReadOutcome::Read(_)), "{read:?}");
    let paths = paths(&server);
    for path in [old(ROUTE), old(GATEWAY), CLASS.to_string()] {
        assert!(paths.contains(&path), "{path} not in {paths:?}");
    }
}

#[tokio::test]
async fn the_rules_say_what_they_ask_for_and_where_they_send() {
    let object = json!({
        "metadata": {"name": "shop", "generation": 2},
        "spec": {
            "parentRefs": [parent("public")],
            "hostnames": ["shop.example.com", "www.example.com"],
            "rules": [
                {"matches": [{"path": {"type": "Exact", "value": "/buy"}, "method": "POST",
                    "headers": [{"name": "x-token", "value": "s3cr3t"}],
                    "queryParams": [{"name": "beta", "value": "1"}]}],
                    "backendRefs": [{"name": "web", "port": 80, "weight": 90},
                        {"name": "web", "namespace": "pay", "port": 80, "weight": 10}]},
                {"backendRefs": [{"group": "inference.networking.k8s.io",
                    "kind": "InferencePool", "name": "llm"}]},
                {"matches": [{"path": {"value": "/old"}}],
                    "filters": [{"type": "RequestRedirect",
                        "requestRedirect": {"scheme": "https"}}]},
                {"matches": [{"path": {"value": "/auth"}}],
                    "filters": [{"type": "ExtensionRef", "extensionRef":
                        {"group": "example.com", "kind": "Answer", "name": "no"}}]},
            ],
        },
        "status": {"parents": [taken(&parent("public"))]},
    });
    let reach = from_gateway(vec![(ROUTE, ok(&object))]).await;
    let route = hop(&reach);
    let lines: Vec<(&str, &RouteTo)> = route
        .routes
        .iter()
        .map(|Route { from, to }| (from.as_str(), to))
        .collect();
    let service = |namespace: &str, weight| RouteTo::Service {
        namespace: namespace.to_string(),
        name: "web".to_string(),
        port: Some("80".to_string()),
        weight: Some(weight),
    };
    let other = |name: &str| RouteTo::Other {
        name: Some(name.to_string()),
    };
    // The name of a header, never the value it must have.
    let buy = "shop.example.com/buy (POST, Exact, header x-token, query beta)";
    let buy_too = "www.example.com/buy (POST, Exact, header x-token, query beta)";
    assert_eq!(
        lines,
        [
            (buy, &service("shop", 90)),
            (buy, &service("pay", 10)),
            (buy_too, &service("shop", 90)),
            (buy_too, &service("pay", 10)),
            ("shop.example.com/", &other("InferencePool llm")),
            ("www.example.com/", &other("InferencePool llm")),
            ("shop.example.com/old", &RouteTo::Redirect),
            ("www.example.com/old", &RouteTo::Redirect),
            ("shop.example.com/auth", &other("Answer no")),
            ("www.example.com/auth", &other("Answer no")),
        ]
    );
    assert!(!format!("{reach:?}").contains("s3cr3t"));
    // Followed: the two Services, not the other backends.
    assert_eq!(reach.services.len(), 2);
}

// --------------------------------------------------------------- the Gateway

#[tokio::test]
async fn a_gateway_that_does_not_exist() {
    let mut object = http_route();
    object["status"] = json!({"parents": []});
    let reach = from_gateway(vec![(ROUTE, ok(&object)), (GATEWAY, missing())]).await;
    let expected = (&BreakKind::GatewayMissing, BreakGravity::Critical, true);
    assert_eq!(first(&reach), expected);
    assert_eq!(
        (reach.breaks[0].gateway, reach.breaks[0].service),
        (Some(0), None)
    );
    // That nobody answered for the route follows from it: not said twice.
    assert_eq!(reach.breaks.len(), 1);
    assert!(reach.fails());
}

#[tokio::test]
async fn one_gateway_of_two_concerns_a_part_of_the_requests() {
    let mut object = http_route();
    object["spec"]["parentRefs"] = json!([parent("internal"), parent("public")]);
    let reach = from_gateway(vec![(ROUTE, ok(&object)), (INTERNAL, missing())]).await;
    let expected = (&BreakKind::GatewayMissing, BreakGravity::Attention, true);
    assert_eq!(first(&reach), expected);
    // The same silence as an only Gateway: here it is a lead.
    let reach = from_gateway(vec![(ROUTE, ok(&object))]).await;
    let expected = (&BreakKind::RouteUnanswered, BreakGravity::Attention, false);
    assert_eq!(first(&reach), expected);
}

#[tokio::test]
async fn the_class_is_looked_for_when_no_controller_answered_for_the_gateway() {
    let mut object = http_route();
    object["status"] = json!({});
    let answers = || vec![(ROUTE, ok(&object)), (GATEWAY, silent_gateway())];
    let mut absent = answers();
    absent.push((CLASS, missing()));
    let reach = from_gateway(absent).await;
    let what = BreakKind::GatewayClassMissing {
        class: "envoy".to_string(),
    };
    assert_eq!(first(&reach), (&what, BreakGravity::Critical, true));
    assert_eq!(reach.breaks.len(), 1);
    // The class is there: that nobody answers is all that is known.
    let reach = from_gateway(answers()).await;
    let expected = (&BreakKind::RouteUnanswered, BreakGravity::Critical, false);
    assert_eq!(first(&reach), expected);
    assert!(!reach.fails(), "a probable cause lights no dot");
    assert_eq!(hop(&reach).gateways[0].class_read, Some(ChainRead::Listed));
}

#[tokio::test]
async fn a_gateway_that_its_controller_says_is_not_ready() {
    let programmed = |reason: &str, observed: i64| {
        let at = "/status/conditions/1";
        let condition = condition("Programmed", "False", reason, observed);
        (GATEWAY, changed(gateway("public"), at, condition))
    };
    let what = |reason: &str| BreakKind::GatewayNotReady {
        verdict: verdict("Programmed", reason),
    };
    let reach = from_gateway(vec![programmed("NoResources", 5)]).await;
    let expected = (&what("NoResources"), BreakGravity::Critical, true);
    assert_eq!(first(&reach), expected);
    // Said of an older version of the Gateway: not a proof.
    let reach = from_gateway(vec![programmed("NoResources", 4)]).await;
    let expected = (&what("NoResources"), BreakGravity::Critical, false);
    assert_eq!(first(&reach), expected);
    // It waits for an address, as a LoadBalancer does.
    let reach = from_gateway(vec![programmed("AddressNotAssigned", 5)]).await;
    let expected = (&what("AddressNotAssigned"), BreakGravity::Attention, true);
    assert_eq!(first(&reach), expected);
}

#[tokio::test]
async fn a_listener_whose_certificate_is_not_found() {
    let mut object = gateway("public");
    object["status"]["listeners"][1]["conditions"] = json!([
        condition("Programmed", "False", "Invalid", 5),
        condition("ResolvedRefs", "False", "InvalidCertificateRef", 5),
    ]);
    let broken = || (GATEWAY, ok(&object));
    let what = BreakKind::ListenerNotReady {
        listener: "https".to_string(),
        verdict: verdict("ResolvedRefs", "InvalidCertificateRef"),
    };
    // HTTP still comes in.
    let reach = from_gateway(vec![broken()]).await;
    assert_eq!(first(&reach), (&what, BreakGravity::Attention, true));
    assert_eq!(reach.breaks.len(), 1);
    // The route asks for that listener only.
    let asks = |section: &str| {
        let mut asked = parent("public");
        asked["sectionName"] = json!(section);
        let mut object = http_route();
        object["spec"]["parentRefs"] = json!([asked]);
        object["status"]["parents"] = json!([taken(&asked)]);
        (ROUTE, ok(&object))
    };
    let reach = from_gateway(vec![broken(), asks("https")]).await;
    assert_eq!(first(&reach), (&what, BreakGravity::Critical, true));
    assert_eq!(hop(&reach).gateways[0].asked, ["https"]);
    // The other one only: nothing to say.
    let reach = from_gateway(vec![broken(), asks("http")]).await;
    assert!(reach.breaks.is_empty(), "{:?}", reach.breaks);

    // `Conflicted` is the one condition that is wrong when it is `True`.
    let mut object = gateway("public");
    let conflict = |status: &str, reason: &str| json!([condition("Conflicted", status, reason, 5)]);
    object["status"]["listeners"][0]["conditions"] = conflict("False", "NoConflicts");
    let reach = from_gateway(vec![(GATEWAY, ok(&object))]).await;
    assert!(reach.breaks.is_empty());
    object["status"]["listeners"][0]["conditions"] = conflict("True", "ProtocolConflict");
    let reach = from_gateway(vec![(GATEWAY, ok(&object))]).await;
    assert!(matches!(
        first(&reach).0,
        BreakKind::ListenerNotReady { .. }
    ));
}

// --------------------------------------------------------------- the route

#[tokio::test]
async fn a_route_its_gateway_does_not_accept() {
    let refused = |observed: i64| {
        let conditions = [condition(
            "Accepted",
            "False",
            "NotAllowedByListeners",
            observed,
        )];
        let answers = json!([answer(&parent("public"), &conditions)]);
        with("/status/parents", answers)
    };
    let what = BreakKind::RouteNotAccepted {
        verdict: verdict("Accepted", "NotAllowedByListeners"),
    };
    let reach = from_gateway(vec![refused(2)]).await;
    assert_eq!(first(&reach), (&what, BreakGravity::Critical, true));
    assert_eq!(reach.breaks[0].gateway, Some(0));
    assert!(!hop(&reach).gateways[0].accepted);
    // The route changed since: its controller has not looked at it again.
    let reach = from_gateway(vec![refused(1)]).await;
    assert_eq!(first(&reach), (&what, BreakGravity::Critical, false));
    assert!(!reach.fails());
    // What the route itself says needs no right on the Gateway.
    let forbidden = FakeResponse::kube_status(403, "Forbidden", "no");
    let reach = from_gateway(vec![refused(2), (GATEWAY, forbidden)]).await;
    assert_eq!(first(&reach), (&what, BreakGravity::Critical, true));
    let read = &hop(&reach).gateways[0].read;
    assert!(matches!(read, ChainRead::Forbidden { .. }), "{read:?}");
}

#[tokio::test]
async fn a_gateway_that_takes_the_route_on_one_listener_only() {
    let section = |name: &str| {
        let mut parent = parent("public");
        parent["sectionName"] = json!(name);
        parent
    };
    let mut object = http_route();
    object["spec"]["parentRefs"] = json!([section("http"), section("https")]);
    let refused = [condition(
        "Accepted",
        "False",
        "NoMatchingListenerHostname",
        2,
    )];
    object["status"]["parents"] =
        json!([taken(&section("http")), answer(&section("https"), &refused)]);
    let server = gateway_cluster(vec![(ROUTE, ok(&object))]);
    let reach = way(&server, &start(), &state(&[web_pod("web-1", true)])).await;
    let what = BreakKind::RouteNotAccepted {
        verdict: verdict("Accepted", "NoMatchingListenerHostname"),
    };
    assert_eq!(first(&reach), (&what, BreakGravity::Attention, true));
    // One Gateway, read once.
    assert_eq!(hop(&reach).gateways.len(), 1);
    assert_eq!(server.requests_to(GATEWAY).len(), 1);
}

#[tokio::test]
async fn a_route_without_a_gateway() {
    let reach = from_gateway(vec![with("/spec/parentRefs", json!([]))]).await;
    let expected = (&BreakKind::NoGateway, BreakGravity::Critical, true);
    assert_eq!(first(&reach), expected);
    // A mesh: the parent is a Service, named and not followed.
    let mesh = json!([{"group": "", "kind": "Service", "name": "web", "port": 80}]);
    let reach = from_gateway(vec![with("/spec/parentRefs", mesh)]).await;
    assert!(reach.breaks.is_empty(), "{:?}", reach.breaks);
    assert_eq!(hop(&reach).other_parents, ["Service shop/web"]);
    assert!(hop(&reach).gateways.is_empty());
}

#[tokio::test]
async fn the_gateways_past_the_third_are_counted() {
    let parents: Vec<Value> = (0..5).map(|index| parent(&format!("g{index}"))).collect();
    let server = gateway_cluster(vec![with("/spec/parentRefs", json!(parents))]);
    let reach = way(&server, &start(), &state(&[web_pod("web-1", true)])).await;
    assert_eq!(
        (hop(&reach).gateways.len(), hop(&reach).more_gateways),
        (3, 2)
    );
    // Three of five do not exist: nothing is known of the two others.
    assert_eq!(first(&reach).1, BreakGravity::Attention);
}

#[tokio::test]
async fn a_rule_without_a_backend_is_never_certain() {
    let rule = |path: &str| json!({"matches": [{"path": {"value": path}}]});
    let reach = from_gateway(vec![with("/spec/rules", json!([rule("/")]))]).await;
    let expected = (&BreakKind::NoBackend, BreakGravity::Critical, false);
    assert_eq!(first(&reach), expected);
    assert_eq!(hop(&reach).routes[0].to, RouteTo::Nothing);
    let full = http_route()["spec"]["rules"][0].clone();
    let reach = from_gateway(vec![with("/spec/rules", json!([full, rule("/x")]))]).await;
    let expected = (&BreakKind::NoBackend, BreakGravity::Attention, false);
    assert_eq!(first(&reach), expected);
}

#[tokio::test]
async fn rules_the_controller_left_out() {
    let conditions = [
        condition("Accepted", "True", "Accepted", 2),
        condition("PartiallyInvalid", "True", "UnsupportedValue", 2),
    ];
    let answers = json!([answer(&parent("public"), &conditions)]);
    let reach = from_gateway(vec![with("/status/parents", answers)]).await;
    let what = BreakKind::RulesLeftOut {
        verdict: verdict("PartiallyInvalid", "UnsupportedValue"),
    };
    assert_eq!(first(&reach), (&what, BreakGravity::Attention, true));
}

// --------------------------------------------------------------- its backends

/// The route with `refs` as backends, one of which its controller could not use.
fn unresolved(refs: Value, reason: &str) -> (&'static str, FakeResponse) {
    let mut object = http_route();
    object["spec"]["rules"][0]["backendRefs"] = refs;
    object["status"]["parents"][0]["conditions"][1] = condition("ResolvedRefs", "False", reason, 2);
    (ROUTE, ok(&object))
}

fn web_ref() -> Value {
    json!({"name": "web", "port": 80})
}

#[tokio::test]
async fn a_backend_that_does_not_exist_is_said_once() {
    let route = unresolved(json!([web_ref()]), "BackendNotFound");
    let reach = from_gateway(vec![route, (SERVICE, missing())]).await;
    let expected = (&BreakKind::ServiceMissing, BreakGravity::Critical, true);
    assert_eq!(first(&reach), expected);
    assert_eq!(reach.breaks.len(), 1, "{:?}", reach.breaks);

    let reach = from_gateway(vec![to(json!([{"name": "web", "port": 8080}]))]).await;
    let what = BreakKind::PortMissing {
        port: "8080".to_string(),
    };
    assert_eq!(first(&reach), (&what, BreakGravity::Critical, true));
}

#[tokio::test]
async fn what_the_controller_says_of_a_backend_nobody_else_explains() {
    let what = |reason: &str| BreakKind::BackendRefused {
        verdict: verdict("ResolvedRefs", reason),
    };
    let pool = json!({"group": "example.com", "kind": "Pool", "name": "llm"});
    let reach = from_gateway(vec![unresolved(json!([pool]), "InvalidKind")]).await;
    let expected = (&what("InvalidKind"), BreakGravity::Critical, true);
    assert_eq!(first(&reach), expected);
    // Another backend gets its part of the requests.
    let route = unresolved(json!([pool, web_ref()]), "InvalidKind");
    let reach = from_gateway(vec![route]).await;
    assert_eq!(first(&reach).1, BreakGravity::Attention);
    // The Service was just read, and it is there: the answer is behind.
    let route = || unresolved(json!([web_ref()]), "BackendNotFound");
    let reach = from_gateway(vec![route()]).await;
    let expected = (&what("BackendNotFound"), BreakGravity::Attention, false);
    assert_eq!(first(&reach), expected);
    // It could not be read: the controller is the one that knows.
    let reach = from_gateway(vec![route(), (SERVICE, refused())]).await;
    let expected = (&what("BackendNotFound"), BreakGravity::Critical, true);
    assert_eq!(first(&reach), expected);
}

#[tokio::test]
async fn a_service_of_another_namespace_needs_a_reference_grant() {
    let pods = [pay_pod(true)];
    let grant = |from: &str, to: Value| {
        let group = "gateway.networking.k8s.io";
        list(&[json!({"metadata": {"name": "web"}, "spec": {
            "from": [{"group": group, "kind": "HTTPRoute", "namespace": from}],
            "to": [to]}})])
    };
    let services = || json!({"group": "", "kind": "Service"});
    let named = |name: &str| json!({"group": "", "kind": "Service", "name": name});
    for (grants, allowed) in [
        (list(&[]), false),
        (grant("shop", services()), true),
        (grant("shop", named("web")), true),
        (grant("shop", named("api")), false),
        (grant("other", services()), false),
        (grant("shop", json!({"group": "", "kind": "Secret"})), false),
    ] {
        let reach = from_route(vec![to_pay(), (GRANTS, grants)], &pods).await;
        assert_eq!(reach.services[0].key.namespace.as_deref(), Some("pay"));
        assert_eq!(reach.services[0].grants_read, Some(ChainRead::Listed));
        if allowed {
            assert!(reach.breaks.is_empty(), "{:?}", reach.breaks);
        } else {
            let expected = (&BreakKind::NotGranted, BreakGravity::Critical, true);
            assert_eq!(first(&reach), expected);
            assert_eq!(reach.breaks[0].service, Some(0));
        }
    }
    // Without the right to list them, the controller may still say it.
    let reach = from_route(vec![to_pay(), (GRANTS, refused())], &pods).await;
    assert!(reach.breaks.is_empty(), "{:?}", reach.breaks);
    let refs = json!([{"name": "web", "namespace": "pay", "port": 80}]);
    let route = unresolved(refs, "RefNotPermitted");
    let reach = from_route(vec![route, (GRANTS, refused())], &pods).await;
    assert!(matches!(
        first(&reach),
        (BreakKind::BackendRefused { .. }, _, true)
    ));
}

#[tokio::test]
async fn each_namespace_is_read_for_its_own_services() {
    let refs = json!([web_ref(), {"name": "web", "namespace": "pay", "port": 80}]);
    let group = "gateway.networking.k8s.io";
    let grants = list(&[json!({"spec": {
        "from": [{"group": group, "kind": "HTTPRoute", "namespace": "shop"}],
        "to": [{"group": "", "kind": "Service"}]}})]);
    let server = gateway_cluster(vec![
        to(refs),
        (GRANTS, grants),
        (PAY_SLICES, list(&[])),
        (PAY_DEPLOYMENTS, list(&[workload("web", 0)])),
        (POLICIES, refused()),
    ]);
    // `pay` has no Pod: its Deployment is at 0. `shop` has one, and its own workloads are
    // not asked for.
    let reach = way(&server, &start(), &state(&[web_pod("web-1", true)])).await;
    assert!(matches!(first(&reach).0, BreakKind::ScaledToZero { .. }));
    assert_eq!((reach.breaks.len(), reach.breaks[0].service), (1, Some(1)));
    assert!(server.requests_to(DEPLOYMENTS).is_empty());
    assert_eq!(server.requests_to(PAY_DEPLOYMENTS).len(), 1);
    // A right that is missing in one namespace says nothing of the other.
    let read = |index: usize| reach.services[index].policies.read.clone();
    assert!(matches!(read(0), ChainRead::Forbidden { .. }));
    assert_eq!(read(1), ChainRead::Listed);
    let facts = facts(&server, &start()).await;
    let before = server.requests().len();
    super::read(&server, &start(), &facts.refused).await;
    let again: Vec<String> = server.requests()[before..]
        .iter()
        .map(|sent| sent.path.clone())
        .collect();
    assert!(
        !again.contains(&POLICIES.to_string()),
        "refused: asked once"
    );
    assert!(again.contains(&PAY_POLICIES.to_string()));
}

#[tokio::test]
async fn behind_a_weight_of_0_nothing_stops_a_request() {
    let mut old = service();
    old["metadata"]["name"] = json!("api");
    old["spec"]["selector"] = json!({"app": "api"});
    let refs = |weight: u32| json!([web_ref(), {"name": "api", "port": 80, "weight": weight}]);
    let answers = |weight| vec![to(refs(weight)), (API_SERVICE, ok(&old))];
    let reach = from_gateway(answers(0)).await;
    let expected = (&BreakKind::NoPodSelected, BreakGravity::Attention, false);
    assert_eq!(first(&reach), expected);
    assert!(reach.services[1].idle && !reach.services[0].idle && !reach.fails());
    let reach = from_gateway(answers(1)).await;
    let expected = (&BreakKind::NoPodSelected, BreakGravity::Critical, true);
    assert_eq!(first(&reach), expected);
    // The same Service twice: what gets requests counts, with the port it asks for.
    let twice = json!([{"name": "web", "port": 9, "weight": 0}, web_ref()]);
    let reach = from_gateway(vec![to(twice)]).await;
    assert!(reach.breaks.is_empty(), "{:?}", reach.breaks);
    assert_eq!(reach.services[0].asked, ["80"]);
}

#[tokio::test]
async fn behind_the_service_the_way_is_the_one_of_an_ingress() {
    let reach = from_route(vec![no_address()], &[web_pod("web-1", false)]).await;
    let expected = (&BreakKind::NoPodReady, BreakGravity::Critical, true);
    assert_eq!(first(&reach), expected);
    // What stops a request first is said first.
    let conditions = [condition("Accepted", "False", "NoMatchingParent", 2)];
    let answers = json!([answer(&parent("public"), &conditions)]);
    let route = with("/status/parents", answers);
    let reach = from_route(vec![route, no_address()], &[web_pod("web-1", false)]).await;
    assert!(matches!(
        first(&reach).0,
        BreakKind::RouteNotAccepted { .. }
    ));
    assert_eq!(reach.breaks[1].what, BreakKind::NoPodReady);
}
