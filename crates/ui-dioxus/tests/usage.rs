//! The CPU and memory used on screen, rendered headless with dioxus-ssr: the two columns of
//! the Pods and of the Nodes, the line of a container, the section "Consommation" of a
//! detail and the thin bar of the free room; and what is said when metrics-server gives
//! nothing (M1 to M5 of `docs/behaviour.md`).
//!
//! With `KD_DIOXUS_DUMP_DIR` the pages are written, in both lights.

use dioxus::prelude::*;

use kd_api::detail::{DetailSummary, DetailTab};
use kd_api::resources::ResourceId;
use kd_api::usage::UsageState;
use kd_api::{Code, Kind, ObjectKey};
use kd_catalog::{Catalog, Locale};
use kd_tokens::room::Light;
use kd_ui_dioxus::fixture::fleet::{self, dump_page_at};
use kd_ui_dioxus::fixture::group::{deployments, nodes};
use kd_ui_dioxus::fixture::usage::{measure, node_key, unmeasured};
use kd_ui_dioxus::fixture::{self, detail_pod, detail_ui, pod_detail, resource_detail, screen_two};
use kd_ui_dioxus::source::{Fixture, Source};
use kd_ui_dioxus::state::{Screen, UiState, WindowSize};
use kd_ui_dioxus::ui::{App, AppContext};

const WINDOW: WindowSize = WindowSize {
    width: 1440.0,
    height: 900.0,
};

const SMALL: WindowSize = WindowSize {
    width: 1100.0,
    height: 700.0,
};

/// Renders the page twice, as the clock does each second.
fn render_in(
    name: &str,
    fixture: Fixture,
    mut ui: UiState,
    locale: Locale,
    window: WindowSize,
) -> String {
    let catalog = Catalog::french_utc().with_locale(locale);
    ui.window = window;
    ui.language = locale;
    let context = AppContext {
        source: Source::fixture(fixture),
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
    assert!(!html.contains("usage."), "{name} shows the key of a text");
    assert!(!html.contains("NaN"), "{name} has a number that is none");
    dump_page_at(name, &html, &catalog, window);
    html
}

fn render(name: &str, fixture: Fixture, ui: UiState) -> String {
    render_in(name, fixture, ui, Locale::Fr, WINDOW)
}

fn count(html: &str, needle: &str) -> usize {
    html.matches(needle).count()
}

/// The Pods list, measured.
fn pods() -> Fixture {
    let mut fixture = screen_two();
    measure(&mut fixture, None);
    fixture
}

/// The detail of the Pod of the fixtures, measured.
fn pod() -> Fixture {
    let mut fixture = fixture::detail_fixture(pod_detail());
    measure(&mut fixture, None);
    fixture
}

/// The detail of a Deployment over its list, measured.
fn deployment() -> (Fixture, UiState) {
    let (mut fixture, mut ui) = deployments();
    let id = ResourceId::of("apps", "deployments");
    let key = ObjectKey::namespaced(Kind::Resource(id), "checkout", "checkout-api");
    let mut detail = resource_detail(key.clone(), Vec::new(), None);
    if let DetailSummary::Resource(summary) = &mut detail.summary {
        summary.kind_name = "Deployment".to_string();
        summary.api_version = "apps/v1".to_string();
    }
    fixture.data.detail = Some(Box::new(detail));
    ui.detail = detail_ui(key, DetailTab::Overview).detail;
    measure(
        &mut fixture,
        Some(("checkout", "Deployment", "checkout-api")),
    );
    (fixture, ui)
}

/// The detail of a Node over its list, measured.
fn node(name: &str) -> (Fixture, UiState) {
    let (mut fixture, mut ui) = nodes();
    let key = node_key(name);
    let mut detail = resource_detail(key.clone(), Vec::new(), None);
    if let DetailSummary::Resource(summary) = &mut detail.summary {
        summary.kind_name = "Node".to_string();
        summary.api_version = "v1".to_string();
    }
    fixture.data.detail = Some(Box::new(detail));
    ui.detail = detail_ui(key, DetailTab::Overview).detail;
    measure(&mut fixture, None);
    (fixture, ui)
}

#[test]
fn the_pods_show_what_they_use_once_it_is_measured() {
    let html = render("usage-pods", pods(), UiState::default());
    assert!(html.contains(">CPU<") && html.contains(">Mémoire<"));
    assert!(count(&html, "cell num use") >= 30);
    assert!(html.contains("Utilisé\u{a0}: 120m, Demandé\u{a0}: 100m, Limite\u{a0}: 500m"));
    // One Pod near its memory limit is seen; a CPU at any height without a limit is not.
    assert!(html.contains("cell num use hot"));

    let mut dark = UiState::default();
    dark.light.system = Light::Night;
    render("usage-pods-night", pods(), dark);
    render_in(
        "usage-pods-small",
        pods(),
        UiState::default(),
        Locale::De,
        SMALL,
    );

    let html = render("usage-pods-none", screen_two(), UiState::default());
    assert_eq!(count(&html, "cell num use"), 0, "no empty column");
    assert!(!html.contains(">Mémoire<"));
}

#[test]
fn the_nodes_show_what_they_use() {
    let (mut fixture, ui) = nodes();
    measure(&mut fixture, None);
    let html = render("usage-nodes", fixture, ui);
    assert_eq!(count(&html, "cell num use"), 12);
    assert_eq!(count(&html, "use-bar none"), 2, "the Node that is down");
    assert!(html.contains("Allouable\u{a0}: 16 cœurs"));
    // A busy Node is not a problem.
    assert!(!html.contains("cell num use hot"));
}

#[test]
fn a_pod_has_its_curves_and_its_containers_their_bars() {
    let ui = detail_ui(detail_pod(), DetailTab::Overview);
    let html = render("usage-pod", pod(), ui.clone());
    assert!(html.contains("Consommation"));
    assert_eq!(count(&html, "class=\"plot\" role=\"img\""), 2);
    assert_eq!(
        count(&html, "class=\"use-line"),
        2 * 2 + 2,
        "two containers"
    );
    assert!(html.contains("use-line hot"), "the app is near its limit");
    // The readings that failed break the line, and are never a zero.
    let line = html.split("class=\"line\" d=\"").nth(1).expect("a curve");
    assert_eq!(count(line.split('"').next().unwrap_or(""), "M"), 2);

    // The arrows mark one reading on both charts, and its numbers are spoken.
    let (fixture, mut marked) = (pod(), ui.clone());
    let at = fixture.usage.pods[&detail_pod()].points[20].at;
    marked.detail.as_mut().expect("a detail").usage.mark = Some(at);
    let html = render("usage-pod-marked", fixture, marked.clone());
    assert_eq!(count(&html, "class=\"slice on\""), 2);
    assert!(html.contains("08:39, CPU\u{a0}: "), "the reading is spoken");
    // `t`: the same numbers as a table, the last reading first.
    marked.detail.as_mut().expect("a detail").usage.table = true;
    let html = render("usage-pod-table", pod(), marked);
    assert_eq!(count(&html, "class=\"plot\""), 0);
    let first = html.find(">09:11:51<").expect("the last reading");
    assert!(html.find(">09:11:21<").expect("the one before") > first);
    assert_eq!(count(&html, "scope=\"row\""), 2 + 79);

    let mut dark = ui;
    dark.light.system = Light::Night;
    render("usage-pod-night", pod(), dark);
}

#[test]
fn a_workload_adds_its_pods_and_a_node_has_what_it_offers() {
    let (fixture, ui) = deployment();
    let html = render("usage-deployment", fixture, ui);
    assert!(html.contains("Somme de 3 Pods mesurés"));
    assert_eq!(count(&html, "class=\"plot\" role=\"img\""), 2);

    let (fixture, ui) = node("ip-10-0-13-9");
    let html = render("usage-node", fixture, ui);
    assert!(html.contains("de l&#39;allouable") || html.contains("de l'allouable"));
    let (fixture, ui) = node("ip-10-0-16-3");
    let html = render("usage-node-down", fixture, ui);
    assert!(html.contains("encore rien mesuré"));
}

#[test]
fn a_cluster_without_metrics_says_so_once() {
    for (name, state, text) in [
        ("absent", UsageState::NotServed, "pas metrics-server"),
        ("refused", UsageState::Forbidden, "(403)"),
        ("waiting", UsageState::Waiting, "Première mesure"),
        (
            "failed",
            UsageState::Failed(Code::WatchUnreachable),
            "a échoué",
        ),
    ] {
        let mut fixture = fixture::detail_fixture(pod_detail());
        unmeasured(&mut fixture, state);
        let ui = detail_ui(detail_pod(), DetailTab::Overview);
        let html = render(&format!("usage-{name}"), fixture, ui);
        assert_eq!(count(&html, "use-charts"), 0, "{name}");
        assert_eq!(count(&html, text), 1, "{name}");
    }
}

#[test]
fn the_free_room_shows_what_is_really_used() {
    let page = |measured: bool| {
        let (fleet, issues) = fleet::with_issues(40);
        let mut fixture = screen_two();
        fleet::furnish(&mut fixture, fleet, issues);
        fleet::remember(&mut fixture, kd_api::OverviewRange::Day);
        if measured {
            measure(&mut fixture, None);
        }
        let ui = UiState {
            screen: Screen::Overview,
            sidebar_cursor: Screen::Overview.into(),
            ..UiState::default()
        };
        render(&format!("usage-overview-{measured}"), fixture, ui)
    };
    let html = page(true);
    assert_eq!(
        count(&html, "class=\"used\""),
        2,
        "CPU and memory, not Pods"
    );
    assert!(html.contains("utilisé"));
    assert_eq!(count(&page(false), "class=\"used\""), 0);
}
