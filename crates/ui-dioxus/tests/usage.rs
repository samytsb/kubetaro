//! The CPU and memory used on screen, rendered headless with dioxus-ssr: the two columns of
//! the Pods and of the Nodes, the line of a container, the section "Consommation" of a
//! detail and the thin bar of the free room; and what is said when metrics-server gives
//! nothing (M1 to M5 of `docs/behaviour.md`); the same charts back in time with the Prometheus
//! of the cluster, and the setting that picks it (M6 to M10).
//!
//! With `KD_DIOXUS_DUMP_DIR` the pages are written, in both lights.

use dioxus::prelude::*;

use kd_api::codes::{Params, param};
use kd_api::detail::{DetailSummary, DetailTab};
use kd_api::resources::ResourceId;
use kd_api::usage::UsageState;
use kd_api::usage_history::{PrometheusSearch, PrometheusTarget, UsageHistory};
use kd_api::{Code, Kind, ObjectKey, OverviewRange};
use kd_catalog::{Catalog, Locale};
use kd_tokens::room::Light;
use kd_ui_dioxus::fixture::fleet::{self, dump_page_at};
use kd_ui_dioxus::fixture::group::{deployments, nodes};
use kd_ui_dioxus::fixture::usage::{measure, node_key, unmeasured};
use kd_ui_dioxus::fixture::usage_history::remember;
use kd_ui_dioxus::fixture::{self, detail_pod, detail_ui, pod_detail, resource_detail, screen_two};
use kd_ui_dioxus::source::{Fixture, Source};
use kd_ui_dioxus::state::{Screen, UiState, WindowSize};
use kd_ui_dioxus::ui::{App, AppContext};
use kd_ui_dioxus::usage_history::HistoryData;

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
    ui: UiState,
    locale: Locale,
    window: WindowSize,
) -> String {
    let catalog = Catalog::french_utc().with_locale(locale);
    render_with(name, fixture, ui, catalog, window)
}

fn render_with(
    name: &str,
    fixture: Fixture,
    mut ui: UiState,
    catalog: Catalog,
    window: WindowSize,
) -> String {
    ui.window = window;
    ui.language = catalog.locale();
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

/// The past of the Deployment of [`deployment`], over `range`.
fn remembered(range: OverviewRange) -> (Fixture, UiState) {
    let (mut fixture, mut ui) = deployment();
    let usage = fixture
        .usage
        .workload("checkout", "Deployment", "checkout-api")
        .cloned()
        .expect("a measured workload");
    remember(&mut fixture, &mut ui, range, &usage, 0);
    (fixture, ui)
}

#[test]
fn with_a_prometheus_the_charts_go_back_in_time() {
    for (range, name) in [
        (OverviewRange::Hour, "hour"),
        (OverviewRange::Day, "day"),
        (OverviewRange::Week, "week"),
    ] {
        let (fixture, ui) = remembered(range);
        let html = render(&format!("usage-past-{name}"), fixture, ui.clone());
        assert!(html.contains(">Prometheus<"), "{name}: where it comes from");
        assert_eq!(count(&html, "class=\"use-range\""), 1);
        assert_eq!(count(&html, "aria-checked=\"true\""), 1);
        assert!(!html.contains("Mesuré depuis"), "{name}: a time axis");
        let line = html.split("class=\"line\" d=\"").nth(1).expect("a curve");
        assert_eq!(
            count(line.split('"').next().unwrap_or(""), "M"),
            2,
            "{name}: the hole of the data stays a hole"
        );
        let (fixture, mut dark) = remembered(range);
        dark.light.system = Light::Night;
        render(&format!("usage-past-{name}-night"), fixture, dark);
    }
}

#[test]
fn the_first_date_of_a_week_stands_on_the_line_of_the_others() {
    let (fixture, ui) = remembered(OverviewRange::Week);
    // Late in the evening: the first midnight is at the left edge.
    let late = Catalog::french_with_offset_hours(14);
    let html = render_with("usage-past-week-late", fixture, ui, late, WINDOW);
    assert!(html.contains("class=\"mark first\""), "{html}");
    // `.edge` is a link of "Pourquoi ?", with its margins and its size.
    assert!(!html.contains(" edge\""), "{html}");
}

/// The Deployment over 24 hours, after `change` on what Prometheus answered.
fn answered(change: impl FnOnce(&mut HistoryData)) -> (Fixture, UiState) {
    let (mut fixture, ui) = remembered(OverviewRange::Day);
    change(fixture.data.usage_history.as_mut().expect("an answer"));
    (fixture, ui)
}

/// `code` with the parameters the host gives it.
fn refused(code: Code) -> (Code, Params) {
    let mut params = Params::new();
    for (name, value) in [
        (param::NAME, "monitoring/prometheus-operated:9090"),
        (param::USER, "oncall@example.internal"),
        (param::COMMAND, COMMAND),
    ] {
        params.insert(name.to_string(), value.to_string());
    }
    (code, params)
}

const COMMAND: &str = "kubectl auth can-i get services/prometheus-operated:9090 --subresource=proxy --namespace=monitoring --context=prod-eu-west";

#[test]
fn what_prometheus_does_not_give_is_said_and_the_present_stays() {
    // On its way: the present shows already.
    let (fixture, ui) = answered(|data| data.read = None);
    let html = render("usage-past-reading", fixture, ui);
    assert!(html.contains("Lecture de Prometheus"), "{html}");
    assert_eq!(count(&html, "class=\"plot\" role=\"img\""), 2);

    // Refused: why, and the command to copy.
    let (fixture, ui) = answered(|data| {
        data.read = None;
        data.failed = Some(refused(Code::UsageHistoryForbidden));
    });
    let html = render("usage-past-refused", fixture, ui);
    assert!(html.contains("refusé (403)"));
    assert_eq!(count(&html, COMMAND), 1);
    assert!(html.contains(">metrics-server<"), "where the curve is from");
    assert_eq!(count(&html, "class=\"plot\" role=\"img\""), 2);

    // A read that fails after another keeps the curves.
    let (fixture, ui) = answered(|data| {
        let (code, mut params) = refused(Code::UsageHistoryUnreachable);
        params.remove(param::COMMAND);
        data.failed = Some((code, params));
    });
    let html = render("usage-past-lost", fixture, ui);
    assert!(html.contains("ne répond pas"));
    assert!(html.contains("Vérifier les Pods de ce Service"));
    assert!(html.contains(">Prometheus<"));

    // It knows nothing of the object.
    let (fixture, ui) = answered(|data| data.read = Some(UsageHistory::default()));
    let html = render("usage-past-empty", fixture, ui);
    assert!(html.contains("rien gardé"));
    assert!(html.contains(">metrics-server<"));

    // The sum of the containers of a Node is not what metrics-server measures.
    let (fixture, ui) = answered(|data| {
        data.read.as_mut().expect("curves").containers_only = true;
    });
    let html = render("usage-past-containers", fixture, ui);
    assert!(html.contains("Somme des conteneurs"));
}

#[test]
fn the_table_reads_the_same_past() {
    let (fixture, mut ui) = remembered(OverviewRange::Week);
    ui.detail.as_mut().expect("a detail").usage.table = true;
    let html = render("usage-past-table", fixture, ui);
    assert_eq!(count(&html, "class=\"plot\""), 0);
    assert!(count(&html, "scope=\"row\"") > 100, "an hour a line");
    assert_eq!(count(&html, "class=\"use-range\""), 1);
}

#[test]
fn a_small_window_in_german_keeps_the_periods_and_the_charts() {
    let (fixture, ui) = remembered(OverviewRange::Week);
    let html = render_in("usage-past-small", fixture, ui, Locale::De, SMALL);
    assert_eq!(count(&html, "class=\"use-range\""), 1);
}

/// "Historique Prometheus…" open over the Pods, with what the list of the Services gave.
fn setting(search: Option<PrometheusSearch>) -> (Fixture, UiState) {
    let mut fixture = pods();
    fixture.data.prometheus_search = search;
    let mut ui = UiState::default();
    kd_ui_dioxus::prometheus_setting::open(&mut ui);
    (fixture, ui)
}

fn found() -> PrometheusSearch {
    PrometheusSearch::Found {
        targets: [
            "monitoring/prometheus-operated:9090",
            "monitoring/kube-prometheus-stack-prometheus:9090",
            "observability/vmselect-long-term:8481/select/0/prometheus",
        ]
        .iter()
        .map(|text| PrometheusTarget::parse(text).expect("a Service"))
        .collect(),
    }
}

#[test]
fn the_setting_proposes_the_services_found_and_takes_another() {
    let (fixture, ui) = setting(Some(found()));
    let html = render("prometheus-found", fixture, ui.clone());
    assert_eq!(count(&html, "role=\"radio\""), 3);
    assert_eq!(count(&html, "aria-checked=\"true\""), 1, "the most likely");
    assert!(html.contains("value=\"monitoring/prometheus-operated:9090\""));
    assert!(!html.contains("Désactiver"), "nothing to turn off yet");

    let (fixture, mut dark) = setting(Some(found()));
    dark.light.system = Light::Night;
    dark.prometheus = PrometheusTarget::parse("monitoring/prometheus-operated:9090");
    let html = render("prometheus-found-night", fixture, dark);
    assert!(html.contains("Désactiver"));

    // Another one, badly written.
    let (fixture, mut ui) = setting(Some(found()));
    kd_ui_dioxus::prometheus_setting::write(&mut ui, "http://prometheus:9090".to_string());
    assert_eq!(kd_ui_dioxus::prometheus_setting::save(&mut ui, None), []);
    let html = render("prometheus-invalid", fixture, ui);
    assert_eq!(count(&html, "aria-checked=\"true\""), 0);
    assert!(html.contains("as-help bad"));

    let (fixture, ui) = setting(Some(found()));
    render_in("prometheus-small", fixture, ui, Locale::De, SMALL);
}

#[test]
fn the_setting_says_why_it_proposes_nothing() {
    let (fixture, ui) = setting(None);
    assert!(render("prometheus-searching", fixture, ui).contains("Recherche dans les Services"));

    let (fixture, ui) = setting(Some(PrometheusSearch::Found {
        targets: Vec::new(),
    }));
    let html = render("prometheus-none", fixture, ui);
    assert!(html.contains("Aucun Service du cluster"));
    assert!(html.contains("disabled"), "nothing to use");

    let (code, mut params) = refused(Code::UsageHistorySearchForbidden);
    let command = "kubectl auth can-i list services --all-namespaces --context=prod-eu-west";
    params.insert(param::COMMAND.to_string(), command.to_string());
    let (fixture, ui) = setting(Some(PrometheusSearch::Failed { code, params }));
    let html = render("prometheus-refused", fixture, ui);
    assert!(html.contains("refusé (403)"));
    assert_eq!(count(&html, command), 1);
    assert!(
        html.contains("id=\"kd-prom-service\""),
        "one can be written"
    );
}

#[test]
fn without_a_prometheus_nothing_speaks_of_one() {
    let (fixture, ui) = deployment();
    let html = render("usage-deployment-alone", fixture, ui);
    assert!(!html.contains("Prometheus") && !html.contains("use-range"));
}
