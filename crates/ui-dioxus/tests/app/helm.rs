//! The releases of Helm on screen, rendered headless with dioxus-ssr: the list and its
//! empty state, the detail of a release and the content of one revision.
//!
//! With `KD_DIOXUS_DUMP_DIR` the pages are written, in both lights.

use dioxus::prelude::*;

use kd_api::resources::{KindMode, KindStatus};
use kd_api::{Code, Params, codes::param};
use kd_catalog::{Catalog, Locale};
use kd_tokens::room::Light;
use kd_ui_dioxus::actions::{ObjectAction, of};
use kd_ui_dioxus::fixture::fleet::dump_page_at;
use kd_ui_dioxus::fixture::group::checks;
use kd_ui_dioxus::fixture::helm::{WITNESS, content, detail_over_list, empty, list, release};
use kd_ui_dioxus::fixture::serve_add_ons;
use kd_ui_dioxus::helm::{ContentTab, ReleaseState};
use kd_ui_dioxus::source::{Fixture, Source};
use kd_ui_dioxus::state::{UiState, WindowSize};
use kd_ui_dioxus::ui::{App, AppContext};

const WINDOW: WindowSize = WindowSize {
    width: 1440.0,
    height: 900.0,
};

fn render_in(name: &str, fixture: Fixture, mut ui: UiState, locale: Locale) -> String {
    let catalog = Catalog::french_utc().with_locale(locale);
    ui.window = WINDOW;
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
    assert!(
        !html.contains("kinds.helm."),
        "{name} shows the key of a text"
    );
    dump_page_at(name, &html, &catalog, WINDOW);
    html
}

/// Renders the page in both lights, and gives the day one.
fn render(name: &str, page: impl Fn() -> (Fixture, UiState)) -> String {
    let (fixture, mut ui) = page();
    ui.light.system = Light::Night;
    render_in(&format!("{name}-night"), fixture, ui, Locale::Fr);
    let (fixture, ui) = page();
    render_in(name, fixture, ui, Locale::Fr)
}

fn shown(tab: ContentTab) -> (Fixture, UiState) {
    let (fixture, mut ui) = detail_over_list(Some((14, ReleaseState::Shown(Box::new(content())))));
    ui.release.tab = tab;
    (fixture, ui)
}

#[test]
fn the_list_shows_each_release_with_its_status_and_revision() {
    let html = render("helm-list", list);
    for text in ["Helm", "Releases", "Status", "Revision", "Updated"] {
        assert!(html.contains(text), "{text}");
    }
    for text in [
        "checkout-api",
        "grafana",
        "failed",
        "pending-upgrade",
        "kube-prometheus",
    ] {
        assert!(html.contains(text), "{text}");
    }
    // The list never holds a chart nor a value: they are read one release at a time.
    assert!(!html.contains("Chart"));
}

/// A row that the frozen order keeps after its object went says so in words, as in Pods.
#[test]
fn a_release_that_is_gone_says_so_on_its_row() {
    let page = || {
        let (mut fixture, ui) = list();
        let mut view = (*fixture.kind_view).clone();
        let mut gone = view.table.rows.first().cloned().expect("a release");
        gone.deleted = true;
        view.table.rows.set_mut(0, gone);
        fixture.kind_view = std::sync::Arc::new(view);
        (fixture, ui)
    };
    let html = render("helm-gone", page);
    let rows: Vec<&str> = html
        .split("<div ")
        .filter_map(|tag| tag.split_once('>').map(|(tag, _)| tag))
        .filter(|tag| tag.contains("class=\"row grid"))
        .collect();
    assert_eq!(rows.len(), 7);
    for (index, row) in rows.iter().enumerate() {
        let gone = index == 0;
        assert_eq!(row.contains(" deleted\""), gone, "{row}");
        assert_eq!(row.contains("title=\"supprimé\""), gone, "{row}");
    }
}

/// "Helm release" is no kind of Kubernetes: it follows the language, as on the other pages.
#[test]
fn a_release_is_called_one_in_the_language_of_the_page() {
    fn text(html: &str) -> String {
        let pieces = html.split('<').filter_map(|piece| piece.split_once('>'));
        pieces.map(|(_, text)| text).collect()
    }
    for (locale, name) in [
        (Locale::En, "Helm release in "),
        (Locale::Fr, "Release Helm dans "),
        (Locale::Es, "Release de Helm en "),
        (Locale::De, "Helm-Release in "),
        (Locale::Pt, "Release do Helm em "),
    ] {
        let (fixture, ui) = detail_over_list(None);
        let text = text(&render_in(
            &format!("helm-detail-{locale}"),
            fixture,
            ui,
            locale,
        ));
        assert!(text.contains(name), "{locale}: {name}");
        if locale != Locale::En {
            assert!(!text.contains("Helm release"), "{locale}");
        }
    }
    // Two of them checked.
    let (mut fixture, ui) = list();
    let mut view = (*fixture.kind_view).clone();
    let two = view.table.rows.iter().take(2);
    let two: Vec<_> = two.map(|row| row.key.clone()).collect();
    view.table.checks = checks(&two, 0);
    fixture.kind_view = std::sync::Arc::new(view);
    let html = render_in("helm-checked", fixture, ui, Locale::Fr);
    let (_, bar) = html.split_once("class=\"selbar ").expect("the bar");
    let bar = text(&format!("<{bar}"));
    assert!(bar.starts_with("2 Releases Helm"), "{bar:.200}");
}

#[test]
fn an_empty_list_speaks_of_argo_cd() {
    let html = render("helm-empty", empty);
    assert!(html.contains("Aucune release Helm"));
    assert!(html.contains("Argo CD applique le chart lui-même."));
    // Where to look, only on a cluster that serves the Applications.
    assert!(!html.contains("Cherchez-la dans Applications."));
    let (mut fixture, ui) = empty();
    serve_add_ons(&mut fixture);
    let html = render_in("helm-empty-argo", fixture, ui, Locale::Fr);
    assert!(html.contains("Cherchez-la dans Applications."));
    // A filter without result is not an empty cluster.
    let (mut fixture, ui) = empty();
    let mut view = (*fixture.kind_view).clone();
    view.table.filter = "nope".to_string();
    view.table.unfiltered_count = 3;
    fixture.kind_view = std::sync::Arc::new(view);
    let html = render_in("helm-filtered", fixture, ui, Locale::Fr);
    assert!(!html.contains("Argo CD applique"));
}

#[test]
fn a_limited_list_names_the_permission_on_the_secrets() {
    let page = || {
        let (mut fixture, ui) = list();
        let mut view = (*fixture.kind_view).clone();
        view.mode = KindMode::Watching;
        view.status = KindStatus::Forbidden {
            verb: "list".to_string(),
        };
        fixture.kind_view = std::sync::Arc::new(view);
        (fixture, ui)
    };
    let html = render("helm-limited", page);
    assert!(html.contains("kubectl auth can-i list secrets --all-namespaces"));
    assert!(html.contains("Seules les releases des namespaces suivis"));
}

#[test]
fn the_detail_shows_the_history_and_waits_to_be_asked_for_the_content() {
    let html = render("helm-detail", || detail_over_list(None));
    assert!(html.contains("Historique"));
    assert_eq!(html.matches("class=\"helm-rev").count(), 5 + 1);
    assert!(html.contains("Contenu de la révision 14"));
    assert!(html.contains("Afficher le contenu"));
    assert!(html.contains("dans un Secret"));
    assert!(!html.contains("web-service"));
    // Read only: nothing to edit, delete or check.
    assert_eq!(of(&release()), [ObjectAction::CopyName]);
}

#[test]
fn the_content_shows_one_part_at_a_time() {
    let html = render("helm-values", || shown(ContentTab::Set));
    assert!(html.contains("web-service 4.2.1"));
    assert!(html.contains("2026.12.3"));
    assert!(html.contains("Upgrade complete"));
    assert!(html.contains(WITNESS));
    assert!(html.contains("Masquer"));
    assert!(!html.contains("repository:"), "a default of the chart");
    // A value is a text node: never in an attribute.
    let attributes = html
        .split('<')
        .filter_map(|tag| tag.split_once('>').map(|(tag, _)| tag));
    assert!(attributes.into_iter().all(|tag| !tag.contains(WITNESS)));

    let html = render("helm-all-values", || shown(ContentTab::All));
    assert!(html.contains("repository:"));
    let html = render("helm-notes", || shown(ContentTab::Notes));
    assert!(html.contains("checkout-api is up."));
    assert!(!html.contains(WITNESS));
    let html = render("helm-objects", || shown(ContentTab::Objects));
    assert!(html.contains("rlink mono"));
    // A kind the app cannot list is a name, with its namespace when it is another one.
    assert!(html.contains("shared/checkout-banner"));
    assert!(!html.contains(WITNESS));
}

#[test]
fn a_content_being_read_refused_or_gone_says_so() {
    let html = render("helm-reading", || {
        detail_over_list(Some((13, ReleaseState::Reading)))
    });
    assert!(html.contains("Contenu de la révision 13"));
    let label = html.find(">Lecture du contenu…<").expect("the button");
    let tag = &html[html[..label].rfind("<button").expect("a button")..label];
    assert!(tag.contains("aria-disabled=\"true\""), "{tag}");
    assert!(!tag.contains(" disabled"), "it keeps the focus: {tag}");
    let html = render("helm-refused", || {
        detail_over_list(Some((
            14,
            ReleaseState::Failed {
                code: Code::RevealForbidden,
                params: Params::from([
                    (param::NAMESPACE.to_string(), "checkout".to_string()),
                    (
                        param::NAME.to_string(),
                        "sh.helm.release.v1.checkout-api.v14".to_string(),
                    ),
                ]),
            },
        )))
    });
    assert!(html.contains("sh.helm.release.v1.checkout-api.v14"));
    assert!(html.contains("reveal.forbidden"));
    let html = render("helm-changed", || {
        detail_over_list(Some((13, ReleaseState::Changed)))
    });
    assert!(html.contains("La release a changé"));
    assert!(html.contains("Contenu de la révision 14"));
    let pressed = html
        .split("<button")
        .filter(|button| button.contains("helm-rev") && button.contains("aria-pressed=\"true\""))
        .count();
    assert_eq!(pressed, 0, "no revision is shown any more");
}

#[test]
fn every_language_has_its_page() {
    for locale in Locale::ALL {
        let (fixture, ui) = shown(ContentTab::Set);
        render_in(&format!("helm-values-{locale}"), fixture, ui, locale);
        let (fixture, ui) = empty();
        render_in(&format!("helm-empty-{locale}"), fixture, ui, locale);
    }
}
