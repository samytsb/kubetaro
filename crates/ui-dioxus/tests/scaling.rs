//! "Pourquoi ça ne scale pas ?" on screen, rendered headless with dioxus-ssr in French: the road
//! of an autoscaler, of a Deployment and of a ScaledObject, a Pod that waits for room, the tab
//! and its dot, the keys. With `KD_DIOXUS_DUMP_DIR` the pages are written, in both lights.

use dioxus::prelude::*;
use kd_api::chain::ChainDocument;
use kd_api::detail::{DetailStatus, DetailSummary, DetailTab};
use kd_api::resources::SummaryField;
use kd_api::rows::{ReadyCount, Severity};
use kd_api::scaling::{NewNodes, NodeCause, NodeScaler, Scaling, ScalingState, may_scale};
use kd_api::view::TableId;
use kd_api::{Command, Kind, ObjectKey};
use kd_catalog::{Catalog, Locale};
use kd_tokens::room::Light;
use kd_ui_dioxus::fixture::fleet::dump_page_at;
use kd_ui_dioxus::fixture::scaling::{
    NO_QUEUE, at_maximum, enough, keda_fails, no_room, not_known, pod_waits, pod_waits_full,
    pod_waits_stuck, quota, read, reason, refused, ruled_out, serve,
};
use kd_ui_dioxus::fixture::{detail_ui, multi_track_pod_chain, resource_detail};
use kd_ui_dioxus::keys::{Effect, open_drawer, opened_tab, why_requested};
use kd_ui_dioxus::protected::fixture::live_fixture;
use kd_ui_dioxus::scaling::ScalingData;
use kd_ui_dioxus::source::{Fixture, Source};
use kd_ui_dioxus::state::{Screen, UiState, WindowSize};
use kd_ui_dioxus::ui::{App, AppContext};

const WINDOW: WindowSize = WindowSize {
    width: 1440.0,
    height: 900.0,
};

/// The page `name` in `locale`, drawn twice as the clock does. Written in both modes for a look
/// at it when `KD_DIOXUS_DUMP_DIR` is set. Returned with plain spaces.
fn page_in(
    name: &str,
    fixture: Fixture,
    mut ui: UiState,
    locale: Locale,
    window: WindowSize,
) -> String {
    // Over the list the object belongs to.
    if let Some(Kind::Resource(id)) = ui.detail.as_ref().map(|detail| detail.key.kind) {
        ui.screen = Screen::Kind(id);
    }
    let source = Source::fixture(fixture);
    let draw = |name: &str, light: Light| {
        let catalog = Catalog::french_utc().with_locale(locale);
        let mut ui = ui.clone();
        ui.window = window;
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
        dump_page_at(name, &html, &catalog, window);
        html
    };
    draw(&format!("{name}-night"), Light::Night);
    draw(name, Light::Day).replace(['\u{a0}', '\u{202f}'], " ")
}

fn page(name: &str, fixture: Fixture, ui: UiState) -> String {
    page_in(name, fixture, ui, Locale::Fr, WINDOW)
}

/// What is read on the page: its text, without the tags that cut a sentence.
fn words(html: &str) -> String {
    let mut text = String::new();
    for part in html.split('<') {
        text.push_str(part.split_once('>').map_or(part, |(_, words)| words));
    }
    text.replace("&#39;", "'")
        .replace("&#34;", "\"")
        .replace("&#38;", "&")
}

fn in_order(html: &str, parts: &[&str]) {
    let text = words(html);
    let mut last = 0;
    for part in parts {
        let at = text[last..]
            .find(part)
            .unwrap_or_else(|| panic!("{part} missing or out of order in {}", &text[last..]));
        last += at + part.len();
    }
}

fn hides(html: &str, parts: &[&str]) {
    let text = words(html);
    for part in parts {
        assert!(!text.contains(part), "{part} in {text}");
    }
}

/// The detail of `key`; `state`: what the host said of its road, if anything yet.
fn detail(key: &ObjectKey, state: Option<ScalingState>) -> Fixture {
    let mut detail = if key.kind == Kind::Pod {
        let mut detail = kd_ui_dioxus::fixture::pod_detail();
        detail.key = key.clone();
        detail.header.name = key.name.clone();
        detail.header.namespace = key.namespace.clone();
        detail.header.status = DetailStatus::Pod {
            status: "Pending".to_string(),
            severity: Severity::Progressing,
            ready: ReadyCount { ready: 0, total: 1 },
            restarts: 0,
        };
        if let DetailSummary::Pod(pod) = &mut detail.summary {
            pod.node = None;
        }
        detail.events.clear();
        detail
    } else {
        resource_detail(key.clone(), Vec::new(), None)
    };
    if let DetailSummary::Resource(summary) = &mut detail.summary {
        let name = format!("{:?}", key.kind);
        let known = [
            (
                "horizontalpodautoscalers",
                "HorizontalPodAutoscaler",
                "autoscaling/v2",
            ),
            ("scaledobjects", "ScaledObject", "keda.sh/v1alpha1"),
        ];
        let found = known.iter().find(|(plural, ..)| name.contains(plural));
        let (kind, version) = found.map_or(("Deployment", "apps/v1"), |(_, kind, version)| {
            (*kind, *version)
        });
        summary.kind_name = kind.to_string();
        summary.api_version = version.to_string();
    }
    let mut fixture = live_fixture(detail);
    serve(&mut fixture);
    fixture.data.scaling = state.map(|state| ScalingData {
        object: key.clone(),
        state,
    });
    fixture
}

/// The Why tab as the keys leave it: what the render noted of the object is there.
fn on_why(key: &ObjectKey) -> UiState {
    let mut ui = detail_ui(key.clone(), DetailTab::Why);
    let detail = ui.detail.as_mut().expect("a detail");
    detail.scales = may_scale(key.kind);
    detail.waits = key.kind == Kind::Pod;
    ui.why.toggle_leads(key);
    ui
}

/// The chain and its sections, from its first class to the end of the page.
fn chain(html: &str) -> String {
    html[html.find("chain inline").expect("the chain")..].to_string()
}

fn draw(name: &str, scaling: Scaling) -> String {
    let ui = on_why(&scaling.start);
    let fixture = detail(&scaling.start, Some(read(scaling.clone())));
    chain(&page(name, fixture, ui))
}

/// The class of the mark of each step, in the order of the road.
fn marks(html: &str) -> Vec<&str> {
    html.split("class=\"scl-step ")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .collect()
}

#[test]
fn an_autoscaler_at_its_maximum() {
    let html = draw("scaling-maximum", at_maximum());
    in_order(
        &html,
        &[
            "À surveiller",
            "est à son maximum de 10 Pods, et sa métrique en demande 14",
            "Cause racine",
            "HorizontalPodAutoscaler",
            "shop/checkout",
            "Le chemin",
            "Workload",
            "10 Pods demandés, 10 prêts",
            "Demande",
            "97 % pour une cible de 70 %",
            "Il faudrait 14 Pods",
            "Bornes",
            "Maximum de 10 atteint",
            "Place",
            "Chaque Pod a un Node",
        ],
    );
    assert_eq!(
        marks(&html),
        ["ok", "ok", "ok", "warn cut", "ok", "ok", "ok"]
    );
    assert!(html.contains("root held"), "a limit is amber");
    assert!(
        html.contains("class=\"raw neutral"),
        "its words are no error"
    );
    // The bar is the metric, the tick its target.
    assert!(html.contains("class=\"scl-meter\""));
    // The page says how a step stands to who does not see its mark.
    assert!(html.contains("aria-label=\"Passé\""), "{html}");
}

#[test]
fn an_autoscaler_that_has_enough_pods() {
    let html = draw("scaling-enough", enough());
    in_order(
        &html,
        &[
            "3 Pods suffisent : 41 % pour une cible de 70 %",
            "Rien ne bloque sur le chemin vérifié",
            "Le chemin",
            "2 Pods suffiraient",
            "Il ne descend pas plus bas : 3 est son minimum",
        ],
    );
    hides(&html, &["Cause racine", "Critique", "À surveiller"]);
    assert!(marks(&html).iter().all(|mark| *mark == "ok"));
}

#[test]
fn pods_without_room_while_karpenter_is_full() {
    let html = draw("scaling-no-room", no_room());
    in_order(
        &html,
        &[
            "À surveiller",
            "attendent : aucun Node n'a la place, et Karpenter est à sa limite",
            "NodePool",
            "default",
            "attend un Node de",
            "shop/orders-6c8d9f7b5-x2kqp",
            "+2 Pods",
            "Deployment",
            "shop/orders",
            "Le chemin",
            "3 Pods sans Node",
            "Place sur les Nodes",
            "Pas assez de CPU libre",
            "dedicated=gpu",
            "Nouveau Node",
            "cpu 64 sur 64",
            "batch-spot",
            "Ouvrir le NodePool",
        ],
    );
    // The Pod is in "À surveiller" of the problems: nothing of it is red here.
    hides(&html, &["Critique"]);
    assert_eq!(marks(&html).last(), Some(&"warn"));
    assert!(html.contains("scl-cols wide"), "beside the road");
}

/// Of a trigger its type, its name and the name of what gives access to it. Nothing else has a
/// place on the page.
#[test]
fn a_trigger_of_keda_that_fails() {
    let html = draw("scaling-keda", keda_fails());
    in_order(
        &html,
        &[
            "KEDA ne lit plus un déclencheur",
            "son nombre de secours",
            "ScaledObject",
            "billing/invoices",
            NO_QUEUE,
            "Le chemin",
            "1 déclencheur sur 2 échoue",
            "Déclencheurs",
            "rabbitmq",
            "invoices-queue",
            "Accès par TriggerAuthentication",
            "rabbitmq-auth",
            "12 échecs de suite",
            "Les réglages d'un déclencheur peuvent contenir un secret",
        ],
    );
    assert_eq!(marks(&html)[0], "crit cut");
}

/// The rule is named, and one click opens it on the page "Compliance" (X13).
#[test]
fn a_rule_that_refuses_the_pods() {
    let html = draw("scaling-rule", ruled_out());
    in_order(
        &html,
        &[
            "la règle require-requests-limits les refuse",
            "CPU and memory limits are required.",
            "Le chemin",
            "Kyverno require-requests-limits",
            "Ouvrir la règle",
        ],
    );
}

#[test]
fn a_quota_that_is_used_up() {
    let html = draw("scaling-quota", quota());
    in_order(
        &html,
        &[
            "ResourceQuota",
            "shop/team-quota",
            "exceeded quota",
            "Le chemin",
            "2 Pods manquent sur 6",
            "Pas atteint",
            "Quota",
            "requests.cpu",
            "8 pris sur 8",
        ],
    );
    assert_eq!(marks(&html)[5..], ["crit cut", "off"]);
}

#[test]
fn a_pod_that_waits_for_a_node() {
    let html = draw("scaling-pod", pod_waits_full());
    in_order(
        &html,
        &[
            "À surveiller",
            "attend : aucun Node n'a la place, et Karpenter est à sa limite",
            "NodePool",
            "attend un Node de",
            "Pod",
            "Pending",
            "Place sur les Nodes",
            "4",
            "Nodes sur 6",
            "Nouveau Node",
            "les NodePools de Karpenter sont à leur limite",
        ],
    );
    hides(&html, &["Le chemin", "Aucune anomalie", "Voir la chaîne"]);
    let html = draw("scaling-pod-stuck", pod_waits_stuck());
    in_order(
        &html,
        &[
            "attend un Node qui n'arrive pas",
            "NodeClaim",
            "InsufficientCapacityError",
            "Nouveau Node",
            "sa machine n'est pas lancée",
        ],
    );
}

/// A cluster whose autoscaler cannot be seen: never "no Node will come".
#[test]
fn a_pod_that_waits_where_nothing_is_seen_to_add_a_node() {
    let html = draw("scaling-pod-alone", pod_waits(NewNodes::NotSeen));
    in_order(
        &html,
        &[
            "attend : aucun Node n'a la place",
            "0/6 nodes are available",
            "L'app ne voit rien qui ajoute des Nodes",
        ],
    );
    hides(&html, &["Aucun nouveau Node"]);
    let refused = NewNodes::Refused {
        by: NodeScaler::ClusterAutoscaler,
        reasons: vec![reason(2, NodeCause::GroupMaximum, None)],
        said: None,
    };
    let html = draw("scaling-pod-refused", pod_waits(refused));
    in_order(
        &html,
        &["n'en ajoute pas", "Nouveau Node", "2", "groupes", "maximum"],
    );
}

/// Another cause of the core's chain stays first; the Nodes are said under it.
#[test]
fn a_pod_with_another_cause_keeps_its_chain() {
    let mut document: ChainDocument = multi_track_pod_chain();
    let start = document.start.clone();
    let mut scaling = pod_waits_full();
    scaling.start = start.clone();
    if let Some(room) = &mut scaling.room {
        room.pods = vec![start.clone()];
    }
    document.computed_at = kd_ui_dioxus::fixture::NOW;
    let mut fixture = detail(&start, Some(read(scaling)));
    fixture.data.chain = Some(Box::new(document));
    let mut ui = on_why(&start);
    ui.detail.as_mut().expect("a detail").waits = false;
    ui.chain.start = Some(start);
    ui.chain.request_sent = true;
    let html = chain(&page("scaling-pod-other-cause", fixture, ui));
    in_order(
        &html,
        &["ExternalSecret", "Place sur les Nodes", "Nouveau Node"],
    );
}

#[test]
fn a_road_that_could_not_be_read_says_the_right_to_ask_for() {
    let html = draw("scaling-not-known", not_known());
    in_order(&html, &["Le chemin", "Pas connu", "Entre 3 et 12 Pods"]);
    assert!(html.contains("deployments.apps"), "{html}");
    assert!(marks(&html).contains(&"ask"));
    // The object itself is refused: nothing but the note.
    let start = at_maximum().start;
    let state = ScalingState::Unread {
        read: refused("horizontalpodautoscalers.autoscaling"),
    };
    let fixture = detail(&start, Some(state));
    let html = chain(&page("scaling-refused", fixture, on_why(&start)));
    assert!(html.contains("horizontalpodautoscalers.autoscaling"));
    assert!(marks(&html).is_empty());
    // A title of several pieces has its whole sentence as its name.
    let name = "aria-label=\"Pourquoi checkout scale ou ne scale pas\"";
    assert!(html.contains(name), "{html}");
    // Before the first answer.
    let html = chain(&page(
        "scaling-reading",
        detail(&start, None),
        on_why(&start),
    ));
    assert!(html.contains("chain-state"), "{html}");
}

fn overview(name: &str, key: &ObjectKey, state: Option<ScalingState>) -> String {
    let mut ui = detail_ui(key.clone(), DetailTab::Overview);
    ui.detail.as_mut().expect("a detail").failing = false;
    page(name, detail(key, state), ui)
}

/// One replica now, three asked for: each word agrees with its own number.
#[test]
fn the_replicas_of_an_autoscaler_agree_with_their_numbers() {
    let key = at_maximum().start;
    let mut fixture = detail(&key, None);
    let shown = fixture.data.detail.as_mut().expect("a detail");
    if let DetailSummary::Resource(summary) = &mut shown.summary {
        let numbers = [
            ("min", "1"),
            ("max", "5"),
            ("current", "1"),
            ("desired", "3"),
        ];
        summary.fields = numbers
            .map(|(name, value)| SummaryField {
                label: format!("kinds.field.hpa_{name}_replicas"),
                value: value.to_string(),
            })
            .into();
    }
    let ui = detail_ui(key, DetailTab::Overview);
    let html = page("scaling-replicas", fixture, ui);
    in_order(&html, &["1 actuel, 3 voulus (entre 1 et 5)"]);
}

fn has_tab(html: &str) -> bool {
    html.contains("Pourquoi ?") || html.contains(">Pourquoi<")
}

/// An autoscaler always has the tab; a workload and a Pod once there is something to follow; the
/// red dot is for what is broken.
#[test]
fn the_tab_and_its_dot() {
    let dot = |html: &str| html.contains("class=\"wdot\"");
    let full = no_room();
    let limit = at_maximum();
    let waits = pod_waits_full();
    let coming = pod_waits(NewNodes::Coming {
        by: NodeScaler::Karpenter,
        name: None,
    });
    let cases = [
        (
            "maximum",
            limit.start.clone(),
            Some(read(limit)),
            true,
            false,
        ),
        ("enough", enough().start, Some(read(enough())), true, false),
        ("first", enough().start, None, true, false),
        (
            "keda",
            keda_fails().start,
            Some(read(keda_fails())),
            true,
            true,
        ),
        (
            "workload",
            full.start.clone(),
            Some(read(full.clone())),
            true,
            false,
        ),
        (
            "quiet",
            full.start.clone(),
            Some(ScalingState::Nothing),
            false,
            false,
        ),
        ("before", full.start, None, false, false),
        (
            "pod",
            waits.start.clone(),
            Some(read(waits.clone())),
            true,
            false,
        ),
        (
            "pod-coming",
            coming.start.clone(),
            Some(read(coming)),
            true,
            false,
        ),
        ("pod-quiet", waits.start, None, false, false),
    ];
    for (name, key, state, tab, red) in cases {
        let html = overview(&format!("scaling-tab-{name}"), &key, state);
        let html = &html[html.find("role=\"tablist\"").expect("the tabs")..];
        let html = &html[..html.find("</div>").expect("their end")];
        assert_eq!(has_tab(html), tab, "{name}: {html}");
        assert_eq!(dot(html), red, "{name}: {html}");
    }
}

#[test]
fn the_page_is_written_in_every_language() {
    let mut seen = Vec::new();
    for locale in Locale::ALL {
        let scaling = no_room();
        let ui = on_why(&scaling.start);
        let fixture = detail(&scaling.start, Some(read(scaling.clone())));
        let name = format!("scaling-no-room-{}", locale.code());
        let html = chain(&page_in(&name, fixture, ui, locale, WINDOW));
        assert!(!html.contains("scaling."), "a text is missing: {html}");
        // Kubernetes words stay as they are.
        in_order(&html, &["NodePool", "Pod", "Deployment", "Karpenter"]);
        let road = html.split("why-sec facts").nth(1).expect("the road");
        let title = road.split("</span>").next().expect("its title").to_string();
        assert!(!seen.contains(&title), "{title} said twice");
        seen.push(title);
    }
}

/// One column when the page is narrow, the road first.
#[test]
fn a_narrow_page_has_one_column() {
    let scaling = no_room();
    let ui = on_why(&scaling.start);
    let fixture = detail(&scaling.start, Some(read(scaling.clone())));
    let window = WindowSize {
        width: 900.0,
        height: 1100.0,
    };
    let html = page_in("scaling-narrow", fixture, ui, Locale::Fr, window);
    let html = chain(&html);
    assert!(!html.contains("scl-cols wide"), "{html}");
    in_order(&html, &["Le chemin", "Place sur les Nodes", "Nouveau Node"]);
}

/// A Pod that waits asks for no chain of the core, and a Pod opened from a road opens on its
/// own Why.
#[test]
fn the_keys_ask_for_nothing() {
    let scaling = no_room();
    let ui = on_why(&scaling.start);
    let pod = scaling.room.as_ref().expect("the room").pods[0].clone();
    assert_eq!(opened_tab(&ui, &pod), DetailTab::Why);
    let pool = scaling.room.as_ref().expect("the room").groups[0]
        .key
        .clone();
    let pool = pool.expect("a NodePool");
    assert_eq!(opened_tab(&ui, &pool), DetailTab::Overview);
    assert!(why_requested(&ui), "its Why comes with its detail");
    let waits = pod_waits_full().start;
    assert!(why_requested(&on_why(&waits)));
    // The detail of an autoscaler opens on its Why with `w`, with one command.
    let mut ui = UiState::default();
    let start = at_maximum().start;
    let table = TableId::Pods;
    let effects = open_drawer(&mut ui, table, start.clone(), DetailTab::Why, true);
    let sent: Vec<&Command> = (effects.iter())
        .filter_map(|effect| match effect {
            Effect::Send { command, .. } => Some(command),
            _ => None,
        })
        .collect();
    assert_eq!(sent, [&Command::OpenDetail { key: start }]);
    let detail = ui.detail.as_ref().expect("a detail");
    assert_eq!(detail.tab, DetailTab::Why);
}
