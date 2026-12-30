//! The "Pourquoi ?" of a Service, an Ingress and an HTTPRoute on screen, rendered headless with
//! dioxus-ssr in French: the way of a request, whole and broken at each place, its tab and
//! its dot, and its keys. With `KD_DIOXUS_DUMP_DIR` the pages are written, in both lights.

use std::sync::Arc;

use dioxus::prelude::*;
use kd_api::detail::{DetailEvent, DetailEventType, DetailSummary, DetailTab};
use kd_api::reach::{
    BreakGravity, BreakKind, GatewayHop, IngressHop, Reach, ReachBreak, Route, RouteHop, RouteTo,
    ServiceHop,
};
use kd_api::resources::{KindCategory, KindList, ResourceId, ResourceKind};
use kd_api::view::TableId;
use kd_api::{Command, Kind, ObjectKey};
use kd_catalog::Catalog;
use kd_tokens::room::Light;
use kd_ui_dioxus::fixture::fleet::dump_page_at;
use kd_ui_dioxus::fixture::reach::{
    at_gateway, data, deployment, found, from_ingress, from_route, gateway, hop, http_route,
    ingress, ingress_hop, not_ready, pod, refused, route, route_hop, serve, service, stopped,
    to_service, verdict, without_pods, wrong_label,
};
use kd_ui_dioxus::fixture::{
    NOW, certificate, certificate_failing_fields, detail_ui, eso_ui, eso_view, failing_issuance,
    resource_detail,
};
use kd_ui_dioxus::keys::{Effect, open_drawer, opened_tab};
use kd_ui_dioxus::protected::fixture::live_fixture;
use kd_ui_dioxus::source::{Fixture, Source};
use kd_ui_dioxus::state::{Screen, UiState, WindowSize};
use kd_ui_dioxus::ui::icons::frame::FrameIcon;
use kd_ui_dioxus::ui::{App, AppContext};

const WINDOW: WindowSize = WindowSize {
    width: 1440.0,
    height: 900.0,
};

/// The page `name`, drawn twice as the clock does. Written in both modes for a look at it
/// when `KD_DIOXUS_DUMP_DIR` is set. Returned with plain spaces before the French colons.
fn page(name: &str, fixture: Fixture, mut ui: UiState) -> String {
    // Over the list the object belongs to.
    if let Some(Kind::Resource(id)) = ui.detail.as_ref().map(|detail| detail.key.kind) {
        ui.screen = Screen::Kind(id);
    }
    let source = Source::fixture(fixture);
    let draw = |name: &str, light: Light| {
        let catalog = Catalog::french_utc();
        let mut ui = ui.clone();
        ui.window = WINDOW;
        ui.light.system = light;
        let context = AppContext {
            source: source.clone(),
            catalog: catalog.clone(),
            preferences: None,
            initial: ui,
            downloads: None,
        };
        let mut dom = VirtualDom::new(App).with_root_context(context);
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        dom.mark_all_dirty();
        dom.render_immediate_to_vec();
        assert_eq!(dioxus_ssr::render(&dom), html, "{name}, drawn again");
        dump_page_at(name, &html, &catalog, WINDOW);
        html
    };
    draw(&format!("{name}-night"), Light::Night);
    draw(name, Light::Day).replace(['\u{a0}', '\u{202f}'], " ")
}

/// `text` as the renderer escapes it in a text node.
fn esc(text: &str) -> String {
    text.replace('&', "&#38;").replace('\'', "&#39;")
}

fn in_order(text: &str, parts: &[&str]) {
    let mut last = 0;
    for part in parts {
        let part = esc(part);
        let at = text[last..]
            .find(&part)
            .unwrap_or_else(|| panic!("{part} missing or out of order in {}", &text[last..]));
        last += at + part.len();
    }
}

/// The detail of `start`; `way` is what the host said of its way, if anything yet.
fn detail(start: ObjectKey, way: Option<Reach>, events: Vec<DetailEvent>) -> Fixture {
    let mut detail = resource_detail(start, Vec::new(), None);
    detail.events = events;
    if let DetailSummary::Resource(summary) = &mut detail.summary {
        let (kind, version) = if detail.key == ingress() {
            ("Ingress", "networking.k8s.io/v1")
        } else if detail.key == http_route() {
            ("HTTPRoute", "gateway.networking.k8s.io/v1")
        } else {
            ("Service", "v1")
        };
        summary.kind_name = kind.to_string();
        summary.api_version = version.to_string();
    }
    let mut fixture = live_fixture(detail);
    serve(&mut fixture);
    fixture.data.reach = way.map(data);
    fixture
}

/// The Why tab of the way.
fn draw(name: &str, way: Reach) -> String {
    let mut ui = detail_ui(way.start.clone(), DetailTab::Why);
    ui.why.toggle_leads(&way.start);
    chain(&page(
        name,
        detail(way.start.clone(), Some(way), Vec::new()),
        ui,
    ))
}

/// The chain, from its first class to the end of the page.
fn chain(html: &str) -> String {
    html[html.find("chain inline").expect("the chain")..].to_string()
}

fn shop() -> IngressHop {
    ingress_hop(&[
        ("shop.example.com/", "web", "80"),
        ("shop.example.com/api", "api", "8080"),
        ("shop.example.com/cart", "web", "80"),
    ])
}

fn asked(mut hop: ServiceHop, port: &str) -> ServiceHop {
    hop.asked = vec![port.to_string()];
    hop
}

#[test]
fn a_service_whose_selector_is_wrong() {
    let html = draw(
        "reach-label",
        to_service(wrong_label("web"), vec![stopped(BreakKind::NoPodSelected)]),
    );
    in_order(
        &html,
        &[
            "Critique",
            "ne correspond à aucun Pod",
            "Cause racine",
            "Service shop/web",
            "lu à",
            "2 Pods ont tous les autres labels, mais tier=back au lieu de front",
            "spec.selector",
            "app=web,tier=front",
            "Copier la chaîne",
        ],
    );
    assert!(!html.contains("Ouvrir le Service"), "it is already open");
    assert!(!html.contains("n'a envoyé aucune"), "only when it is whole");
}

#[test]
fn an_ingress_whose_pods_are_not_ready_stands_from_left_to_right() {
    let web = asked(not_ready("web"), "80");
    let html = draw(
        "reach-not-ready",
        from_ingress(
            shop(),
            vec![web, asked(hop("api"), "8080")],
            vec![stopped(BreakKind::NoPodReady)],
        ),
    );
    in_order(
        &html,
        &[
            "Critique",
            "Pod shop/web-7d9f6b5c4-2xkqp",
            "2 routes",
            "CrashLoopBackOff",
            "shop/web-7d9f6b5c4-9wz4t",
            "pointe vers",
            "EndpointSlice",
            "Adresses prêtes : 0. Pas prêtes : 2",
            "adresses",
            "0/2 Pod prêt",
            "envoie vers le port 80",
            "Ingress",
            "Départ",
            "Classe nginx",
            "Routes",
            "shop.example.com/api",
            "api:8080",
            "Ouvrir le Pod",
        ],
    );
    assert!(html.contains("across s4"), "four steps side by side");
}

/// The icon of a step is the one of its kind in the sidebar; a kind without an icon of its own
/// has the one of its section.
#[test]
fn a_step_has_the_icon_of_its_kind() {
    let html = draw(
        "reach-icons",
        from_ingress(
            shop(),
            vec![asked(not_ready("web"), "80")],
            vec![stopped(BreakKind::NoPodReady)],
        ),
    );
    assert_eq!(icon_of(&html, "Pod"), shape(FrameIcon::Pods));
    assert_eq!(icon_of(&html, "Service"), shape(FrameIcon::Services));
    assert_eq!(icon_of(&html, "Ingress"), shape(FrameIcon::Ingresses));
    assert_eq!(icon_of(&html, "EndpointSlice"), shape(FrameIcon::Network));

    let secrets = page("chain-icons-secrets", eso_view(), eso_ui());
    let shield = shape(FrameIcon::ExternalSecrets);
    assert_eq!(icon_of(&secrets, "SecretStore"), shield);
    assert_eq!(icon_of(&secrets, "ExternalSecret"), shield);

    let key = certificate("shop-tls");
    let issuance = Some(failing_issuance(NOW));
    let detail = resource_detail(key.clone(), certificate_failing_fields(), issuance);
    let mut fixture = live_fixture(detail);
    fixture.kinds = Arc::new(KindList {
        kinds: [
            ("certificates", "Certificate"),
            ("certificaterequests", "CertificateRequest"),
        ]
        .map(|(plural, name)| cert_manager_kind(plural, name))
        .to_vec(),
        ..KindList::default()
    });
    let certificates = page(
        "chain-icons-certificate",
        fixture,
        detail_ui(key, DetailTab::Why),
    );
    let seal = shape(FrameIcon::CertManager);
    assert_eq!(icon_of(&certificates, "Certificate"), seal);
    assert_eq!(icon_of(&certificates, "CertificateRequest"), seal);
}

/// The shape of the icon of the first step of `kind` in a chain.
fn icon_of(html: &str, kind: &str) -> Vec<String> {
    let name = html
        .find(&format!("class=\"kn\">{kind}<"))
        .unwrap_or_else(|| panic!("no {kind}"));
    let from = html[..name].rfind("<svg").expect("its icon");
    paths(&html[from..name])
}

/// The shape of `icon`.
fn shape(icon: FrameIcon) -> Vec<String> {
    paths(&dioxus_ssr::render_element(icon.draw(13)))
}

fn paths(svg: &str) -> Vec<String> {
    let paths = svg.split(" d=\"").skip(1);
    let paths = paths.filter_map(|rest| rest.split('"').next());
    paths.map(str::to_string).collect()
}

/// A kind of cert-manager, among the custom resources of the sidebar.
fn cert_manager_kind(plural: &str, name: &str) -> ResourceKind {
    let id = ResourceId::of("cert-manager.io", plural);
    ResourceKind {
        id,
        kind: Kind::Resource(id),
        name: name.to_string(),
        group: "cert-manager.io".to_string(),
        version: "v1".to_string(),
        plural: plural.to_string(),
        namespaced: true,
        can_list: true,
        can_watch: true,
        category: KindCategory::Custom,
        dedicated_page: false,
    }
}

#[test]
fn an_ingress_that_sends_to_a_service_that_does_not_exist() {
    let mut absent = asked(hop("api"), "8080");
    absent.exists = false;
    let secret = BreakKind::TlsSecretMissing {
        secret: "shop-tls".to_string(),
    };
    let html = draw(
        "reach-no-service",
        from_ingress(
            shop(),
            vec![asked(hop("web"), "80"), absent],
            vec![
                found(
                    BreakKind::ServiceMissing,
                    BreakGravity::Critical,
                    true,
                    Some(1),
                ),
                found(secret, BreakGravity::Attention, true, None),
            ],
        ),
    );
    in_order(
        &html,
        &[
            "Critique",
            "n'existe pas",
            "Service shop/api",
            "1 route",
            "Introuvable",
            "Une règle envoie vers un Service absent du namespace shop",
            "envoie vers le port 8080",
            "Autres pistes (1)",
            "Le Secret TLS shop-tls n'existe pas",
        ],
    );
}

#[test]
fn a_port_name_no_pod_declares() {
    let mut wrong = hop("web");
    wrong.ports[0].target = "web".to_string();
    wrong.ports[0].declared_by = 0;
    let what = BreakKind::TargetPortUnknown {
        port: 80,
        target: "web".to_string(),
    };
    let html = draw("reach-port", to_service(wrong, vec![stopped(what)]));
    in_order(
        &html,
        &[
            "ne déclare de port nommé",
            "Ses Pods déclarent : http 8080/TCP",
            "spec.ports",
            "web 80 → web/TCP",
        ],
    );
}

#[test]
fn a_whole_way_never_says_that_it_works() {
    let lead = BreakKind::TargetPortUndeclared {
        port: 80,
        target: "9090".to_string(),
    };
    let html = draw(
        "reach-whole",
        to_service(
            hop("web"),
            vec![found(lead, BreakGravity::Attention, false, Some(0))],
        ),
    );
    in_order(
        &html,
        &[
            "rien ne bloque sur le chemin vérifié",
            "Vérifié : Service, EndpointSlice, Pod, NetworkPolicy. L'app n'a envoyé aucune",
            "Prêt",
            "2/2 Pods prêts",
            "Autres pistes (1)",
            "Un conteneur peut écouter sans le déclarer",
        ],
    );
    assert!(!html.contains("Cause racine") && !html.contains("Critique"));
}

#[test]
fn a_workload_at_0_and_a_refused_step() {
    let what = BreakKind::ScaledToZero {
        workload: deployment("web", 0),
    };
    let chosen = found(what, BreakGravity::Expected, true, Some(0));
    let html = draw("reach-zero", to_service(without_pods("web"), vec![chosen]));
    in_order(
        &html,
        &[
            "est à 0 réplica",
            "Deployment",
            "0 réplica",
            "Ce n'est pas une panne",
            "sélectionne les Pods de",
            "Ouvrir le Deployment",
        ],
    );
    assert!(!html.contains("Cause racine") && !html.contains("Critique"));

    let mut partly = hop("web");
    partly.slices.read = refused("list", "endpointslices.discovery.k8s.io");
    partly.slices.names.clear();
    partly.policies.names = vec!["deny-all".to_string()];
    let html = draw("reach-refused", to_service(partly, Vec::new()));
    in_order(
        &html,
        &[
            "rien ne bloque dans ce qui a pu être lu",
            "À vérifier : une NetworkPolicy limite ce qui entre dans ces Pods (deny-all)",
            "Voir qui peut entrer",
            "list est refusé sur endpointslices.discovery.k8s.io.",
            "kubectl auth can-i list endpointslices.discovery.k8s.io --namespace shop --context=",
        ],
    );
    // In mono, and it can be taken away.
    let command = "<code id=\"kd-why-command-1\" class=\"mono selectable\">kubectl auth can-i ";
    assert!(html.contains(command), "{html}");
    assert_eq!(html.matches(">Copier la commande</button>").count(), 1);
}

#[test]
fn a_load_balancer_that_waits_shows_its_event() {
    let event = DetailEvent {
        event_type: DetailEventType::Warning,
        reason: Some("SyncLoadBalancerFailed".to_string()),
        message: Some("no available addresses in the pool".to_string()),
        count: 4,
        first_at: Some(NOW),
        last_at: Some(NOW),
    };
    let pending = found(
        BreakKind::NoExternalAddress,
        BreakGravity::Attention,
        true,
        Some(0),
    );
    let way = to_service(hop("web"), vec![pending]);
    let html = page(
        "reach-balancer",
        detail(service("web"), Some(way), vec![event]),
        detail_ui(service("web"), DetailTab::Why),
    );
    in_order(
        &chain(&html),
        &[
            "À surveiller",
            "n'a pas encore d'adresse externe",
            "SyncLoadBalancerFailed",
            "no available addresses in the pool",
        ],
    );
}

/// Two versions of the Service behind the Gateways `gateways`.
fn canary(gateways: Vec<GatewayHop>) -> RouteHop {
    let from = "shop.example.com/";
    route_hop(
        gateways,
        vec![
            route(from, "web", "80", Some(90)),
            route(from, "web-next", "80", Some(10)),
            Route {
                from: "shop.example.com/old".to_string(),
                to: RouteTo::Redirect,
            },
        ],
    )
}

fn both() -> Vec<ServiceHop> {
    vec![asked(hop("web"), "80"), asked(hop("web-next"), "80")]
}

fn closed() -> GatewayHop {
    GatewayHop {
        accepted: false,
        ..gateway("public")
    }
}

#[test]
fn a_whole_way_from_the_gateway() {
    let html = draw(
        "reach-route-whole",
        from_route(canary(vec![gateway("public")]), both(), Vec::new()),
    );
    in_order(
        &html,
        &[
            "rien ne bloque sur le chemin vérifié",
            "Vérifié : HTTPRoute, Gateway, Service, EndpointSlice, Pod, NetworkPolicy.",
            "Service",
            "envoie vers",
            "HTTPRoute",
            "Départ",
            "Accepted",
            "envoie vers",
            "Gateway",
            "Programmed",
            "infra/public",
            "Classe envoy",
            "203.0.113.10",
            "Routes",
            "web:80, poids 90",
            "web-next:80, poids 10",
            "redirection",
        ],
    );
    assert!(!html.contains("Cause racine") && !html.contains("Critique"));
}

#[test]
fn a_gateway_that_refuses_the_route() {
    let message = "No listener of the Gateway allows routes from the namespace shop";
    let what = BreakKind::RouteNotAccepted {
        verdict: verdict("Accepted", "NotAllowedByListeners", message),
    };
    let shut = at_gateway(what, BreakGravity::Critical, true, 0);
    let html = draw(
        "reach-route-refused",
        from_route(canary(vec![closed()]), both(), vec![shut]),
    );
    in_order(
        &html,
        &[
            "Critique",
            "La Gateway",
            "infra/public",
            "n'accepte pas",
            "Cause racine",
            "HTTPRoute",
            "shop/shop",
            "3 routes",
            "leurs allowedRoutes filtrent les namespaces",
            "Accepted · NotAllowedByListeners",
            message,
            "n'accepte pas",
            "Gateway",
            "Routes",
        ],
    );
    assert!(!html.contains("Ouvrir le HTTPRoute"), "it is already open");
}

#[test]
fn a_listener_without_its_certificate_opens_the_gateway() {
    let what = BreakKind::ListenerNotReady {
        listener: "https".to_string(),
        verdict: verdict(
            "ResolvedRefs",
            "InvalidCertificateRef",
            "Secret infra/shop-tls does not exist",
        ),
    };
    let found = at_gateway(what, BreakGravity::Attention, true, 0);
    let html = draw(
        "reach-route-listener",
        from_route(canary(vec![gateway("public")]), both(), vec![found]),
    );
    in_order(
        &html,
        &[
            "À surveiller",
            "Le listener",
            "n'est pas prêt",
            "Gateway",
            "infra/public",
            "donne la raison : InvalidCertificateRef",
            "ResolvedRefs · InvalidCertificateRef",
            "Secret infra/shop-tls does not exist",
            "rattachée à",
            "HTTPRoute",
            "Départ",
            "Ouvrir la Gateway",
        ],
    );
}

#[test]
fn a_route_to_a_pod_that_is_not_ready_is_read_from_top_to_bottom() {
    let services = vec![asked(not_ready("web"), "80"), asked(hop("web-next"), "80")];
    let html = draw(
        "reach-route-not-ready",
        from_route(
            canary(vec![gateway("public"), gateway("internal")]),
            services,
            vec![stopped(BreakKind::NoPodReady)],
        ),
    );
    in_order(
        &html,
        &[
            "Critique",
            "Pod shop/web-7d9f6b5c4-2xkqp",
            "1 route",
            "EndpointSlice",
            "0/2 Pod prêt",
            "envoie vers le port 80",
            "HTTPRoute",
            "Départ",
            "infra/public",
            "infra/internal",
            "Ouvrir le Pod",
        ],
    );
    assert!(
        !html.contains("chain inline across"),
        "more than four steps"
    );
}

#[test]
fn a_service_of_another_namespace_that_gives_no_right() {
    let mut pay = asked(hop("web"), "80");
    pay.key.namespace = Some("pay".to_string());
    let to = RouteTo::Service {
        namespace: "pay".to_string(),
        name: "web".to_string(),
        port: Some("80".to_string()),
        weight: None,
    };
    let from = "shop.example.com/pay".to_string();
    let hop = route_hop(vec![gateway("public")], vec![Route { from, to }]);
    let html = draw(
        "reach-route-grant",
        from_route(hop, vec![pay], vec![stopped(BreakKind::NotGranted)]),
    );
    in_order(
        &html,
        &[
            "Critique",
            "Le namespace",
            "n'autorise pas",
            "Service",
            "pay/web",
            "ReferenceGrant",
            "HTTPRoute",
            "pay/web:80",
            "Ouvrir le Service",
        ],
    );
}

/// The tab is there before anything is known, without its dot; the dot is for a proven
/// problem.
#[test]
fn the_tab_is_always_there_and_its_dot_only_for_a_problem() {
    let overview = |breaks: Vec<ReachBreak>| {
        let way = to_service(hop("web"), breaks);
        let mut ui = detail_ui(service("web"), DetailTab::Overview);
        ui.detail.as_mut().expect("a detail").failing = false;
        let html = page(
            "reach-tab",
            detail(service("web"), Some(way), Vec::new()),
            ui,
        );
        html[html.find("role=\"tablist\"").expect("the tabs")..].to_string()
    };
    let fine = overview(Vec::new());
    assert!(
        fine.contains("Pourquoi") && !fine.contains("En échec"),
        "{fine}"
    );
    let broken = overview(vec![stopped(BreakKind::NoPodReady)]);
    assert!(!broken.contains("juste avant"), "nobody knows since when");
    assert!(broken.contains("En échec"), "{broken}");

    let html = page(
        "reach-reading",
        detail(service("web"), None, Vec::new()),
        detail_ui(service("web"), DetailTab::Why),
    );
    in_order(
        &chain(&html),
        &["Le chemin vers", "Suivi d'une requête jusqu'à ses Pods…"],
    );
}

/// A Pod that keeps the Service from answering opens on its own "Pourquoi ?".
#[test]
fn the_pod_opens_on_its_own_why() {
    let mut ui = detail_ui(service("web"), DetailTab::Why);
    let target = pod("web-7d9f6b5c4-2xkqp");
    let tab = opened_tab(&ui, &target);
    assert_eq!(tab, DetailTab::Why);
    assert_eq!(
        opened_tab(&ui, &deployment("web", 3).key),
        DetailTab::Overview
    );
    let effects = open_drawer(&mut ui, TableId::Pods, target.clone(), tab, true);
    assert_eq!(
        ui.detail.as_ref().map(|detail| (&detail.key, detail.tab)),
        Some((&target, DetailTab::Why))
    );
    let asks = |effect: &Effect| matches!(effect, Effect::Send { command: Command::RequestChain { start }, .. } if *start == target);
    assert!(effects.iter().any(asks), "{effects:?}");
}
