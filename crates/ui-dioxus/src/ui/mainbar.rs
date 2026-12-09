//! The main bar (Triage): 46 px on top of the main panel, one component for every
//! screen. A press on it drags the window, but on its controls.
//!
//! - Left: the title of the screen and, where the screen has one, its object count
//!   ("Pods 50 000"); on a list, its saved views with their counts ("All", "Failing
//!   312"..., [`super::lists::view_tabs`]); on the dashboard, the range switch (1 h,
//!   24 h, 7 j).
//! - Right, in this order: the possibly stale watches (a warning chip, only when there
//!   are some) and the objects that could not be decoded; the resync progress of the
//!   Pods list and the "TLS non vérifié" badge, when they apply; "live · HH:MM", or the
//!   state of the connection when it is not live (rule L3), the number of objects
//!   watched in its tooltip; then "Protégé" with its lock, on every screen (rule L8):
//!   viewing changes nothing, and every action that does asks for a typed name.

use dioxus::prelude::*;
use kd_api::Freshness;
use kd_api::Kind;
use kd_api::view::SectionFreshness;
use kd_catalog::keys;
use kd_catalog::overview::keys as ov_keys;
use kd_tokens::typography::FONT_SIZE_SM;

use super::{View, icons};
use crate::state::Screen;
use crate::table::list_totals;

/// The main bar. On an open detail, the breadcrumb bar of the detail
/// ([`super::detail::bar`]): same place, same state chips, same "Protégé".
pub fn render(view: &View) -> Element {
    if view.ui.detail.is_some() {
        return super::detail::bar(view);
    }
    let (title, count) = title_and_count(view);
    let range = (view.ui.screen == Screen::Overview).then(|| super::overview::range_switch(view));
    let tabs = if view.ui.screen == Screen::Issues {
        Some(super::issues::tabs(view))
    } else {
        super::lists::view_tabs(view)
    };
    let right = state_items(view, true);
    rsx! {
        header {
            class: "mainbar",
            onmousedown: move |_| dioxus::desktop::window().drag(),
            h1 { "{title}" }
            if let Some(count) = count {
                span { class: "count", "{count}" }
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

/// The texts of the state items, in their order (`always_live` false: the state of the
/// connection only when it is not live).
fn state_texts(view: &View, always_live: bool) -> StateTexts {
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
    let show_live = always_live || live.dot != "dot";
    StateTexts {
        stale,
        undecoded,
        resync: resync_label(view),
        live: show_live.then_some(live),
        tls_badge,
        protected: (
            catalog.text(keys::MAINBAR_PROTECTED),
            catalog.text(keys::STATUS_PROTECTED),
        ),
    }
}

/// The width the state items take in the main bar, in pixels, with the gap before each
/// (a little more than the webview draws: never short). The breadcrumb of a detail
/// fits in what is left ([`super::detail::bar`]).
pub(super) fn state_items_width(view: &View, always_live: bool, gap: f64) -> f64 {
    use crate::text::{Weight, ui_text_width};
    let texts = state_texts(view, always_live);
    let text = |text: &str| ui_text_width(text, f64::from(FONT_SIZE_SM), Weight::Regular) + 1.0;
    // A warning chip: its padding (8 px each side), its dot (7 px) and the gap after it
    // (6 px).
    let chip = 16.0 + 7.0 + 6.0;
    let mut width = 0.0;
    if let Some((stale, _)) = &texts.stale {
        width += gap + text(stale) + chip;
    }
    if let Some(undecoded) = &texts.undecoded {
        width += gap + text(undecoded) + 16.0;
    }
    if let Some(resync) = &texts.resync {
        width += gap + text(resync);
    }
    if let Some(badge) = &texts.tls_badge {
        width += gap + text(badge) + 16.0;
    }
    if let Some(live) = &texts.live {
        width += gap + 7.0 + 6.0 + text(&live.text);
    }
    // "Protégé": its lock (13 px), the gap, its padding and its ring.
    width + gap + text(&texts.protected.0) + 13.0 + 6.0 + 16.0 + 2.0
}

/// The state items of the right of the main bar, in this order: the possibly stale
/// watches and the objects that could not be decoded (only when there are some), the
/// resync of the Pods list and "TLS non vérifié" (when they apply), the state of the
/// connection ("live · HH:MM"; with `always_live` false, only when it is not live, as
/// the detail bar shows it), then "Protégé", always (rule L8).
pub(super) fn state_items(view: &View, always_live: bool) -> Element {
    let StateTexts {
        stale,
        undecoded,
        resync,
        live,
        tls_badge,
        protected: (protected, protected_title),
    } = state_texts(view, always_live);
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
        Screen::Argo => catalog.text(kd_catalog::kinds::argo::keys::TITLE),
        Screen::CertManager => catalog.text(kd_catalog::kinds::cert_manager::keys::TITLE),
        Screen::Kind(id) => view
            .frame
            .kinds
            .get(id)
            .map_or_else(String::new, |kind| catalog.kind_label(kind)),
    }
}

/// The title of the screen shown and its object count, formatted.
fn title_and_count(view: &View) -> (String, Option<String>) {
    let catalog = view.catalog();
    let count = |value: u32| Some(catalog.count(u64::from(value)));
    let kind_view = &view.frame.kind_view;
    let open_kind_count = |screen: Screen| {
        (kind_view.kind.is_some() && kind_view.kind == screen.kind())
            .then(|| catalog.count(u64::from(kind_view.table.unfiltered_count)))
    };
    let screen = view.ui.screen;
    let count = match screen {
        Screen::Issues | Screen::Overview => None,
        Screen::Pods => count(view.frame.pods.unfiltered_count),
        Screen::ExternalSecrets => count(view.frame.external_secrets.unfiltered_count),
        Screen::Argo | Screen::CertManager | Screen::Kind(_) => open_kind_count(screen),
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

    /// The tooltip of "Protégé": what it means.
    const PROTECTED_TITLE: &str = "title=\"Consulter ne change rien · supprimer, ouvrir un shell et révéler une clé demandent de taper un nom\"";

    /// One main bar on every screen, the detail view included: the title of the screen,
    /// live, and "Protégé" (rule L8), with what it means in its tooltip; no page head
    /// under it.
    #[test]
    fn every_screen_has_the_main_bar_with_the_protected_mark() {
        let (_, nodes) = with_nodes();
        let screens = [
            (Screen::Overview, "Vue d&#39;ensemble"),
            (Screen::Pods, "Pods"),
            (Screen::ExternalSecrets, "External Secrets"),
            (Screen::Argo, "Argo CD"),
            (Screen::CertManager, "cert-manager"),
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
        let detail = render(
            fixture::detail_fixture(fixture::pod_detail()),
            fixture::detail_ui(fixture::detail_pod(), DetailTab::Overview),
        );
        // On a detail, the same bar is the breadcrumb: the list of the object, its
        // namespace, its name, and "Protégé" still.
        assert_eq!(detail.matches("<header class=\"mainbar dbar\"").count(), 1);
        assert!(detail.contains(">Pods</button>"));
        assert!(detail.contains(">payments</button>"));
        assert!(detail.contains(">Protégé<"));
        assert!(detail.contains(PROTECTED_TITLE));
        assert_eq!(
            detail.matches("<h1").count(),
            0,
            "no page title under the bar"
        );
    }
}
