//! The depth of an Argo CD Application on screen, rendered headless with dioxus-ssr in
//! French: what it deploys (its health written, not written, on another cluster), what it
//! deployed, the popup that takes it back to a version, and their short form in the
//! Overview.

use dioxus::prelude::*;
use kd_api::Kind;
use kd_api::application::{ApplicationDepth, DeployedVersion, VersionSource};
use kd_api::detail::DetailTab;
use kd_api::rows::Severity;
use kd_catalog::{Catalog, Locale};
use kd_shell::palette::{PaletteCell, PaletteEntry, PaletteIndex};
use kd_tokens::room::Light;
use kd_ui_dioxus::argo_tabs::{ArgoTabs, Scrolled};
use kd_ui_dioxus::fixture::argo::{
    self, OLD_COMMIT, REPOSITORY, depth, depth_elsewhere, depth_without_health, resource,
    rollback_confirmation,
};
use kd_ui_dioxus::fixture::detail_ui;
use kd_ui_dioxus::fixture::fleet::dump_page_at;
use kd_ui_dioxus::protected::fixture::{application, popup_open};
use kd_ui_dioxus::source::{Fixture, Source};
use kd_ui_dioxus::state::{Screen, UiState, WindowSize};
use kd_ui_dioxus::ui::{App, AppContext};

const WINDOW: WindowSize = WindowSize {
    width: 1440.0,
    height: 900.0,
};

/// Draws `ui` over `fixture` in `locale`, and dumps it when `KD_DIOXUS_DUMP_DIR` is set.
fn draw(name: &str, source: &Source, mut ui: UiState, locale: Locale, light: Light) -> String {
    let catalog = Catalog::french_utc().with_locale(locale);
    if ui.window == WindowSize::default() {
        ui.window = WINDOW;
    }
    let window = ui.window;
    ui.language = locale;
    ui.light.system = light;
    let mut dom = VirtualDom::new(App).with_root_context(AppContext {
        source: source.clone(),
        catalog: catalog.clone(),
        preferences: None,
        initial: ui,
        downloads: None,
    });
    dom.rebuild_in_place();
    let html = dioxus_ssr::render(&dom);
    assert!(
        !html.contains("application."),
        "{name} shows the key of a text"
    );
    dump_page_at(name, &html, &catalog, window);
    html
}

/// The page `name` in both modes. Returned with plain spaces and quotes.
fn page(name: &str, fixture: Fixture, ui: UiState) -> String {
    let source = Source::fixture(fixture);
    draw(
        &format!("{name}-night"),
        &source,
        ui.clone(),
        Locale::Fr,
        Light::Night,
    );
    plain(&draw(name, &source, ui, Locale::Fr, Light::Day))
}

fn plain(html: &str) -> String {
    html.replace(['\u{a0}', '\u{202f}'], " ")
        .replace("&#39;", "'")
        .replace("&#34;", "\"")
}

/// The detail of the shop on `tab`, its rows area as tall as in the window.
fn on(tab: DetailTab, change: impl FnOnce(&mut ArgoTabs)) -> UiState {
    let mut ui = detail_ui(application(), tab);
    if let Kind::Resource(id) = application().kind {
        ui.screen = Screen::Kind(id);
    }
    let argo = &mut ui.detail.as_mut().expect("a detail").argo;
    argo.resources_at.height = 640.0;
    argo.versions_at.height = 640.0;
    change(argo);
    ui
}

fn resources(name: &str, depth: ApplicationDepth, change: impl FnOnce(&mut ArgoTabs)) -> String {
    page(name, argo::fixture(depth), on(DetailTab::Resources, change))
}

fn history(name: &str, depth: ApplicationDepth, version: Option<u64>) -> String {
    let ui = on(DetailTab::History, |argo| argo.version = version);
    page(name, argo::fixture(depth), ui)
}

/// The rows of the list on screen, one string each.
fn rows(html: &str) -> Vec<&str> {
    html.split("<div class=\"row ag-").skip(1).collect()
}

/// The tag of the button whose text is `label`.
fn button<'a>(html: &'a str, label: &str) -> &'a str {
    let at = html
        .find(&format!("{label}<"))
        .unwrap_or_else(|| panic!("no {label:?} in the page"));
    let start = html[..at].rfind("<button").expect("a button");
    &html[start..at]
}

#[test]
fn the_resources_say_what_drifts_first() {
    let html = resources("application-resources", depth(), |_| {});
    assert!(html.contains("Ressources<span class=\"c\">16</span>"));
    assert!(html.contains("Historique<span class=\"c\">10</span>"));
    for text in [
        "Toutes <span class=\"n\">16</span>",
        "À regarder <span class=\"n\">4</span>",
        "Comparée il y a 2m",
        "Filtrer : nom, type, statut…",
        ">Santé</span>",
        "Ce que la source déclare.",
    ] {
        assert!(html.contains(text), "{text}");
    }
    let rows = rows(&html);
    assert_eq!(rows.len(), 16);
    assert!(rows[0].starts_with("grid sel") && rows[0].contains("<b>shop-api</b>"));
    assert!(rows[0].contains("Deployment \"shop-api\" exceeded its progress deadline"));
    assert!(rows[1].contains("Absente du cluster") && rows[1].contains("class=\"crit\""));
    assert!(rows[2].contains("N'est plus dans la source"));
    // A ConfigMap has no health: a dash, never "Healthy".
    assert!(rows[3].contains("class=\"dim\" role=\"gridcell\" title=\"—\">—<"));
    assert!(!html.contains("Argo CD n'écrit pas la santé"));
    assert!(!html.contains("autre cluster"));
}

#[test]
fn the_bar_and_the_filter_keep_the_rows_that_match() {
    let html = resources("application-resources-watch", depth(), |argo| {
        argo.watch = true;
    });
    assert_eq!(rows(&html).len(), 4);
    let html = resources("application-resources-filter", depth(), |argo| {
        argo.filter = "shop-api SERVICE".to_string();
    });
    assert_eq!(rows(&html).len(), 2, "a Service and a ServiceAccount");
    let html = resources("application-resources-no-match", depth(), |argo| {
        argo.filter = "nginx".to_string();
    });
    assert!(rows(&html).is_empty());
    assert!(html.contains("Aucune ressource ne correspond à ce filtre"));
    let mut calm = depth();
    calm.resources
        .retain(|resource| resource.name == "shop-tls");
    let html = resources("application-resources-calm", calm, |argo| {
        argo.watch = true;
    });
    assert!(html.contains("Rien à regarder"));
    let html = resources(
        "application-resources-none",
        ApplicationDepth::default(),
        |_| {},
    );
    assert!(html.contains("Argo CD ne liste encore aucune ressource"));
    assert!(!html.contains("Argo CD n'écrit pas la santé"));
}

#[test]
fn a_health_argo_cd_does_not_write_is_not_taken_for_a_good_one() {
    let html = resources(
        "application-resources-argo3",
        depth_without_health(),
        |_| {},
    );
    assert!(html.contains("Argo CD n'écrit pas la santé de chaque ressource"));
    assert!(html.contains("un tiret veut dire non connu, pas sain"));
    assert!(html.contains(">État</span>") && !html.contains(">Santé</span>"));
    // What the app read itself: a failing ExternalSecret comes first.
    let rows = rows(&html);
    assert!(rows[0].contains("<b>shop-db</b>") && rows[0].contains("SecretSyncedError"));
    assert!(rows[1].contains("<b>old-exporter</b>"));
    assert!(html.contains(">Valid<"));
    assert!(!html.contains("Healthy"));
    // Its Overview says the same.
    let html = page(
        "application-overview-argo3",
        argo::fixture(depth_without_health()),
        on(DetailTab::Overview, |_| {}),
    );
    assert!(html.contains("SecretSyncedError"));
}

/// The index of the host has no language: "Ready=False" is in the word of the page of the object.
#[test]
fn a_state_the_app_read_itself_is_in_the_word_of_its_page() {
    let mut depth = depth_without_health();
    depth
        .resources
        .retain(|resource| resource.name == "shop-tls");
    let key = depth.resources[0].key.clone().expect("a key");
    let on = |tab: DetailTab, filter: &str| {
        let mut fixture = argo::fixture(depth.clone());
        let state = PaletteEntry::new(key.clone(), "Ready=False".to_string(), Severity::Failing);
        fixture.palette = PaletteCell::with_index(PaletteIndex {
            revision: 1,
            entries: vec![state],
        });
        let ui = on(tab, |argo| argo.filter = filter.to_string());
        page("application-resources-condition", fixture, ui)
    };
    for tab in [DetailTab::Resources, DetailTab::Overview] {
        let html = on(tab, "");
        assert!(html.contains("Pas prêt"), "{tab:?}");
        assert!(!html.contains("Ready="), "{tab:?}");
    }
    // The filter finds what is drawn.
    assert_eq!(rows(&on(DetailTab::Resources, "pas prêt")).len(), 1);
}

#[test]
fn the_resources_of_another_cluster_do_not_open() {
    let html = resources("application-resources-elsewhere", depth_elsewhere(), |_| {});
    assert!(html.contains("Déployée sur un autre cluster, prod-eu-west."));
    assert!(html.contains("ils ne s'ouvrent pas depuis cette liste"));
    let rows = rows(&html);
    assert_eq!(rows.len(), 16);
    assert!(rows.iter().all(|row| row.starts_with("grid still\"")));
    // Nor from the Overview.
    let html = page(
        "application-overview-elsewhere",
        argo::fixture(depth_elsewhere()),
        on(DetailTab::Overview, |_| {}),
    );
    assert!(html.contains("<b>shop-cache</b>"));
}

#[test]
fn only_the_rows_in_view_are_drawn_and_the_rest_is_counted() {
    let mut many = depth();
    many.resources = (0..1_000)
        .map(|index| {
            let name = format!("settings-{index:04}");
            resource("ConfigMap", &name, "Synced", None)
        })
        .collect();
    many.more_resources = 234;
    let html = resources("application-resources-many", many, |argo| {
        argo.resources_at = Scrolled {
            top: 34.0 * 500.0,
            height: 640.0,
        };
    });
    assert!(rows(&html).len() < 60);
    assert!(html.contains("settings-0500") && !html.contains("settings-0000"));
    assert!(html.contains("Ressources<span class=\"c\">1 234</span>"));
    assert!(html.contains("234 autres ne sont pas affichées"));
}

#[test]
fn the_history_says_what_a_version_was() {
    let html = history("application-history", depth(), Some(12));
    let rows = rows(&html);
    assert_eq!(rows.len(), 10);
    assert!(rows[0].contains("4f1c2a4b7d9e<") && rows[0].contains("en place"));
    assert!(rows[0].contains("Automatique") && rows[0].contains(">41s<"));
    assert!(rows[2].starts_with("hist sel") && !rows[2].contains("en place"));
    for text in [
        "Version 12",
        "il y a 3d2h",
        OLD_COMMIT,
        REPOSITORY,
        "deploy/production",
        "marie@example.com",
        "2m14s",
        "Paramètres Helm enregistrés, non affichés",
        "Une confirmation dit d'abord ce qui va se passer.",
        "Argo CD garde au plus 10 synchronisations réussies.",
    ] {
        assert!(html.contains(text), "{text}");
    }
    let back = button(&html, "Revenir à cette version…");
    assert!(back.contains("btn primary") && !back.contains("disabled"));
    let mut one = depth();
    one.kept = 1;
    let html = history("application-history-kept-one", one, Some(12));
    assert!(html.contains("Argo CD garde au plus 1 synchronisation réussie."));
    // The one in place, chosen first, has no way back.
    let html = history("application-history-in-place", depth(), None);
    assert!(html.contains("Version 14") && html.contains("C'est la version en place."));
    assert!(!html.contains("Revenir à cette version…"));
}

#[test]
fn what_argo_cd_refuses_is_said_before_any_click() {
    let mut auto = depth();
    auto.auto_sync = true;
    let html = history("application-history-auto", auto, Some(12));
    assert!(html.contains("La synchronisation automatique est active."));
    assert!(html.contains("il refuse donc tout retour en arrière"));
    assert!(button(&html, "Revenir à cette version…").contains("aria-disabled=\"true\""));
    assert!(html.contains("Bloqué par la synchronisation automatique."));

    let mut old = depth();
    old.versions[2].sources.clear();
    let html = history("application-history-no-source", old, Some(12));
    assert!(button(&html, "Revenir à cette version…").contains("aria-disabled=\"true\""));
    assert!(html.contains("Argo CD n'a gardé aucune source avec cette version"));

    let html = history(
        "application-history-none",
        ApplicationDepth::default(),
        None,
    );
    assert!(html.contains("L'historique est vide"));
}

#[test]
fn a_version_of_several_sources_shows_each() {
    let mut depth = depth();
    depth.versions[1] = DeployedVersion {
        sources: vec![
            VersionSource {
                repository: "https://charts.example.com".to_string(),
                chart: Some("shop".to_string()),
                target: Some("1.x".to_string()),
                revision: Some("1.4.0".to_string()),
                settings: Some("Helm".to_string()),
                ..VersionSource::default()
            },
            VersionSource {
                repository: "https://git.example.com/values.git".to_string(),
                target: Some("main".to_string()),
                revision: Some(OLD_COMMIT.to_string()),
                ..VersionSource::default()
            },
        ],
        ..depth.versions[1].clone()
    };
    let sources = depth.clone();
    let html = history("application-history-sources", depth, Some(13));
    for text in ["Source 1", "Source 2", "https://charts.example.com", "1.x"] {
        assert!(html.contains(text), "{text}");
    }
    let ui = on(DetailTab::Overview, |_| {});
    let overview = page("application-overview-sources", argo::fixture(sources), ui);
    // The words are no part of the revision.
    for (page, html) in [("history", html), ("overview", overview)] {
        assert!(html.contains(">1.4.0</code>"), "{page}");
        assert!(html.contains(">et 1 de plus</span>"), "{page}");
    }
}

#[test]
fn how_it_syncs_is_in_the_language_of_the_app() {
    let source = Source::fixture(argo::fixture(depth()));
    for (locale, says) in [(Locale::Fr, "manuelle"), (Locale::En, "manual")] {
        let name = format!("application-auto-sync-{locale:?}").to_lowercase();
        let ui = on(DetailTab::Overview, |_| {});
        let html = draw(&name, &source, ui, locale, Light::Day);
        assert!(html.contains(&format!(">{says}</dd>")), "{locale:?}");
    }
}

/// The popup over the history.
fn popup(name: &str, prune: bool, read: bool) -> String {
    let mut fixture = argo::fixture(depth());
    fixture.data.protected.confirmation = Some(Box::new(rollback_confirmation(31, prune, read)));
    let ui = popup_open(on(DetailTab::History, |argo| argo.version = Some(12)), 31);
    let html = page(name, fixture, ui);
    html[html.find("protected-confirm").expect("the popup")..].to_string()
}

#[test]
fn the_popup_says_what_comes_back_and_what_a_prune_deletes() {
    let html = popup("application-popup", false, true);
    let mut last = 0;
    for text in [
        "Revenir en arrière : Application shop",
        "argocd/shop",
        "<code class=\"before\">14</code>",
        "<code class=\"after\">12</code>",
        "<code class=\"before\">4f1c2a4b7d9e</code>",
        "<code class=\"after\">9b81c0d4e2aa</code>",
        REPOSITORY,
        "sans lancer les hooks",
        "La source de l'Application ne change pas",
        "Supprimer aussi ce qui n'est pas dans cette version (prune)",
        "reste sur le cluster",
        "Revenir en arrière<",
    ] {
        let at = html[last..]
            .find(text)
            .unwrap_or_else(|| panic!("{text} missing or out of order"));
        last += at;
    }
    assert!(html.contains("aria-checked=\"false\""));
    assert!(button(&html, "Revenir en arrière").contains("btn primary"));

    let html = popup("application-popup-prune", true, true);
    assert!(html.contains("sera supprimé du cluster"));
    assert!(
        html.contains("class=\"delete-consequences\"")
            && html.contains("Une suppression ne s'annule pas")
    );
    assert!(button(&html, "Revenir et supprimer").contains("btn danger"));
}

/// Two versions of one commit differ by the folder they deploy: the popup says what changes.
#[test]
fn the_popup_says_the_path_of_each_version() {
    let html = |from: &str, to: &str| {
        let mut fixture = argo::fixture(depth());
        let mut request = rollback_confirmation(31, false, true);
        let read = request
            .write
            .as_mut()
            .and_then(|write| write.application.as_mut());
        let read = read.expect("the versions");
        read.to.sources[0].revision = read.from.sources[0].revision.clone();
        read.from.sources[0].path = Some(from.to_string());
        read.to.sources[0].path = Some(to.to_string());
        fixture.data.protected.confirmation = Some(Box::new(request));
        let ui = popup_open(on(DetailTab::History, |argo| argo.version = Some(12)), 31);
        let html = page("application-popup-path", fixture, ui);
        let popup = &html[html.find("protected-confirm").expect("the popup")..];
        let popup = &popup[popup.find(REPOSITORY).expect("the source")..];
        popup[..popup.find("</dl>").expect("the end of the recap")].to_string()
    };
    let moved = html("tests/kind/argo/two", "tests/kind/argo/one");
    assert!(moved.contains("<dt>Chemin</dt>"), "{moved}");
    assert!(moved.contains("<code class=\"before\">tests/kind/argo/two</code>"));
    assert!(moved.contains("<code class=\"after\">tests/kind/argo/one</code>"));
    let same = html("deploy/production", "deploy/production");
    assert_eq!(same.matches("deploy/production").count(), 1, "{same}");
    // Nothing moves when the host has read it.
    let rows = |html: &str| html.matches("class=\"recap-row\"").count();
    assert_eq!(
        rows(&popup("application-popup-rows-read", false, true)),
        rows(&popup("application-popup-rows-reading", false, false))
    );
}

#[test]
fn the_popup_waits_for_what_the_host_reads() {
    let html = popup("application-popup-reading", false, false);
    assert!(html.contains("Lecture de l'Application…"));
    assert!(html.contains("<code class=\"before\">…</code>"));
    assert!(button(&html, "Revenir en arrière").contains("disabled"));
    assert!(!html.contains("reste sur le cluster"));
}

#[test]
fn the_overview_shows_the_first_ones() {
    let html = page(
        "application-overview",
        argo::fixture(depth()),
        on(DetailTab::Overview, |_| {}),
    );
    for text in [
        "Ressources à regarder",
        "Toutes (16)",
        "Dernières versions",
        "Historique (10)",
        "old-exporter",
        "shop-settings",
    ] {
        assert!(html.contains(text), "{text}");
    }
    assert_eq!(html.matches("class=\"ag-few-row\"").count(), 4);
    assert_eq!(html.matches("class=\"rel ag-ver\"").count(), 3);
    // They take the place of the lines the summary had.
    assert!(!html.contains("Deployment shop/shop-api · Degraded"));
    // An Application that is well, and never deployed: neither section.
    let html = page(
        "application-overview-calm",
        argo::fixture(ApplicationDepth::default()),
        on(DetailTab::Overview, |_| {}),
    );
    assert!(!html.contains("Ressources à regarder") && !html.contains("Dernières versions"));
}

#[test]
fn every_language_draws_the_two_tabs() {
    let mut auto = depth_without_health();
    auto.auto_sync = true;
    auto.other_cluster = Some("prod-eu-west".to_string());
    for resource in &mut auto.resources {
        resource.key = None;
    }
    let source = Source::fixture(argo::fixture(auto));
    for locale in Locale::ALL {
        for tab in [DetailTab::Resources, DetailTab::History] {
            let name = format!("application-{tab:?}-{}", locale.code()).to_lowercase();
            let mut ui = on(tab, |argo| argo.version = Some(12));
            ui.window = WindowSize {
                width: 1100.0,
                height: 760.0,
            };
            draw(&name, &source, ui, locale, Light::Day);
        }
    }
}

/// Rule G4, in "Pourquoi ?" too: only the host knows whether a resource is in this cluster.
#[test]
fn the_why_opens_a_resource_of_this_cluster_only() {
    let why = |name: &str, depth: ApplicationDepth| {
        page(name, argo::fixture(depth), on(DetailTab::Why, |_| ()))
    };
    let here = why("application-why", depth());
    assert!(here.contains("Ouvrir le Deployment"));
    let elsewhere = why("application-why-elsewhere", depth_elsewhere());
    assert!(elsewhere.contains("shop/shop-api"), "its cause is named");
    assert!(!elsewhere.contains("Ouvrir le Deployment"));
}
