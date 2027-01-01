//! "Utilisées récemment" on the page of the port-forwards (rule L8), rendered headless with
//! dioxus-ssr.
//!
//! With `KD_DIOXUS_DUMP_DIR` the pages are written, in both lights.

use std::sync::Arc;

use dioxus::prelude::*;

use kd_api::ObjectKey;
use kd_api::connection::{ConnectionState, IdentityStatus};
use kd_api::port_forward::{
    ForwardKind, ForwardState, MAX_PINNED_FORWARDS, PortForward, SavedForward, SavedTarget,
};
use kd_api::resources::KindList;
use kd_catalog::{Catalog, Locale};
use kd_tokens::room::Light;
use kd_ui_dioxus::fixture;
use kd_ui_dioxus::fixture::fleet::dump_page_at;
use kd_ui_dioxus::palette::{PaletteMode, open_palette};
use kd_ui_dioxus::source::{Fixture, Source};
use kd_ui_dioxus::state::{Region, Screen, UiState, WindowSize};
use kd_ui_dioxus::ui::{App, AppContext};

const WINDOW: WindowSize = WindowSize {
    width: 1440.0,
    height: 900.0,
};
const SMALL: WindowSize = WindowSize {
    width: 1100.0,
    height: 700.0,
};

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
    dump_page_at(name, &html, &catalog, window);
    html
}

fn render(name: &str, page: impl Fn() -> (Fixture, UiState)) -> String {
    let (fixture, mut ui) = page();
    ui.light.system = Light::Night;
    render_in(&format!("{name}-night"), fixture, ui, Locale::Fr, WINDOW);
    let (fixture, ui) = page();
    render_in(name, fixture, ui, Locale::Fr, WINDOW)
}

fn line(kind: ForwardKind, namespace: &str, name: &str, remote: u16, local: u16) -> SavedForward {
    SavedForward {
        target: SavedTarget {
            object: ObjectKey::namespaced(kind.object_kind(), namespace, name),
            remote_port: remote,
        },
        kind,
        local_port: local,
        pinned: false,
        gone: false,
    }
}

/// Two pinned, three others, one of them gone.
fn lines() -> Vec<SavedForward> {
    use ForwardKind::{Deployment, Pod, Service, StatefulSet};
    let mut lines = vec![
        line(Service, "monitoring", "grafana", 80, 3000),
        line(StatefulSet, "payments", "postgres", 5432, 5432),
        line(Service, "payments", "api", 80, 8080),
        line(
            Deployment,
            "checkout",
            "payments-reconciliation-worker",
            9090,
            9090,
        ),
        line(Pod, "checkout", "checkout-7d9f8b6c5d-x2x9p", 8080, 8081),
    ];
    lines[0].pinned = true;
    lines[1].pinned = true;
    lines[4].gone = true;
    lines
}

fn running(line: &SavedForward) -> PortForward {
    PortForward {
        id: 1,
        object: line.target.object.clone(),
        kind: line.kind,
        local_port: line.local_port,
        remote_port: line.target.remote_port,
        state: ForwardState::Active,
    }
}

fn page(forwards: Vec<PortForward>, saved: Vec<SavedForward>) -> (Fixture, UiState) {
    let mut fixture = fixture::screen_two();
    fixture.status.forwards = forwards;
    fixture.status.saved_forwards = saved;
    fixture.kinds = Arc::new(KindList {
        discovered_at: Some(fixture.now),
        ..(*fixture.kinds).clone()
    });
    let mut ui = UiState::default();
    ui.show_screen(Screen::PortForwards);
    ui.focus = Region::Table;
    (fixture, ui)
}

/// The part of the page after the title of the list.
fn list(html: &str) -> &str {
    let at = html.find(">Utilisées récemment<").expect("the list");
    &html[at..]
}

#[test]
fn a_new_run_lists_those_used_before_and_starts_none() {
    let html = render("saved-forwards", || page(Vec::new(), lines()));
    assert!(html.contains("<h1>Redirections de port</h1><span class=\"count\">0</span>"));
    assert!(!html.contains("Aucune redirection de port"));
    let list = list(&html);
    let at = |text: &str| list.find(text).unwrap_or_else(|| panic!("{text}: {list}"));
    assert!(at(">127.0.0.1:3000<") < at(">Service monitoring/grafana → 80<"));
    assert!(at("monitoring/grafana") < at("payments/postgres"));
    assert!(at("payments/postgres") < at("payments/api"));
    assert!(at("checkout-7d9f8b6c5d-x2x9p → 8080<") < at(">n&#39;existe plus<"));
    assert_eq!(list.matches(">Démarrer…<").count(), 5);
    assert_eq!(list.matches("icon-btn pf-pin on\"").count(), 2);
    assert_eq!(list.matches("aria-label=\"Désépingler, ").count(), 2);
    assert_eq!(list.matches("aria-label=\"Retirer, ").count(), 5);
    assert_eq!(list.matches("class=\"pf-row cursor\"").count(), 1);
    assert!(!list.contains(" disabled"), "{list}");
    // Nothing that looks like a running one: no link, no state, no way to start them all.
    assert!(!list.contains("http://127.0.0.1") && !list.contains("href="));
    for locale in Locale::ALL {
        let (fixture, ui) = page(Vec::new(), lines());
        let name = format!("saved-forwards-small-{}", locale.code());
        let html = render_in(&name, fixture, ui, locale, SMALL);
        assert!(!html.contains("port_forward."), "a text is missing: {name}");
    }
}

#[test]
fn one_that_runs_is_above_and_not_in_the_list() {
    let html = render("saved-forwards-running", || {
        page(vec![running(&lines()[0])], lines())
    });
    let above = html.find(">http://127.0.0.1:3000<").expect("the row");
    assert!(above < html.find(">Utilisées récemment<").expect("the list"));
    let list = list(&html);
    assert!(!list.contains("grafana"), "{list}");
    assert_eq!(list.matches(">Démarrer…<").count(), 4);
    assert!(!list.contains("pf-row cursor"), "the cursor is on the row");
    // The only one used before runs: no title over nothing.
    let (fixture, ui) = page(vec![running(&lines()[0])], vec![lines()[0].clone()]);
    let html = render_in("saved-forwards-none", fixture, ui, Locale::Fr, WINDOW);
    assert!(!html.contains("Utilisées récemment"));
    let (fixture, ui) = page(Vec::new(), Vec::new());
    let html = render_in("saved-forwards-empty", fixture, ui, Locale::Fr, WINDOW);
    assert!(html.contains("Aucune redirection de port") && !html.contains("Utilisées récemment"));
}

#[test]
fn start_is_dimmed_with_its_reason_and_the_rest_still_works() {
    let (mut fixture, ui) = page(Vec::new(), lines());
    fixture.status.connection.state = ConnectionState::Offline;
    let html = render_in("saved-forwards-offline", fixture, ui, Locale::Fr, WINDOW);
    let list_offline = list(&html);
    assert_eq!(list_offline.matches("aria-disabled=\"true\"").count(), 5);
    assert!(
        list_offline.contains("title=\"Hors ligne"),
        "{list_offline}"
    );

    let (mut fixture, ui) = page(Vec::new(), lines());
    fixture.status.connection.identity = IdentityStatus::default();
    let html = render_in("saved-forwards-identity", fixture, ui, Locale::Fr, WINDOW);
    assert_eq!(list(&html).matches("aria-disabled=\"true\"").count(), 5);

    // The kinds of the cluster are not read yet.
    let (mut fixture, ui) = page(Vec::new(), lines());
    fixture.kinds = Arc::new(KindList::default());
    let html = render_in("saved-forwards-kinds", fixture, ui, Locale::Fr, WINDOW);
    assert_eq!(list(&html).matches("aria-disabled=\"true\"").count(), 5);

    // Every pin taken: the others cannot be pinned, and say why.
    let mut saved: Vec<SavedForward> = (1..=MAX_PINNED_FORWARDS + 1)
        .map(|n| line(ForwardKind::Service, "payments", &format!("s{n}"), 80, 8080))
        .collect();
    saved[..MAX_PINNED_FORWARDS]
        .iter_mut()
        .for_each(|line| line.pinned = true);
    let (fixture, ui) = page(Vec::new(), saved);
    let html = render_in("saved-forwards-full", fixture, ui, Locale::Fr, WINDOW);
    assert_eq!(list(&html).matches(" disabled").count(), 1);
    assert!(html.contains("title=\"20 redirections épinglées au plus\""));
}

/// After a restart nothing runs: ⌘K still suggests the page that lists them.
#[test]
fn the_palette_suggests_the_page_while_one_was_used_before() {
    for (saved, suggested) in [(lines(), true), (Vec::new(), false)] {
        let (fixture, mut ui) = page(Vec::new(), saved);
        ui.show_screen(Screen::Pods);
        let _ = open_palette(&mut ui, PaletteMode::Search);
        let name = format!("saved-forwards-palette-{suggested}");
        let html = render_in(&name, fixture, ui, Locale::Fr, WINDOW);
        let at = html.find(">Aller à<").expect("the palette");
        assert_eq!(html[at..].contains("Redirections de port"), suggested);
    }
}
