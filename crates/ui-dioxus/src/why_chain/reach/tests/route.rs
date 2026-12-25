//! The way of a request through a Gateway and its HTTPRoute.

use kd_api::reach::{GatewayHop, Route, RouteHop, RouteTo, Verdict};

use super::*;
use crate::fixture::reach::{at_gateway, from_route, gateway, pod, route, route_hop, verdict};

/// The route to the port 80 of `web`, through the Gateway `public`.
fn to_web(gateway: GatewayHop) -> RouteHop {
    route_hop(
        vec![gateway],
        vec![route("shop.example.com/", "web", "80", None)],
    )
}

/// The Service `web`, whole.
fn web() -> Vec<ServiceHop> {
    vec![asked(hop("web"))]
}

/// A Gateway that did not take the route.
fn closed() -> GatewayHop {
    GatewayHop {
        accepted: false,
        ..gateway("public")
    }
}

/// A proven break of the first Gateway, which stops every request.
fn shut(what: BreakKind) -> Vec<ReachBreak> {
    vec![at_gateway(what, BreakGravity::Critical, true, 0)]
}

fn raw(node: &WhyNode) -> (&str, &str) {
    let raw = node.raw.as_ref().expect("the words of the controller");
    (&raw.head, &raw.message)
}

fn rows(chain: &WhyChain) -> Vec<(String, String)> {
    let facts = chain.facts.as_ref().expect("the routes");
    facts
        .rows
        .iter()
        .map(|(from, to, _)| (plain_spaces(from), plain_spaces(to)))
        .collect()
}

#[test]
fn a_whole_way_goes_up_to_the_gateway() {
    let chain = draw(from_route(to_web(gateway("public")), web(), Vec::new()));
    assert_eq!(title(&chain), "shop : rien ne bloque sur le chemin vérifié");
    assert_eq!(
        way(&chain)[2..],
        [
            "← pointe vers",
            "EndpointSlice shop/web-x7k2p",
            "← adresses",
            "Service shop/web",
            "← envoie vers le port 80",
            "HTTPRoute shop/shop",
            "← envoie vers",
            "Gateway infra/public",
        ]
    );
    let node = |kind: &str| {
        let mut nodes = chain.lines.iter().filter_map(|line| match line {
            WhyLine::Node(node) if node.kind == kind => Some(node),
            _ => None,
        });
        nodes.next().expect("a node")
    };
    assert_eq!(node("HTTPRoute").place, Place::Start);
    assert_eq!(node("HTTPRoute").state.as_deref(), Some("Accepted"));
    let public = node("Gateway");
    assert_eq!(public.state.as_deref(), Some("Programmed"));
    assert_eq!(sentence(public), "Classe envoy");
    assert_eq!(raw(public), ("status.addresses", "203.0.113.10"));
    let outcome = plain_spaces(chain.outcome.as_deref().expect("what was checked"));
    assert_eq!(
        outcome,
        "Vérifié : HTTPRoute, Gateway, Service, EndpointSlice, Pod, NetworkPolicy. L'app n'a \
         envoyé aucune requête au Service."
    );
    let open = chain.open.as_ref().expect("the next step");
    assert_eq!(open.target, service("web"));
}

#[test]
fn a_gateway_that_is_missing_comes_first_and_the_route_is_attached_to_it() {
    let gone = GatewayHop {
        exists: false,
        ..closed()
    };
    let chain = draw(from_route(
        to_web(gone),
        web(),
        shut(BreakKind::GatewayMissing),
    ));
    assert_eq!(title(&chain), "La Gateway infra/public n'existe pas");
    assert_eq!(
        way(&chain),
        [
            "Gateway infra/public",
            "← rattachée à",
            "HTTPRoute shop/shop",
        ]
    );
    assert!(cause(&chain).absent && chain.open.is_none());
    assert_eq!(chain.header.gravity, Some(Gravity::Critical));
    assert_eq!(chain.header.affected.as_deref(), Some("1 route"));
}

#[test]
fn a_class_that_is_missing_stands_before_its_gateway() {
    let mut silent = closed();
    silent.programmed = false;
    silent.class_read = Some(ChainRead::Listed);
    let what = BreakKind::GatewayClassMissing {
        class: "envoy".to_string(),
    };
    let chain = draw(from_route(to_web(silent), web(), shut(what)));
    assert_eq!(title(&chain), "La GatewayClass envoy n'existe pas");
    assert_eq!(
        way(&chain),
        [
            "GatewayClass envoy",
            "← classe",
            "Gateway infra/public",
            "← rattachée à",
            "HTTPRoute shop/shop",
        ]
    );
}

#[test]
fn what_the_controller_says_of_a_gateway_is_the_proof() {
    let said = verdict("ResolvedRefs", "InvalidCertificateRef", "Secret not found");
    let what = BreakKind::ListenerNotReady {
        listener: "https".to_string(),
        verdict: said,
    };
    let chain = draw(from_route(to_web(gateway("public")), web(), shut(what)));
    assert_eq!(
        title(&chain),
        "Le listener https de la Gateway infra/public n'est pas prêt"
    );
    let node = cause(&chain);
    assert_eq!(
        sentence(node),
        "Le contrôleur de la Gateway donne la raison : InvalidCertificateRef"
    );
    assert_eq!(
        raw(node),
        ("ResolvedRefs · InvalidCertificateRef", "Secret not found")
    );
    assert_eq!(node.state, None, "not `Programmed` under what is wrong");
    let open = chain.open.as_ref().expect("the Gateway");
    assert_eq!(open.label, "Ouvrir la Gateway");
    assert_eq!(open.target, gateway("public").key);

    // Without a message, the reason is the proof.
    let what = BreakKind::GatewayNotReady {
        verdict: verdict("Programmed", "NoResources", ""),
    };
    let chain = draw(from_route(to_web(gateway("public")), web(), shut(what)));
    assert_eq!(title(&chain), "La Gateway infra/public n'est pas prête");
    assert_eq!(raw(cause(&chain)), ("Programmed", "NoResources"));
}

#[test]
fn a_route_that_is_refused_says_why_in_plain_words() {
    let refused = |reason: &str, asked: &[&str], listeners: bool| {
        let mut hop = closed();
        hop.asked = asked.iter().map(|name| name.to_string()).collect();
        if !listeners {
            (hop.exists, hop.listeners) = (false, Vec::new());
            hop.read = super::refused("get", "gateways.gateway.networking.k8s.io");
        }
        let what = BreakKind::RouteNotAccepted {
            verdict: verdict("Accepted", reason, "refused"),
        };
        draw(from_route(to_web(hop), web(), shut(what)))
    };
    let chain = refused("NotAllowedByListeners", &[], true);
    assert_eq!(title(&chain), "La Gateway infra/public n'accepte pas shop");
    assert_eq!(
        way(&chain),
        [
            "HTTPRoute shop/shop",
            "← n'accepte pas",
            "Gateway infra/public",
        ]
    );
    let node = cause(&chain);
    assert!(sentence(node).contains("allowedRoutes"));
    assert_eq!(node.state, None);
    assert_eq!(raw(node), ("Accepted · NotAllowedByListeners", "refused"));
    let tags: Vec<&str> = node.tags.iter().map(|tag| tag.class).collect();
    assert_eq!(tags, ["root", "start"]);

    let said = |reason: &str, asked: &[&str], listeners: bool| {
        sentence(cause(&refused(reason, asked, listeners)))
    };
    let listeners = "http 80/HTTP, https 443/HTTPS *.example.com";
    assert_eq!(
        said("NoMatchingParent", &["web"], true),
        format!(
            "La route demande le listener web, que la Gateway n'a pas. Ses listeners : {listeners}"
        )
    );
    assert_eq!(
        said("NoMatchingListenerHostname", &[], true),
        format!(
            "Les listeners de la Gateway ne prennent aucun nom d'hôte de cette route : {listeners}"
        )
    );
    // Another reason, or a Gateway that cannot be read: only what the controller says.
    let plain = "Le contrôleur de la Gateway donne la raison :";
    assert!(said("UnsupportedValue", &[], true).starts_with(plain));
    assert!(said("NoMatchingParent", &["web"], false).starts_with(plain));
    let notes = notes(&refused("NotAllowedByListeners", &[], false));
    assert!(
        notes[0].contains("kubectl auth can-i get gateways.gateway.networking.k8s.io"),
        "{notes:?}"
    );
    assert!(notes[0].contains("--namespace infra"), "its own namespace");
}

#[test]
fn a_silent_controller_is_a_probable_cause() {
    let silence = at_gateway(BreakKind::RouteUnanswered, BreakGravity::Critical, false, 0);
    let chain = draw(from_route(to_web(closed()), web(), vec![silence]));
    assert!(chain.header.probable);
    assert_eq!(
        title(&chain),
        "Aucun contrôleur n'a encore répondu pour shop sur la Gateway infra/public"
    );
    // Nothing says that this Gateway sends anything.
    let edge = chain.lines.iter().find_map(|line| match line {
        WhyLine::Edge(edge) => Some((edge.label.as_str(), edge.upward)),
        _ => None,
    });
    assert_eq!(edge, Some(("rattachée à", false)));
}

#[test]
fn a_break_of_the_route_itself_keeps_its_gateways() {
    let cases: [(BreakKind, &str); 3] = [
        (
            BreakKind::BackendRefused {
                verdict: verdict("ResolvedRefs", "InvalidKind", "unknown kind"),
            },
            "Un backend de shop ne peut pas être utilisé",
        ),
        (
            BreakKind::RulesLeftOut {
                verdict: verdict("PartiallyInvalid", "UnsupportedValue", "Dropped Rule 2"),
            },
            "Des règles de shop sont ignorées",
        ),
        (
            BreakKind::NoBackend,
            "Des règles de shop n'ont aucun backend",
        ),
    ];
    for (what, expected) in cases {
        let found = found(what, BreakGravity::Critical, true, None);
        let chain = draw(from_route(to_web(gateway("public")), web(), vec![found]));
        assert_eq!(title(&chain), expected);
        assert_eq!(way(&chain)[0], "HTTPRoute shop/shop");
        assert_eq!(way(&chain)[2], "Gateway infra/public");
    }
    let alone = found(BreakKind::NoGateway, BreakGravity::Critical, true, None);
    let chain = draw(from_route(
        route_hop(Vec::new(), Vec::new()),
        web(),
        vec![alone],
    ));
    assert_eq!(title(&chain), "shop n'est rattachée à aucune Gateway");
    assert_eq!(way(&chain), ["HTTPRoute shop/shop"]);
}

#[test]
fn a_service_of_another_namespace_without_a_grant() {
    let mut pay = asked(hop("web"));
    pay.key.namespace = Some("pay".to_string());
    pay.grants_read = Some(ChainRead::Listed);
    let to = RouteTo::Service {
        namespace: "pay".to_string(),
        name: "web".to_string(),
        port: Some("80".to_string()),
        weight: None,
    };
    let line = Route {
        from: "shop.example.com/".to_string(),
        to,
    };
    let hop = route_hop(vec![gateway("public")], vec![line]);
    let chain = draw(from_route(
        hop.clone(),
        vec![pay.clone()],
        vec![stopped(BreakKind::NotGranted)],
    ));
    assert_eq!(
        title(&chain),
        "Le namespace pay n'autorise pas shop à utiliser le Service web"
    );
    assert!(sentence(cause(&chain)).contains("ReferenceGrant"));
    assert_eq!(cause(&chain).raw, None, "its ports prove nothing here");
    assert_eq!(rows(&chain)[0].1, "pay/web:80");
    assert_eq!(chain.header.affected.as_deref(), Some("1 route"));
    // The list of the grants is refused: said, with the namespace to ask for.
    pay.grants_read = Some(refused("list", "referencegrants.gateway.networking.k8s.io"));
    let chain = draw(from_route(hop, vec![pay], Vec::new()));
    assert_eq!(
        title(&chain),
        "shop : rien ne bloque dans ce qui a pu être lu"
    );
    assert!(
        notes(&chain)[0].contains("--namespace pay"),
        "{:?}",
        notes(&chain)
    );
}

#[test]
fn weights_and_other_backends_are_shown_and_not_judged() {
    let to = |to: RouteTo| Route {
        from: "shop.example.com/x".to_string(),
        to,
    };
    let lines = vec![
        route("shop.example.com/", "web", "80", Some(100)),
        route("shop.example.com/", "old", "80", Some(0)),
        to(RouteTo::Other {
            name: Some("InferencePool llm".to_string()),
        }),
        to(RouteTo::Redirect),
        to(RouteTo::Nothing),
    ];
    let mut old = without_pods("old");
    old.idle = true;
    let mut hop = route_hop(vec![gateway("public"), gateway("internal")], lines);
    hop.more_gateways = 2;
    hop.other_parents = vec!["Service shop/web".to_string()];
    let lead = found(
        BreakKind::NoPodSelected,
        BreakGravity::Attention,
        false,
        Some(1),
    );
    let mut services = web();
    services.push(old);
    let chain = draw(from_route(hop, services, vec![lead]));
    assert!(chain.cause().is_none(), "a Service that gets nothing");
    let ends: Vec<String> = rows(&chain).into_iter().map(|(_, to)| to).collect();
    assert_eq!(
        ends,
        [
            "web:80, poids 100",
            "old:80, poids 0",
            "InferencePool llm (pas un Service)",
            "redirection",
            "aucun backend",
        ]
    );
    let idle = chain.lines.iter().find_map(|line| match line {
        WhyLine::Node(node) if node.name == "shop/old" => Some((node.state.clone(), node.tone)),
        _ => None,
    });
    assert_eq!(idle, Some((Some("Poids 0".to_string()), Tone::Neutral)));
    assert_eq!(
        notes(&chain),
        [
            "Rattachée aussi à Service shop/web : pas une Gateway, pas suivi",
            "2 autres Gateways n'ont pas été suivies",
        ]
    );
    assert_eq!(
        way(&chain).last().map(String::as_str),
        Some("Gateway infra/internal")
    );
}

#[test]
fn behind_the_route_a_pod_is_still_the_cause() {
    let mut through = gateway("public");
    through.asked = vec!["https".to_string()];
    let services = vec![asked(not_ready("web"))];
    let chain = draw(from_route(
        to_web(through),
        services,
        vec![stopped(BreakKind::NoPodReady)],
    ));
    assert_eq!(cause(&chain).kind, "Pod");
    let last = way(&chain);
    assert_eq!(
        last[last.len() - 3..],
        [
            "HTTPRoute shop/shop",
            "← envoie par le listener https",
            "Gateway infra/public",
        ]
    );
    let open = chain.open.as_ref().expect("the Pod");
    assert_eq!(open.target, pod("web-7d9f6b5c4-2xkqp"));
}

/// Every sentence of a break finds its values, in every language.
#[test]
fn no_sentence_keeps_a_hole() {
    let verdict = || -> Verdict { verdict("Accepted", "Reason", "message") };
    let kinds = [
        BreakKind::NoGateway,
        BreakKind::GatewayMissing,
        BreakKind::GatewayClassMissing {
            class: "envoy".to_string(),
        },
        BreakKind::GatewayNotReady { verdict: verdict() },
        BreakKind::ListenerNotReady {
            listener: "https".to_string(),
            verdict: verdict(),
        },
        BreakKind::RouteNotAccepted { verdict: verdict() },
        BreakKind::RouteUnanswered,
        BreakKind::BackendRefused { verdict: verdict() },
        BreakKind::RulesLeftOut { verdict: verdict() },
        BreakKind::NoBackend,
    ];
    for locale in kd_catalog::Locale::ALL {
        let catalog = Catalog::new(locale);
        for what in &kinds {
            let breaks = shut(what.clone());
            let reach = from_route(to_web(closed()), web(), breaks);
            let key = reach.start.clone();
            let state = ReachState::Read {
                reach: Box::new(reach),
            };
            let input = ReachInput {
                key: &key,
                state: &state,
                events: &[],
            };
            let WhyState::Shown(chain) = reach_chain(&catalog, input, false, false, None, NOW)
            else {
                panic!("no chain");
            };
            let text = format!("{} {}", title(&chain), sentence(cause(&chain)));
            assert!(!text.contains('{'), "{locale:?}: {text}");
        }
    }
}
