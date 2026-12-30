use kd_api::reach::{BreakGravity, BreakKind};

use super::*;
use crate::fixture::NOW;
use crate::fixture::reach::{
    dated, deployment, found, from_ingress, hop, ingress_hop, manual, not_ready, refused, service,
    stopped, to_service, without_pods, wrong_label,
};

mod route;

fn draw(reach: Reach) -> WhyChain {
    draw_with(reach, &[], false)
}

fn draw_with(reach: Reach, events: &[DetailEvent], expanded: bool) -> WhyChain {
    let key = reach.start.clone();
    let state = ReachState::Read {
        reach: Box::new(reach),
    };
    let input = ReachInput {
        key: &key,
        state: &state,
        events,
    };
    let context = Some("kind-dev");
    match reach_chain(&Catalog::french_utc(), input, expanded, true, context, NOW) {
        WhyState::Shown(chain) => *chain,
        other => panic!("no chain: {other:?}"),
    }
}

fn plain_spaces(text: &str) -> String {
    text.replace(['\u{a0}', '\u{202f}'], " ")
}

fn title(chain: &WhyChain) -> String {
    let parts: Vec<&str> = chain
        .header
        .headline
        .iter()
        .map(|segment| segment.text.as_str())
        .collect();
    plain_spaces(&parts.concat())
}

/// Each step, cause first, then its edge: `Pod shop/web-1`, `pointe vers`…
fn way(chain: &WhyChain) -> Vec<String> {
    chain
        .lines
        .iter()
        .map(|line| match line {
            WhyLine::Node(node) => format!("{} {}", node.kind, node.name),
            WhyLine::Edge(edge) => format!("← {}", edge.label),
            WhyLine::Group(group) => group.summary.clone(),
        })
        .collect()
}

fn notes(chain: &WhyChain) -> Vec<String> {
    let notes = chain.notes.iter();
    notes.map(|note| plain_spaces(&note.text)).collect()
}

fn cause(chain: &WhyChain) -> &WhyNode {
    chain.cause().expect("a cause")
}

fn sentence(node: &WhyNode) -> String {
    plain_spaces(&node.sentence)
}

fn shop() -> IngressHop {
    ingress_hop(&[
        ("shop.example.com/", "web", "80"),
        ("shop.example.com/api", "web", "80"),
    ])
}

fn asked(mut hop: ServiceHop) -> ServiceHop {
    hop.asked = vec!["80".to_string()];
    hop
}

#[test]
fn a_whole_way_says_what_was_checked_and_that_nothing_was_sent() {
    let chain = draw(to_service(hop("web"), Vec::new()));
    assert_eq!(title(&chain), "web : rien ne bloque sur le chemin vérifié");
    assert_eq!(
        way(&chain),
        [
            "Pod shop/web-7d9f6b5c4-2xkqp",
            "Pod shop/web-7d9f6b5c4-9wz4t",
            "← pointe vers",
            "EndpointSlice shop/web-x7k2p",
            "← adresses",
            "Service shop/web",
        ]
    );
    let outcome = plain_spaces(chain.outcome.as_deref().expect("what was checked"));
    assert_eq!(
        outcome,
        "Vérifié : Service, EndpointSlice, Pod, NetworkPolicy. L'app n'a envoyé aucune requête \
         au Service."
    );
    assert!(chain.cause().is_none() && chain.header.gravity.is_none());
    assert!(chain.open.is_none() && chain.others.is_none());
    assert!(notes(&chain).is_empty(), "{:?}", notes(&chain));
}

#[test]
fn the_way_of_an_ingress_ends_with_its_routes() {
    let chain = draw(from_ingress(shop(), vec![asked(hop("web"))], Vec::new()));
    assert_eq!(
        way(&chain)[4..],
        [
            "← adresses",
            "Service shop/web",
            "← envoie vers le port 80",
            "Ingress shop/shop"
        ]
    );
    let facts = chain.facts.as_ref().expect("the routes");
    assert_eq!(facts.rows[1].0, "shop.example.com/api");
    assert_eq!(facts.rows[1].1, "web:80");
    let open = chain.open.as_ref().expect("the next step");
    assert_eq!(open.target, service("web"));
    assert_eq!(steps(&chain.lines).len(), 4, "it stands from left to right");

    // Several Services stand side by side, without what is behind.
    let services = ["web", "api", "cart", "admin"].map(hop).to_vec();
    let chain = draw(from_ingress(shop(), services, Vec::new()));
    assert_eq!(
        way(&chain),
        [
            "Service shop/web",
            "Service shop/api",
            "Service shop/cart",
            "+1 Service",
            "← envoie vers",
            "Ingress shop/shop",
        ]
    );
}

#[test]
fn a_wrong_label_names_the_label_and_the_pods() {
    let reach = to_service(wrong_label("web"), vec![stopped(BreakKind::NoPodSelected)]);
    let chain = draw(reach);
    assert_eq!(
        title(&chain),
        "Le sélecteur de web ne correspond à aucun Pod"
    );
    let node = cause(&chain);
    assert_eq!(node.name, "shop/web");
    assert_eq!(
        sentence(node),
        "2 Pods ont tous les autres labels, mais tier=back au lieu de front : \
         web-7d9f6b5c4-2xkqp, web-7d9f6b5c4-9wz4t"
    );
    let raw = node.raw.as_ref().expect("the selector");
    assert_eq!(raw.message, "app=web,tier=front");
    assert_eq!(chain.header.gravity, Some(Gravity::Critical));
    assert!(chain.outcome.is_none());
    // The proof is in the copy, its values in code.
    let copy = chain.markdown();
    assert!(copy.contains("`tier=back`"), "{copy}");
    assert!(copy.contains("app=web,tier=front"), "{copy}");
}

#[test]
fn a_selector_that_matches_nothing_counts_the_pods_of_the_namespace() {
    let mut empty = without_pods("web");
    let chain = draw(to_service(
        empty.clone(),
        vec![stopped(BreakKind::NoPodSelected)],
    ));
    assert_eq!(
        sentence(cause(&chain)),
        "6 Pods tournent dans le namespace, aucun n'a tous ces labels"
    );
    empty.pods.in_namespace = 0;
    let chain = draw(to_service(empty, vec![stopped(BreakKind::NoPodSelected)]));
    assert_eq!(
        sentence(cause(&chain)),
        "Aucun Pod ne tourne dans le namespace shop"
    );
}

#[test]
fn a_workload_scaled_to_0_is_a_choice_not_a_failure() {
    let what = BreakKind::ScaledToZero {
        workload: deployment("web", 0),
    };
    let expected = found(what, BreakGravity::Expected, true, Some(0));
    let chain = draw(to_service(without_pods("web"), vec![expected]));
    assert_eq!(
        title(&chain),
        "web n'a aucun Pod : Deployment web est à 0 réplica"
    );
    assert!(chain.cause().is_none() && chain.header.gravity.is_none());
    assert!(chain.nodes().all(|node| node.tone == Tone::Neutral));
    assert_eq!(way(&chain)[1], "← sélectionne les Pods de");
    let open = chain.open.as_ref().expect("the Deployment");
    assert_eq!(open.target, deployment("web", 0).key);

    // It says nothing of the Service beside, which has a problem of its own.
    let what = BreakKind::NoPodCreated {
        workload: deployment("api", 3),
    };
    let breaks = vec![
        found(what, BreakGravity::Critical, true, Some(1)),
        found(
            BreakKind::ScaledToZero {
                workload: deployment("web", 0),
            },
            BreakGravity::Expected,
            true,
            Some(0),
        ),
    ];
    let services = vec![without_pods("web"), without_pods("api")];
    let chain = draw(from_ingress(shop(), services, breaks));
    let beside = chain.nodes().find(|node| node.kind == "Service");
    let beside = beside.expect("the Service api");
    assert_eq!(
        (beside.name.as_str(), beside.tone),
        ("shop/api", Tone::Critical)
    );

    // Without a Pod though it asks for some: it is the cause.
    let what = BreakKind::NoPodCreated {
        workload: deployment("web", 3),
    };
    let chain = draw(to_service(without_pods("web"), vec![stopped(what)]));
    assert_eq!(cause(&chain).kind, "Deployment");
    assert_eq!(
        sentence(cause(&chain)),
        "Il demande 3 Pods et n'en a aucun : ses événements disent pourquoi"
    );
}

#[test]
fn a_pod_that_is_not_ready_is_named_and_opened() {
    let reach = from_ingress(
        shop(),
        vec![asked(not_ready("web"))],
        vec![stopped(BreakKind::NoPodReady)],
    );
    let chain = draw(reach);
    assert_eq!(title(&chain), "Aucun Pod de web n'est prêt");
    let node = cause(&chain);
    assert_eq!(node.name, "shop/web-7d9f6b5c4-2xkqp");
    assert_eq!(node.state.as_deref(), Some("CrashLoopBackOff"));
    assert_eq!(steps(&chain.lines).len(), 4);
    let other = chain.nodes().nth(1).expect("the other Pod");
    assert_eq!(other.state.as_deref(), Some("Running · Pas prêt"));
    let open = chain.open.as_ref().expect("the Pod");
    assert_eq!(open.target.name, "web-7d9f6b5c4-2xkqp");
    assert_eq!(chain.header.affected.as_deref(), Some("2 routes"));
}

#[test]
fn the_pods_past_the_third_one_are_folded() {
    let mut many = not_ready("web");
    let first = many.pods.not_ready[0].clone();
    many.pods.not_ready = (0..5)
        .map(|index| {
            let mut pod = first.clone();
            pod.key.name = format!("web-{index}");
            pod
        })
        .collect();
    many.pods.selected = 30;
    let reach = to_service(many, vec![stopped(BreakKind::NoPodReady)]);
    let folded = draw(reach.clone());
    assert_eq!(way(&folded)[3], "+27 Pods");
    let unfolded = draw_with(reach, &[], true);
    assert_eq!(
        unfolded.nodes().filter(|node| node.kind == "Pod").count(),
        5
    );
}

#[test]
fn a_port_name_nobody_declares_shows_the_ports_of_the_pods() {
    let what = BreakKind::TargetPortUnknown {
        port: 80,
        target: "web".to_string(),
    };
    let mut wrong = hop("web");
    wrong.ports[0].target = "web".to_string();
    wrong.ports[0].declared_by = 0;
    let chain = draw(to_service(wrong.clone(), vec![stopped(what.clone())]));
    assert_eq!(
        title(&chain),
        "Aucun Pod de web ne déclare de port nommé web"
    );
    let node = cause(&chain);
    assert_eq!(
        sentence(node),
        "Le port 80 du Service va vers ce nom. Ses Pods déclarent : http 8080/TCP"
    );
    let raw = node.raw.as_ref().expect("the ports");
    assert_eq!(
        (raw.head.as_str(), raw.message.as_str()),
        ("spec.ports", "web 80 → web/TCP")
    );
    let ready = node.state_parts.first().expect("the Pods");
    assert_eq!(ready.tone, Tone::Good, "nothing is wrong with the Pods");
    wrong.pods.declared.clear();
    let chain = draw(to_service(wrong, vec![stopped(what)]));
    assert_eq!(
        sentence(cause(&chain)),
        "Le port 80 du Service va vers ce nom. Ses Pods ne déclarent aucun port"
    );
}

#[test]
fn a_port_number_nobody_declares_is_only_a_lead() {
    let what = BreakKind::TargetPortUndeclared {
        port: 80,
        target: "9090".to_string(),
    };
    let lead = found(what, BreakGravity::Attention, false, Some(0));
    let chain = draw(to_service(hop("web"), vec![lead]));
    assert!(chain.cause().is_none());
    assert_eq!(title(&chain), "web : rien ne bloque sur le chemin vérifié");
    let others = chain.others.as_ref().expect("the lead");
    assert_eq!(others.rows.len(), 1);
    assert_eq!(
        plain_spaces(&others.rows[0].sentence),
        "Le port 80 de web va vers 9090, que ses Pods ne déclarent pas (http 8080/TCP). Un \
         conteneur peut écouter sans le déclarer"
    );
    assert_eq!(others.rows[0].severity, "warn");
    assert!(others.rows[0].probable.is_some());
}

#[test]
fn what_an_ingress_misses_stands_at_the_head_of_the_way() {
    let class = BreakKind::ClassMissing {
        class: "ngnix".to_string(),
    };
    let stopped_here = |what| found(what, BreakGravity::Critical, true, None);
    let chain = draw(from_ingress(
        shop(),
        vec![hop("web")],
        vec![stopped_here(class)],
    ));
    assert_eq!(title(&chain), "L'IngressClass ngnix n'existe pas");
    assert_eq!(
        way(&chain),
        ["IngressClass ngnix", "← classe", "Ingress shop/shop"]
    );
    assert!(cause(&chain).absent && chain.open.is_none());
    assert_eq!(chain.header.affected.as_deref(), Some("2 routes"));

    let secret = BreakKind::TlsSecretMissing {
        secret: "shop-tls".to_string(),
    };
    let chain = draw(from_ingress(
        shop(),
        vec![hop("web")],
        vec![found(secret, BreakGravity::Attention, true, None)],
    ));
    assert_eq!(title(&chain), "Le Secret TLS shop-tls n'existe pas");
    assert_eq!(way(&chain)[1], "← TLS");
    assert_eq!(chain.header.gravity, Some(Gravity::Attention));
    // Amber, its tag too: nothing fails yet.
    assert_eq!(cause(&chain).tone, Tone::Warning);
    assert_eq!(cause(&chain).tags[0].class, "root warn");

    let mut absent = asked(hop("web"));
    absent.exists = false;
    let chain = draw(from_ingress(
        shop(),
        vec![absent],
        vec![stopped(BreakKind::ServiceMissing)],
    ));
    assert_eq!(title(&chain), "Le Service web n'existe pas");
    assert_eq!(
        sentence(cause(&chain)),
        "Une règle envoie vers un Service absent du namespace shop"
    );

    let port = BreakKind::PortMissing {
        port: "8080".to_string(),
    };
    let mut wrong = hop("web");
    wrong.asked = vec!["8080".to_string()];
    let chain = draw(from_ingress(shop(), vec![wrong], vec![stopped(port)]));
    assert_eq!(title(&chain), "Le Service web n'a pas de port 8080");
    assert_eq!(way(&chain)[1], "← envoie vers le port 8080");
    let raw = cause(&chain).raw.as_ref().expect("its ports");
    assert_eq!(raw.message, "web 80 → http/TCP");
}

#[test]
fn a_load_balancer_without_an_address_shows_the_event_that_says_why() {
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
    let chain = draw_with(to_service(hop("web"), vec![pending]), &[event], false);
    assert_eq!(title(&chain), "web n'a pas encore d'adresse externe");
    let raw = cause(&chain).raw.as_ref().expect("the Event");
    assert!(raw.head.starts_with("SyncLoadBalancerFailed"), "{raw:?}");
    assert_eq!(raw.message, "no available addresses in the pool");
}

#[test]
fn the_services_that_need_no_pod_raise_no_alarm() {
    let chain = draw(to_service(manual("db"), Vec::new()));
    assert_eq!(way(&chain).len(), 3, "{:?}", way(&chain));
    let node = chain.nodes().last().expect("the Service");
    assert_eq!(
        sentence(node),
        "Pas de sélecteur : autre chose que Kubernetes écrit ses adresses. C'est permis"
    );
    let mut alias = manual("db");
    alias.backing = Backing::ExternalName {
        host: "db.example.com".to_string(),
    };
    (alias.slices, alias.policies) = Default::default();
    let chain = draw(to_service(alias, Vec::new()));
    assert_eq!(way(&chain), ["Service shop/db"]);
    assert_eq!(title(&chain), "db : rien ne bloque sur le chemin vérifié");
    let node = chain.nodes().next().expect("the Service");
    assert!(node.sentence.contains("db.example.com"));
    let mut headless = hop("db");
    headless.headless = true;
    headless.publishes_not_ready = true;
    let chain = draw(to_service(headless, Vec::new()));
    let notes = notes(&chain);
    assert!(notes[0].starts_with("publishNotReadyAddresses"));
    assert!(notes[1].starts_with("Service headless"));
}

#[test]
fn a_refused_step_names_the_right_and_the_rest_stays() {
    let mut partly = hop("web");
    partly.slices.read = refused("list", "endpointslices.discovery.k8s.io");
    partly.slices.names.clear();
    partly.policies.read = ChainRead::Failed {
        code: kd_api::Code::AuthPluginTimeout,
    };
    let chain = draw(to_service(partly, Vec::new()));
    assert_eq!(
        title(&chain),
        "web : rien ne bloque dans ce qui a pu être lu"
    );
    assert_eq!(way(&chain)[2], "← sélectionne", "the slice is left out");
    let notes = notes(&chain);
    assert_eq!(
        notes[0],
        "Pas vérifié : list est refusé sur endpointslices.discovery.k8s.io."
    );
    // The command is apart, on the context that refused it.
    let copied = plain_spaces(&chain.markdown());
    let command = "`kubectl auth can-i list endpointslices.discovery.k8s.io --namespace shop \
                   --context=kind-dev`";
    assert!(copied.contains(command), "{copied}");
    assert!(notes[1].starts_with("NetworkPolicy : lecture impossible"));
    let outcome = chain.outcome.as_deref().expect("what was checked");
    assert!(!outcome.contains("EndpointSlice"), "{outcome}");

    // The Services of an Ingress miss the same right: it is said once.
    let unread = |name: &str| ServiceHop::unread(service(name), refused("get", "services"));
    let services = vec![unread("web"), unread("api")];
    let chain = draw(from_ingress(shop(), services, Vec::new()));
    assert_eq!(notes_len(&chain), 1, "{:?}", chain.notes);
    let node = chain.nodes().next().expect("a Service");
    assert_eq!(node.state.as_deref(), Some("Refusé"));
}

fn notes_len(chain: &WhyChain) -> usize {
    chain.notes.len()
}

#[test]
fn a_list_of_pods_that_is_late_makes_a_probable_cause() {
    let mut late = without_pods("web");
    late.pods.live = false;
    let proven = |what| found(what, BreakGravity::Critical, true, Some(0));
    let doubt = dated(proven(BreakKind::NoPodSelected));
    let chain = draw(to_service(late.clone(), vec![doubt.clone()]));
    assert!(chain.header.probable);
    // Less sure, and as serious as when it was read (A8).
    assert_eq!(chain.header.gravity, Some(Gravity::Critical));
    let lead = cause(&chain);
    assert_eq!((lead.tone, lead.tags[0].class), (Tone::Probable, "prob"));
    let is_old = |chain: &WhyChain| {
        let notes = notes(chain);
        notes
            .iter()
            .any(|note| note.starts_with("La liste des Pods"))
    };
    assert!(is_old(&chain));
    // Behind another cause, it is as serious too.
    let first = proven(BreakKind::TargetPortUnknown {
        port: 80,
        target: "http".to_string(),
    });
    let chain = draw(to_service(late.clone(), vec![first, doubt]));
    let others = chain.others.expect("the other lead");
    assert_eq!(others.rows[0].severity, "crit");
    assert!(others.rows[0].probable.is_some());
    // The EndpointSlices prove it: nothing on the page is a lead.
    let chain = draw(to_service(
        late.clone(),
        vec![proven(BreakKind::NoPodSelected)],
    ));
    assert!(!chain.header.probable && !is_old(&chain));
    assert_eq!(cause(&chain).tags[0].class, "root");
    // What they do not prove still rests on the list.
    for breaks in [Vec::new(), vec![proven(BreakKind::NoEndpoint)]] {
        assert!(is_old(&draw(to_service(late.clone(), breaks))));
    }
    let mut unknown = hop("web");
    unknown.pods = Default::default();
    let chain = draw(to_service(unknown, Vec::new()));
    assert_eq!(
        notes(&chain),
        ["L'app ne suit pas les Pods du namespace shop"]
    );
    assert!(title(&chain).ends_with("dans ce qui a pu être lu"));
}

#[test]
fn a_network_policy_is_something_to_check_and_the_other_breaks_are_leads() {
    let mut guarded = hop("web");
    guarded.policies.names = vec!["deny-all".to_string()];
    guarded.policies.more = 2;
    guarded.pods.ready = 1;
    guarded.pods.ended = 3;
    let chain = draw(to_service(guarded, Vec::new()));
    assert!(chain.cause().is_none());
    assert_eq!(
        notes(&chain),
        [
            "Pods prêts : 1 sur 2. Seuls ceux-là reçoivent des requêtes",
            "3 Pods terminés correspondent au sélecteur : ils ne reçoivent rien",
            "À vérifier : une NetworkPolicy limite ce qui entre dans ces Pods (deny-all +2)",
        ]
    );
    let secret = BreakKind::TlsSecretMissing {
        secret: "shop-tls".to_string(),
    };
    let chain = draw(from_ingress(
        shop(),
        vec![hop("web"), without_pods("api")],
        vec![
            found(
                BreakKind::NoPodSelected,
                BreakGravity::Critical,
                true,
                Some(1),
            ),
            found(secret, BreakGravity::Attention, true, None),
        ],
    ));
    assert_eq!(cause(&chain).name, "shop/api");
    let others = chain.others.as_ref().expect("the Secret");
    assert_eq!(
        others.rows[0].who,
        Some(("Ingress".to_string(), "shop/shop".to_string()))
    );
    assert!(others.open && others.rows[0].probable.is_none());
}

#[test]
fn before_and_after_the_way() {
    let catalog = Catalog::french_utc();
    let key = service("web");
    let draw = |state: &ReachState| {
        let input = ReachInput {
            key: &key,
            state,
            events: &[],
        };
        reach_chain(&catalog, input, false, false, None, NOW)
    };
    let WhyState::Waiting { line, .. } = draw(&ReachState::Reading) else {
        panic!("it is being read");
    };
    assert_eq!(line, "Suivi d'une requête jusqu'à ses Pods…");
    let gone = WhyState::Empty("Cet objet n'existe plus".to_string());
    assert_eq!(draw(&ReachState::Gone), gone);
    let read = refused("get", "services");
    let WhyState::Shown(chain) = draw(&ReachState::Unread { read }) else {
        panic!("the right that is missing");
    };
    assert!(chain.lines.is_empty() && chain.open.is_none());
    assert!(
        chain
            .markdown()
            .contains("`kubectl auth can-i get services --namespace shop`")
    );
}
