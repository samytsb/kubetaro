//! The page "Right-sizing" on screen, rendered headless with dioxus-ssr: the workloads to
//! raise and to lower, an unfolded one with its YAML, what is not read, and a context without
//! a Prometheus (M11 to M18 of `docs/behaviour.md`).
//!
//! With `KD_DIOXUS_DUMP_DIR` the pages are written, in both lights.

use dioxus::prelude::*;
use kd_api::sizing::{SizingFailure, SizingProgress, SizingReport};
use kd_api::view::NamespaceFilter;
use kd_api::{Code, Params};
use kd_catalog::{Catalog, Locale};
use kd_tokens::room::Light;
use kd_ui_dioxus::fixture::fleet::dump_page_at;
use kd_ui_dioxus::fixture::sizing::{
    incomplete_report, opened, opened_ui, reading_report, report, sizing_fixture, sizing_ui,
};
use kd_ui_dioxus::sizing::{Group, SizingTab};
use kd_ui_dioxus::source::Source;
use kd_ui_dioxus::state::{UiState, WindowSize};
use kd_ui_dioxus::ui::{App, AppContext};

const WINDOW: WindowSize = WindowSize {
    width: 1440.0,
    height: 900.0,
};

const SMALL: WindowSize = WindowSize {
    width: 1100.0,
    height: 700.0,
};

const TINY: WindowSize = WindowSize {
    width: 860.0,
    height: 640.0,
};

/// Renders the page twice, as the clock does each second.
fn render_in(
    name: &str,
    report: Option<SizingReport>,
    mut ui: UiState,
    locale: Locale,
    window: WindowSize,
) -> String {
    let mut fixture = sizing_fixture(report.clone().unwrap_or_else(self::report));
    if report.is_none() {
        fixture.data.sizing = None;
    }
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
    assert!(!html.contains("sizing."), "{name} shows the key of a text");
    dump_page_at(name, &html, &catalog, window);
    html
}

/// The page `name` in French, in both lights, with plain spaces.
fn page(name: &str, report: SizingReport, ui: &UiState) -> String {
    let mut night = ui.clone();
    night.light.system = Light::Night;
    let dark = format!("{name}-night");
    render_in(&dark, Some(report.clone()), night, Locale::Fr, WINDOW);
    render_in(name, Some(report), ui.clone(), Locale::Fr, WINDOW)
        .replace(['\u{a0}', '\u{202f}'], " ")
}

/// The text of `html` without its tags, one space between the pieces.
fn text(html: &str) -> String {
    let mut out = String::new();
    let mut tag = false;
    for char in html.chars() {
        match char {
            '<' => {
                tag = true;
                out.push(' ');
            }
            '>' => tag = false,
            _ if !tag => out.push(char),
            _ => {}
        }
    }
    let out = out.replace("&#39;", "'").replace("&#38;", "&");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The page itself, without the frame around it.
fn center(html: &str) -> &str {
    let start = html.find("<main").expect("the page");
    let end = html[start..].find("</main>").expect("its end");
    &html[start..start + end]
}

fn in_order(text: &str, parts: &[&str]) {
    let mut last = 0;
    for part in parts {
        let at = text[last..]
            .find(part)
            .unwrap_or_else(|| panic!("{part:?} missing or out of order in {}", &text[last..]));
        last += at + part.len();
    }
}

#[test]
fn the_page_says_what_to_raise_and_what_to_lower() {
    let html = page("sizing", report(), &sizing_ui());
    let page = center(&html);
    in_order(
        &text(page),
        &[
            "Prometheus 7 jours, lus à 14:06",
            "36 cœurs et 54 Gi sont réservés pour rien, et 5 workloads risquent de manquer",
            "C'est 19 % du CPU et 7 % de la mémoire que les Nodes offrent.",
            "Workload Namespace Pods CPU habituel / demandé, par Pod Pic de mémoire / demandé, par Pod",
            "À relever 5 Pourquoi",
            "checkout-api Deployment checkout 6 205m / 500m 745 Mi / 512 Mi Tué faute de mémoire",
            "argocd-repo-server Deployment argocd 2 340m / aucun 890 Mi / aucune Aucune request",
            "À baisser 11 En trop, tous ses Pods",
            "search-indexer StatefulSet search 5 540m / 2 cœurs",
            "node-exporter DaemonSet, un par Node monitoring 12",
            "storefront Deployment HPA web 12",
            "Rien à changer, 7",
            "Pas assez de mesures, 2",
            "Suivis par un VerticalPodAutoscaler, 1",
            "Les Jobs, les CronJobs et les Pods sans",
            "Une limite n'est jamais baissée",
        ],
    );
    // The tabs of the main bar, with their counts.
    in_order(&text(&html), &["Tout 26", "À relever 5", "À baisser 11"]);
    // The page has its entry in the sidebar, under "Workloads".
    in_order(&text(&html), &["Workloads", "Dimensionnement", "Pods"]);
}

#[test]
fn an_unfolded_row_shows_its_containers_and_its_yaml() {
    let html = page(
        "sizing-raise",
        opened("checkout-api"),
        &opened_ui("checkout-api"),
    );
    let page = center(&html);
    in_order(
        &text(page),
        &[
            "Conteneur Utilisé, 7 j Demandé Proposé Limite",
            "api CPU 205m 500m 250m 1 cœur",
            "Mémoire 745 Mi 512 Mi 1 Gi 768 Mi → 1,25 Gi",
            "Le vrai besoin de mémoire du conteneur api n'est pas connu",
            "Argo CD gère ce Deployment",
            "containers: - name: api resources: requests: cpu: 250m memory: 1Gi limits:",
            "Copier le YAML",
            "Éditer…",
        ],
    );
    // What is copied is the text of the block, line by line.
    let yaml = page
        .split_once("id=\"rsz-yaml\"")
        .and_then(|(_, rest)| rest.split_once("</pre>"))
        .map(|(yaml, _)| yaml)
        .expect("the YAML");
    assert!(yaml.contains("containers:\n"), "{yaml}");
    assert!(yaml.contains("        memory: 1Gi\n"), "{yaml}");

    let html = page_of("sizing-lower", "catalog-api");
    in_order(
        &text(center(&html)),
        &[
            "api CPU 165m 1 cœur 200m",
            "istio-proxy ajouté au Pod CPU 18m",
            "istio-proxy n'est pas dans ce Deployment",
            "containers: - name: api",
        ],
    );
    assert!(!center(&html).contains("- name: istio-proxy"));

    let html = page_of("sizing-hpa", "storefront");
    in_order(
        &text(center(&html)),
        &["storefront vise 70 % de ce qui est demandé (CPU). Il ajoutera des Pods dès 280m"],
    );
}

fn page_of(name: &str, workload: &str) -> String {
    page(name, opened(workload), &opened_ui(workload))
}

#[test]
fn the_yaml_that_is_not_read_yet_cannot_be_copied() {
    let mut waiting = opened("cart");
    waiting.open = None;
    let html = page("sizing-yaml-waiting", waiting, &opened_ui("cart"));
    let text = text(center(&html));
    assert!(text.contains("Lecture de ce Deployment…"), "{text}");
    assert!(!text.contains("Copier le YAML"), "{text}");
}

#[test]
fn the_folded_groups_open() {
    let mut ui = sizing_ui();
    ui.sizing.tab = SizingTab::All;
    ui.sizing.groups = [Group::Fine, Group::Unseen, Group::Autoscaled].into();
    ui.namespace = NamespaceFilter::from_names(["shop".to_string(), "search".to_string()]);
    let html = page("sizing-groups", report(), &ui);
    in_order(
        &text(center(&html)),
        &[
            "À baisser 4",
            "Rien à changer, 1",
            "pricing",
            "Pas assez de mesures, 1",
            "gift-cards",
            "2 jours vus",
            "Suivis par un VerticalPodAutoscaler, 1",
            "search-api",
            "search-api-vpa",
        ],
    );
}

#[test]
fn a_page_that_misses_something_says_so() {
    let html = page("sizing-incomplete", incomplete_report(), &sizing_ui());
    in_order(
        &text(center(&html)),
        &[
            "La page est incomplète.",
            "Réessayer",
            "VerticalPodAutoscalers",
            "kubectl auth can-i list verticalpodautoscalers.autoscaling.k8s.io --all-namespaces",
            "Copier",
            "sont réservés pour rien",
        ],
    );

    let mut nothing = report();
    nothing.workloads.clear();
    nothing.read_at = None;
    nothing.failed = incomplete_report().failed;
    let html = page("sizing-failed", nothing, &sizing_ui());
    let text = text(center(&html));
    in_order(
        &text,
        &[
            "Réessayer",
            "Ce que les workloads ont utilisé n'a pas pu être lu",
        ],
    );
    assert!(!text.contains("réservés"), "{text}");
    assert!(!text.contains("lus à"), "{text}");
    assert!(!self::text(&html).contains("Tout 0"), "nothing was counted");

    // What the network cut three times is read again by the button only.
    let mut cut = report();
    cut.failed = Some(SizingFailure {
        code: Code::WatchUnreachable,
        params: Params::new(),
    });
    let html = page("sizing-cut", cut, &sizing_ui());
    let said = self::text(center(&html));
    assert!(said.contains("Serveur injoignable."), "{said}");
    assert!(said.contains("Réessayer") && !said.contains("Nouvelle tentative"));
}

#[test]
fn the_page_waits_without_a_false_answer() {
    let html = render_in("sizing-waiting", None, sizing_ui(), Locale::Fr, WINDOW);
    let page = center(&html);
    assert!(page.contains("aria-busy=\"true\""));
    assert!(text(page).contains("Lecture de 7 jours…"));
    assert!(!text(page).contains("réserv"));

    let html = render_in(
        "sizing-reading",
        Some(reading_report()),
        sizing_ui(),
        Locale::Fr,
        WINDOW,
    )
    .replace('\u{a0}', " ");
    in_order(
        &text(center(&html)),
        &["Lecture de 7 jours : 1 sur 4", "checkout-api"],
    );

    // The report of the Prometheus before is not shown.
    let mut other = report();
    other.target.service = "thanos".to_string();
    other.reading = Some(SizingProgress { done: 0, total: 1 });
    let html = render_in("sizing-other", Some(other), sizing_ui(), Locale::Fr, WINDOW);
    assert!(!center(&html).contains("checkout-api"));
}

#[test]
fn without_a_prometheus_the_page_says_why_it_needs_one() {
    let mut ui = sizing_ui();
    ui.prometheus = None;
    let html = page("sizing-empty", report(), &ui);
    let page = center(&html);
    in_order(
        &text(page),
        &[
            "Il faut le Prometheus du cluster",
            "metrics-server ne donne que le présent",
            "Choisir le Prometheus…",
        ],
    );
    assert!(!page.contains("checkout-api"), "no value is invented");
    assert!(!html.contains("Workloads affichés"), "no tabs either");
}

#[test]
fn the_page_holds_in_five_languages_and_in_a_small_window() {
    for (locale, lede) in [
        (Locale::En, "54"),
        (Locale::Fr, "54"),
        (Locale::Es, "54"),
        (Locale::De, "54"),
        (Locale::Pt, "54"),
    ] {
        let name = format!("sizing-{}", locale.code());
        let html = render_in(
            &name,
            Some(opened("checkout-api")),
            opened_ui("checkout-api"),
            locale,
            WINDOW,
        );
        assert!(text(center(&html)).contains(lede), "{name}");
    }
    for (name, window) in [("small", SMALL), ("tiny", TINY)] {
        render_in(
            &format!("sizing-{name}"),
            Some(opened("catalog-api")),
            opened_ui("catalog-api"),
            Locale::Fr,
            window,
        );
    }
    let mut night = opened_ui("checkout-api");
    night.light.system = Light::Night;
    render_in(
        "sizing-small-night",
        Some(opened("checkout-api")),
        night,
        Locale::De,
        SMALL,
    );
}

/// What a screen reader has of `html`: its text, with nothing put between two pieces.
fn read(html: &str) -> String {
    let pieces = html.split('<');
    let pieces = pieces.map(|piece| piece.split_once('>').map_or(piece, |(_, text)| text));
    let text = pieces.collect::<String>();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A margin is no space: read aloud, "checkout-apiDeployment" is one word.
#[test]
fn the_name_and_the_kind_of_a_workload_are_two_words() {
    let html = page("sizing-read", report(), &sizing_ui());
    let page = read(center(&html));
    for words in [
        "À relever 5",
        "checkout-api Deployment",
        "storefront Deployment HPA",
    ] {
        assert!(page.contains(words), "{words} in {page}");
    }
    let html = page_of("sizing-read-open", "catalog-api");
    let open = read(center(&html));
    assert!(open.contains("istio-proxy ajouté au Pod"), "{open}");
}
