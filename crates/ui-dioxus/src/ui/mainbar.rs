//! The main bar (Triage): 46 px on top of the main panel, one component for every
//! screen. A press on it drags the window, but on its controls.
//!
//! - Left: the title of the screen and, where the screen has one, its object count
//!   ("Pods 50 000"; "120 / 50 000" on a list while its filters hide rows: the search,
//!   a saved view or the namespaces, the whole sentence in its tooltip); on a list, its
//!   saved views with their counts ("All", "Failing
//!   312"..., [`super::lists::view_tabs`]); on the dashboard, the range switch (1 h,
//!   24 h, 7 j).
//! - Right, in this order: the possibly stale watches (a warning chip, only when there
//!   are some) and the objects that could not be decoded; the resync progress of the
//!   Pods list and the "TLS non vérifié" badge, when they apply; "live · HH:MM", or the
//!   state of the connection when it is not live (rule L3), the number of objects
//!   watched in its tooltip; then "Protégé" with its lock, on every screen (rule L8):
//!   viewing changes nothing, and every action that does asks for a confirmation.

use dioxus::prelude::*;
use kd_api::Freshness;
use kd_api::Kind;
use kd_api::view::{ListView, SectionFreshness, TableSnapshot};
use kd_catalog::keys;
use kd_catalog::lists::keys as list_keys;
use kd_catalog::overview::keys as ov_keys;

use super::{View, icons};
use crate::state::Screen;
use crate::table::list_totals;

/// The main bar: the title of the screen, its count, the saved views of a list, the
/// state chips and "Protégé". It stays the bar of the list while a drawer is open.
pub fn render(view: &View) -> Element {
    let (title, count) = title_and_count(view);
    let count_title = count.as_ref().and_then(|count| count.title.clone());
    let count = count.map(|count| count.text);
    let range = (view.ui.screen == Screen::Overview).then(|| super::overview::range_switch(view));
    let tabs = if view.ui.screen == Screen::Issues {
        Some(super::issues::tabs(view))
    } else {
        super::lists::view_tabs(view)
    };
    let right = state_items(view);
    rsx! {
        header {
            class: "mainbar",
            onmousedown: move |_| dioxus::desktop::window().drag(),
            h1 { "{title}" }
            if let Some(count) = count {
                span { class: "count", title: count_title, "{count}" }
            }
            if let Some(tabs) = tabs {
                {tabs}
            }
            if let Some(range) = range {
                // A press on the switch must not start a window drag.
                div {
                    class: "mb-tools",
                    onmousedown: move |event| event.stop_propagation(),
                    {range}
                }
            }
            // In a narrow window the informational items give up their width (each
            // text ends with an ellipsis, whole in its tooltip); "Protégé" never
            // does.
            div { class: "mb-right", {right} }
        }
    }
}

/// The texts of the state items of the right of the main bar (see [`state_items`]).
struct StateTexts {
    /// "watches périmées (1)" and its tooltip, when some sections may be stale.
    stale: Option<(String, String)>,
    /// "3 objets non décodés", when some objects could not be decoded.
    undecoded: Option<String>,
    /// "resync 12k/50k", while the Pods list streams in.
    resync: Option<String>,
    /// The state of the connection, when it is drawn.
    live: Option<LiveState>,
    /// "TLS non vérifié".
    tls_badge: Option<String>,
    /// "Protégé" and its tooltip.
    protected: (String, String),
}

/// The texts of the state items, in their order.
fn state_texts(view: &View) -> StateTexts {
    let catalog = view.catalog();
    let stale = stale_sections(view);
    let stale = (!stale.is_empty()).then(|| {
        let text = catalog.text_with(
            keys::STATUS_STALE_WATCHES,
            &[(
                "count",
                &catalog.count(u64::try_from(stale.len()).unwrap_or(u64::MAX)),
            )],
        );
        (text, stale_label(view, &stale))
    });
    let undecoded = undecoded_count(view);
    let undecoded =
        (undecoded > 0).then(|| catalog.text_count(keys::STATUS_UNDECODED, undecoded, &[]));
    let mut live = live_state(view);
    let tls_badge = live.tls_badge.take();
    StateTexts {
        stale,
        undecoded,
        resync: resync_label(view),
        live: Some(live),
        tls_badge,
        protected: (
            catalog.text(keys::MAINBAR_PROTECTED),
            catalog.text(keys::STATUS_PROTECTED),
        ),
    }
}

/// The state items of the right of the main bar, in this order: the possibly stale
/// watches and the objects that could not be decoded (only when there are some), the
/// resync of the Pods list and "TLS non vérifié" (when they apply), the state of the
/// connection ("live · HH:MM"), then "Protégé", always (rule L8).
pub(super) fn state_items(view: &View) -> Element {
    let StateTexts {
        stale,
        undecoded,
        resync,
        live,
        tls_badge,
        protected: (protected, protected_title),
    } = state_texts(view);
    rsx! {
        if let Some((stale_text, stale_detail)) = stale {
            span { class: "chip-warn watches", title: "{stale_detail}",
                i { class: "dot" }
                span { class: "t", "{stale_text}" }
            }
        }
        if let Some(undecoded_text) = undecoded {
            span { class: "chip-warn", title: "{undecoded_text}",
                span { class: "t", "{undecoded_text}" }
            }
        }
        if let Some(resync) = resync {
            span { class: "resync", title: "{resync}", "{resync}" }
        }
        if let Some(badge) = tls_badge {
            span { class: "tls-badge", title: "{badge}",
                span { class: "t", "{badge}" }
            }
        }
        if let Some(live) = live {
            span { class: "live-state", title: "{live.watched}",
                i { class: live.dot }
                span { class: "t", "{live.text}" }
            }
        }
        span { class: "ro", title: "{protected_title}",
            {icons::lock(13)}
            "{protected}"
        }
    }
}

/// The name of the list of `screen`, as its main bar titles it ("Pods", "External
/// Secrets", "Deployments"): the first crumb of a detail.
pub(super) fn screen_title(view: &View, screen: Screen) -> String {
    let catalog = view.catalog();
    match screen {
        Screen::Issues => catalog.text(kd_catalog::issues::keys::TITLE),
        Screen::Overview => catalog.text(ov_keys::TITLE),
        Screen::Pods => catalog.text(keys::NAV_PODS),
        Screen::ExternalSecrets => catalog.text(keys::NAV_EXTERNAL_SECRETS),
        Screen::PortForwards => catalog.text(keys::PORT_FORWARD_SECTION),
        Screen::Kind(id) => view
            .frame
            .kinds
            .get(id)
            .map_or_else(String::new, |kind| catalog.kind_label(kind)),
    }
}

/// The object count of the main bar, and its tooltip.
struct Count {
    /// "50 000", or "120 / 50 000" while filters hide rows.
    text: String,
    /// "Shown: 120 of 50 000", only with the two numbers.
    title: Option<String>,
}

/// The count of a list: the rows it holds, or the rows shown over them while a filter
/// (the search, a saved view, the namespaces) hides some.
fn list_count<R: Clone>(view: &View, table: &TableSnapshot<R>) -> Count {
    let catalog = view.catalog();
    let total = table.unfiltered_count;
    let total_text = catalog.count(u64::from(total));
    let shown = u64::try_from(table.row_count()).unwrap_or(u64::MAX);
    let filtering =
        !table.filter.trim().is_empty() || table.view != ListView::All || !table.namespace.is_all();
    if !filtering || shown >= u64::from(total) {
        return Count {
            text: total_text,
            title: None,
        };
    }
    let values = [("shown", catalog.count(shown)), ("total", total_text)];
    let values: Vec<(&str, &str)> = values
        .iter()
        .map(|(name, value)| (*name, value.as_str()))
        .collect();
    Count {
        text: catalog.text_with(list_keys::COUNT_FILTERED, &values),
        title: Some(catalog.text_with(list_keys::COUNT_FILTERED_TITLE, &values)),
    }
}

/// The title of the screen shown and its object count, formatted.
fn title_and_count(view: &View) -> (String, Option<Count>) {
    let catalog = view.catalog();
    let kind_view = &view.frame.kind_view;
    let screen = view.ui.screen;
    let count = match screen {
        Screen::Issues | Screen::Overview => None,
        Screen::Pods => Some(list_count(view, &view.frame.pods)),
        Screen::ExternalSecrets => Some(list_count(view, &view.frame.external_secrets)),
        Screen::PortForwards => {
            let forwards = view.frame.status.forwards.len();
            Some(Count {
                text: catalog.count(u64::try_from(forwards).unwrap_or(u64::MAX)),
                title: None,
            })
        }
        Screen::Kind(id) => {
            (kind_view.kind == Some(id)).then(|| list_count(view, &kind_view.table))
        }
    };
    (screen_title(view, screen), count)
}

/// What the main bar says about the connection.
struct LiveState {
    /// "live · 09:10", or the state of the connection.
    text: String,
    /// The class of its dot.
    dot: &'static str,
    /// "50 064 objets surveillés", in its tooltip.
    watched: String,
    /// "TLS non vérifié".
    tls_badge: Option<String>,
}

/// "live · HH:MM" with a green dot once connected, else "Hors ligne · cache local" with
/// a grey dot (the state itself is in the sidebar foot).
fn live_state(view: &View) -> LiveState {
    let catalog = view.catalog();
    let watched = u64::from(view.frame.pods.unfiltered_count)
        + u64::from(view.frame.external_secrets.unfiltered_count);
    let watched = catalog.text_count(keys::STATUS_WATCHED, watched, &[]);
    let bar = crate::live::bar_status(catalog, &view.frame);
    LiveState {
        text: bar.text,
        dot: if bar.connected { "dot" } else { "dot offline" },
        watched,
        tls_badge: bar.tls_badge,
    }
}

/// "resync 12k/50k" while the Pods list streams in.
fn resync_label(view: &View) -> Option<String> {
    let totals = list_totals(&view.frame.status, Kind::Pod)?;
    if totals.done {
        return None;
    }
    Some(view.catalog().header_resync(
        u64::try_from(totals.received).unwrap_or(u64::MAX),
        u64::try_from(totals.expected).unwrap_or(u64::MAX),
    ))
}

/// The possibly stale sections of both tables.
fn stale_sections(view: &View) -> Vec<SectionFreshness> {
    view.frame
        .pods
        .sections
        .iter()
        .chain(view.frame.external_secrets.sections.iter())
        .filter(|section| matches!(section.freshness, Freshness::PossiblyStale { .. }))
        .cloned()
        .collect()
}

/// "watches périmées (1) · Pods/batch · possiblement périmé (09:09)": the tooltip of
/// the chip.
fn stale_label(view: &View, stale: &[SectionFreshness]) -> String {
    let catalog = view.catalog();
    let count = catalog.count(u64::try_from(stale.len()).unwrap_or(u64::MAX));
    let mut label = catalog.text_with(keys::STATUS_STALE_WATCHES, &[("count", &count)]);
    if let Some(first) = stale.first() {
        label.push_str(" · ");
        label.push_str(catalog.kind_plural(first.kind));
        if let Some(namespace) = &first.namespace {
            label.push('/');
            label.push_str(&crate::text::display_safe(namespace));
        }
        label.push_str(" · ");
        label.push_str(&catalog.freshness_badge(&first.freshness, view.frame.now));
    }
    label
}

/// The objects that could not be decoded, over both tables.
fn undecoded_count(view: &View) -> u64 {
    view.frame
        .pods
        .sections
        .iter()
        .chain(view.frame.external_secrets.sections.iter())
        .map(|section| u64::from(section.undecoded))
        .sum()
}

#[cfg(test)]
mod tests {
    use dioxus::prelude::*;
    use kd_api::detail::DetailTab;
    use kd_api::resources::{KindCategory, KindList, ResourceId, ResourceKind};
    use kd_catalog::Catalog;

    use crate::fixture;
    use crate::source::{Fixture, Source};
    use crate::state::{Screen, UiState};
    use crate::ui::{App, AppContext};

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

    /// The fixture of screen two with a kind of the generic browser.
    fn with_nodes() -> (Fixture, ResourceId) {
        let mut fixture = fixture::screen_two();
        let id = ResourceId::of("", "nodes");
        fixture.kinds = std::sync::Arc::new(KindList {
            kinds: vec![ResourceKind {
                id,
                kind: kd_api::Kind::Resource(id),
                name: "Node".to_string(),
                group: String::new(),
                version: "v1".to_string(),
                plural: "nodes".to_string(),
                namespaced: false,
                can_list: true,
                can_watch: true,
                category: KindCategory::Cluster,
                dedicated_page: false,
            }],
            ..KindList::default()
        });
        (fixture, id)
    }

    /// The count of a list: its rows, or "shown / total" while a filter hides rows (the
    /// whole sentence in its tooltip).
    #[test]
    fn the_count_of_a_filtered_list_shows_the_rows_shown_over_the_total() {
        let nbsp = '\u{a0}';
        let ui = || UiState {
            screen: Screen::Pods,
            ..UiState::default()
        };
        let plain = render(fixture::screen_two(), ui());
        assert!(plain.contains(&format!("<span class=\"count\">49{nbsp}870</span>")));
        let mut filtered = fixture::screen_two();
        let mut pods = (*filtered.pods).clone();
        pods.filter = "checkout".to_string();
        let shown = pods.row_count();
        filtered.pods = std::sync::Arc::new(pods);
        let html = render(filtered, ui());
        assert!(
            html.contains(&format!(
                "<span class=\"count\" title=\"Affichés{nbsp}: {shown} sur 49{nbsp}870\">{shown} / 49{nbsp}870</span>"
            )),
            "{html}"
        );
    }

    /// The tooltip of "Protégé": what it means.
    const PROTECTED_TITLE: &str =
        "title=\"Consulter ne change rien · chaque action demande une confirmation\"";

    /// One main bar on every screen, a drawer open included: the title of the screen,
    /// live, and "Protégé" (rule L8), with what it means in its tooltip; no page head
    /// under it.
    #[test]
    fn every_screen_has_the_main_bar_with_the_protected_mark() {
        let (_, nodes) = with_nodes();
        let screens = [
            (Screen::Overview, "Vue d&#39;ensemble"),
            (Screen::Pods, "Pods"),
            (Screen::ExternalSecrets, "External Secrets"),
            (Screen::PortForwards, "Redirections de port"),
            (Screen::Kind(nodes), "Nodes"),
        ];
        for (screen, title) in screens {
            let ui = UiState {
                screen,
                sidebar_cursor: screen.into(),
                ..UiState::default()
            };
            let html = render(with_nodes().0, ui);
            assert_eq!(
                html.matches("<header class=\"mainbar\"").count(),
                1,
                "{screen:?}"
            );
            assert!(
                html.contains(&format!("<h1>{title}</h1>")),
                "{screen:?}: {title}"
            );
            assert!(html.contains(">Protégé<"), "{screen:?}");
            assert!(html.contains(PROTECTED_TITLE), "{screen:?}");
            assert!(html.contains("class=\"live-state\""), "{screen:?}");
            // No page head: the only title is the main bar's.
            assert_eq!(html.matches("<h1").count(), 1, "{screen:?}");
        }
        // With the drawer of a Pod open, the bar stays the bar of the list: its title,
        // live and "Protégé"; the drawer names the namespace of the object (a link to
        // the list on it).
        let mut ui = fixture::detail_ui(fixture::detail_pod(), DetailTab::Overview);
        ui.screen = Screen::Pods;
        ui.sidebar_cursor = Screen::Pods.into();
        ui.window.width = 1920.0;
        let detail = render(fixture::detail_fixture(fixture::pod_detail()), ui);
        assert_eq!(detail.matches("<header class=\"mainbar\"").count(), 1);
        assert!(detail.contains("<h1>Pods</h1>"), "{detail}");
        assert!(detail.contains(">payments</button>"), "{detail}");
        assert!(detail.contains(">Protégé<"));
        assert!(detail.contains(PROTECTED_TITLE));
        assert_eq!(detail.matches("<h1").count(), 1, "one title, the bar's");
    }
}
