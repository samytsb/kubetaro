//! Headless renders of the "Vue d'ensemble" dashboard (dioxus-ssr) on the overview
//! fixture ([`kd_ui_dioxus::fixture::overview`]), compared with `docs/design/aurore/dashboard.html`: the head, the
//! health line, the tiles, every card and its chart, and the empty and partial states
//! (history that fills, a kind refused by RBAC, no summary yet, an offline start).

use std::sync::Arc;

use dioxus::prelude::*;
use kd_api::overview::{OverviewBucket, Reading};
use kd_api::resources::{KindCategory, KindList, ResourceId, ResourceKind};
use kd_api::{Freshness, Kind, OverviewRange};
use kd_catalog::Catalog;
use kd_ui_dioxus::fixture;
use kd_ui_dioxus::overview::Card;
use kd_ui_dioxus::source::{Fixture, Source};
use kd_ui_dioxus::state::{Region, Screen, UiState};
use kd_ui_dioxus::ui::{App, AppContext};

/// No-break space, as the catalog writes it in numbers and before `:`.
const NBSP: char = '\u{a0}';

/// One minute, in milliseconds.
const MINUTE: i64 = 60_000;

/// A kind of the generic browser.
fn kind(group: &str, plural: &str, name: &str, category: KindCategory) -> ResourceKind {
    let id = ResourceId::of(group, plural);
    ResourceKind {
        id,
        kind: Kind::Resource(id),
        name: name.to_string(),
        group: group.to_string(),
        version: "v1".to_string(),
        plural: plural.to_string(),
        namespaced: plural != "nodes",
        can_list: true,
        can_watch: true,
        category,
        dedicated_page: false,
    }
}

/// The screen 2 fixture with the overview fixture of its clock (24 h), and the kinds the
/// cards open.
fn dashboard_fixture() -> Fixture {
    let mut fixture = fixture::screen_two();
    fixture::overview_data(&mut fixture.data, fixture::NOW, OverviewRange::Day);
    fixture.kinds = Arc::new(KindList {
        kinds: vec![
            kind("", "nodes", "Node", KindCategory::Cluster),
            kind("apps", "deployments", "Deployment", KindCategory::Workloads),
            kind("", "services", "Service", KindCategory::Network),
            kind(
                "",
                "persistentvolumeclaims",
                "PersistentVolumeClaim",
                KindCategory::Storage,
            ),
        ],
        ..KindList::default()
    });
    fixture
}

/// The dashboard as the app opens it.
fn dashboard_ui() -> UiState {
    UiState {
        screen: Screen::Overview,
        sidebar_cursor: Screen::Overview.into(),
        ..UiState::default()
    }
}

fn render(fixture: Fixture, ui: UiState) -> String {
    let context = AppContext {
        source: Source::fixture(fixture),
        catalog: Catalog::french_utc(),
        preferences: None,
        initial: ui,
        downloads: None,
    };
    let mut dom = VirtualDom::new(App).with_root_context(context);
    dom.rebuild_in_place();
    dioxus_ssr::render(&dom)
}

fn count(html: &str, needle: &str) -> usize {
    html.matches(needle).count()
}

#[test]
fn the_dashboard_follows_the_mockup() {
    let html = render(dashboard_fixture(), dashboard_ui());
    let numbers = |text: &str| text.replace(' ', &NBSP.to_string());
    for text in [
        ">Vue d&#39;ensemble<".to_string(),
        format!("Santé du cluster{NBSP}: 4 alertes"),
        ">2 critiques, 2 à surveiller<".to_string(),
        ">Pods en échec<".to_string(),
        ">312<".to_string(),
        numbers(">1 284<"),
        ">Nœuds prêts<".to_string(),
        ">7 indisponibles<".to_string(),
        ">ExternalSecrets en échec<".to_string(),
        numbers(">49 268<"),
        ">Réplicas indisponibles par namespace<".to_string(),
        ">checkout<".to_string(),
        format!(">1{NBSP}846 Deployments, 31 dégradés<"),
        ">Tout voir<".to_string(),
        format!(">Pourquoi{NBSP}?<"),
        ">Endpoints prêts<".to_string(),
        ">38 PersistentVolumeClaims<".to_string(),
        ">Événements récents<".to_string(),
        ">BackOff<".to_string(),
    ] {
        assert!(html.contains(&text), "{text} missing");
    }
    // The main bar: the title, then the range switch; then the cards in reading order,
    // each with its chart of the kit.
    let order = [
        "class=\"mainbar\"",
        "<h1>Vue d&#39;ensemble</h1>",
        "class=\"ov-seg\"",
        "class=\"ov-health\"",
        "class=\"ov-tiles\"",
        "ov-wl",
        "kc kc-area",
        "ov-cl",
        "kc-ring",
        "ov-dp",
        "kc-hlist",
        "ov-es",
        "kc kc-bars",
        "ov-net",
        "kc-meter",
        "ov-st",
        "kc-squares",
        "ov-events",
    ];
    let mut last = 0;
    for part in order {
        let at = html[last..]
            .find(part)
            .unwrap_or_else(|| panic!("{part} missing or out of order"));
        last += at;
    }
    // No page head: the main bar has the title.
    assert!(!html.contains("ov-head"));
    // 24 hourly buckets: a column per hour in both charts, 38 squares, 4 sparklines.
    assert_eq!(count(&html, "class=\"kc-col live\""), 48);
    assert_eq!(count(&html, "kc-sq "), 38);
    assert_eq!(count(&html, "class=\"kc-spark"), 4);
    // The 24 h switch is the one on, every card opens its section.
    assert!(html.contains("class=\"on\" type=\"button\" role=\"tab\" aria-selected=\"true\""));
    assert!(count(&html, " pick") >= 11, "tiles and cards are clickable");
    // No raw key, no script.
    assert!(!html.contains(">overview.") && !html.contains("\"overview."));
    assert!(!html.contains("<script"));
}

#[test]
fn the_keyboard_cursor_lifts_its_card_and_pins_a_mark() {
    let mut ui = dashboard_ui();
    ui.focus = Region::Table;
    ui.overview.cursor = Some(Card::Deployments);
    ui.overview.mark = Some(0);
    let html = render(dashboard_fixture(), ui);
    assert!(html.contains("ov-dp pick on cur"));
    assert_eq!(count(&html, "kc-hrow on"), 1);
}

#[test]
fn the_dashboard_says_when_the_history_fills() {
    let mut fixture = dashboard_fixture();
    if let Some(series) = fixture.data.overview_series.as_mut() {
        let last = series.buckets.len() - 1;
        for (index, bucket) in series.buckets.iter_mut().enumerate() {
            if index < last {
                *bucket = OverviewBucket {
                    start: bucket.start,
                    ..OverviewBucket::default()
                };
            } else {
                bucket.covered = 3 * MINUTE;
            }
        }
        series.collecting_since = Some(fixture::NOW - 3 * MINUTE);
    }
    let html = render(fixture, dashboard_ui());
    let note = format!("L&#39;historique se remplit{NBSP}: 3{NBSP}min enregistrées");
    assert_eq!(count(&html, &note), 2, "on both charts");
    assert!(html.contains("Pas de données (app fermée)"));
}

#[test]
fn a_kind_refused_by_rbac_says_so_on_its_card() {
    let mut fixture = dashboard_fixture();
    fixture.status.connection.context = Some("prod-eu-west".to_string());
    if let Some(summary) = fixture.data.overview_summary.as_mut() {
        summary.kinds.nodes = Reading::Forbidden {
            at: fixture::NOW - MINUTE,
        };
        summary.kinds.deployments = Reading::Pending;
    }
    let html = render(fixture, dashboard_ui());
    assert!(html.contains(&format!("Vue limitée{NBSP}: list refusé sur nodes")));
    // The reading lists every namespace: so does the check, in the context in use.
    assert!(
        html.contains(">kubectl auth can-i list nodes --all-namespaces --context=prod-eu-west<"),
        "the copyable check is cluster-wide and names the context"
    );
    assert!(!html.contains("kc-ring"), "no ring without nodes");
    assert!(
        html.contains(">Lecture en cours…<"),
        "Deployments not read yet"
    );
    assert!(!html.contains(">checkout<"));
}

#[test]
fn a_refused_reading_quotes_the_context_of_its_check() {
    let mut fixture = dashboard_fixture();
    fixture.status.connection.context = Some("it's prod".to_string());
    if let Some(summary) = fixture.data.overview_summary.as_mut() {
        summary.kinds.deployments = Reading::Forbidden {
            at: fixture::NOW - MINUTE,
        };
    }
    let html = render(fixture, dashboard_ui());
    assert!(
        html.contains(
            ">kubectl auth can-i list deployments --all-namespaces --context=&#39;it&#39;\\&#39;&#39;s prod&#39;<"
        ),
        "the context is quoted for the shell"
    );
}

#[test]
fn an_offline_start_shows_the_cache_and_old_readings() {
    let mut fixture = dashboard_fixture();
    let at = fixture::NOW - 120 * MINUTE;
    if let Some(summary) = fixture.data.overview_summary.as_mut() {
        summary.pods.freshness = Freshness::Cache { at };
        if let Reading::Ready { at: read, .. } = &mut summary.kinds.deployments {
            *read = at;
        }
    }
    let html = render(fixture, dashboard_ui());
    assert!(html.contains("class=\"ov-live cache\">cache 07:12<"));
    assert!(html.contains(">relevé à 07:12<"));
}

#[test]
fn the_dashboard_waits_for_its_first_summary() {
    let html = render(fixture::screen_two(), dashboard_ui());
    assert!(html.contains(&format!("Santé du cluster{NBSP}: lecture en cours…")));
    assert!(html.contains(">Pods en échec<"));
    assert!(!html.contains("kc-ring"));
    assert!(!html.contains(">overview.") && !html.contains("\"overview."));
}
