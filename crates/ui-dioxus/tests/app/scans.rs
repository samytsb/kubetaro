//! The page "Scan results" and the tab "Scans" of a workload on screen, rendered headless with
//! dioxus-ssr (X1 to X10 of `docs/behaviour.md`): both tools, one of them, none, what is being
//! read, what was refused, and what nobody scanned.
//!
//! With `KD_DIOXUS_DUMP_DIR` the pages are written, in both lights.

use dioxus::prelude::*;
use kd_api::scans::{ScanDoubt, ScanTools, ScansReport};
use kd_catalog::{Catalog, Locale};
use kd_tokens::room::Light;
use kd_ui_dioxus::fixture::fleet::dump_page_at;
use kd_ui_dioxus::fixture::scans::{
    BOTH, CHECKOUT, POLICIES_ONLY, reading_report, refused, report, scans_fixture, scans_ui,
    tab_fixture, tab_ui, workload_scans,
};
use kd_ui_dioxus::scans::{Floor, Group, Unfolded};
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
    assert!(!html.contains("scans."), "{name} shows the key of a text");
    dump_page_at(name, &html, &catalog, window);
    html
}

/// The page `name` in French, in both lights, with plain spaces.
fn both_lights(name: &str, fixture: impl Fn() -> Fixture, ui: &UiState) -> String {
    let mut night = ui.clone();
    night.light.system = Light::Night;
    let dark = format!("{name}-night");
    render_in(&dark, fixture(), night, Locale::Fr, WINDOW);
    render_in(name, fixture(), ui.clone(), Locale::Fr, WINDOW).replace(['\u{a0}', '\u{202f}'], " ")
}

fn page(name: &str, report: &ScansReport, ui: &UiState) -> String {
    both_lights(name, || scans_fixture(report.clone()), ui)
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

/// The detail, without the frame around it.
fn drawer(html: &str) -> &str {
    let start = html.find("<aside class=\"drawer").expect("the detail");
    let end = html[start..].find("</aside>").expect("its end");
    &html[start..start + end]
}

/// The sidebar.
fn sidebar(html: &str) -> &str {
    let end = html.find("<main").or(html.find("<aside class=\"drawer"));
    &html[..end.expect("a page")]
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

/// Nothing of the page is an alarm, and nothing of it is good news (X3, X5).
fn quiet(html: &str) {
    for class in ["hot", "crit", "warn", "ok", "good", "danger"] {
        for found in [format!("\"{class}\""), format!(" {class}\"")] {
            assert!(!html.contains(&found), "a class {class}");
        }
    }
    let said = text(html).to_lowercase();
    for word in ["sécuris", "sûr ", "sain", "aucun risque", "score"] {
        assert!(!said.contains(word), "{word}");
    }
}

fn unfolded(on: Unfolded) -> UiState {
    let mut ui = scans_ui();
    ui.scans.selected = Some(on.id());
    ui.scans.unfolded = Some(on);
    ui
}

#[test]
fn the_page_puts_what_has_a_fix_first() {
    let html = page("scans", &report(), &scans_ui());
    let page = center(&html);
    in_order(
        &text(page),
        &[
            "Un correctif existe pour 15 vulnérabilités critiques et 115 hautes, dans 8 images",
            "Image",
            "Tourne dans",
            "Avec un correctif 8",
            "ghcr.io/shop/ checkout-api :2.14.3",
            "et 2 autres",
            "19 sur 21",
            "postgres",
            "ancien",
            "Pas encore lues 2",
            "En lire 2 de plus",
            "Sans correctif publié 2",
            "Ni critique ni haute 2",
            "Rien trouvé 1",
            "Sans rapport 2",
            "38 rapports",
        ],
    );
    quiet(page);
    let bar = text(sidebar(&html));
    in_order(&bar, &["Dimensionnement", "Résultats des scans", "Pods"]);
    assert!(
        !html.contains("role=\"tablist\""),
        "the images, and nothing else"
    );
}

#[test]
fn an_unfolded_image_says_what_to_update_and_links_to_known_sites_only() {
    let html = page(
        "scans-image",
        &report(),
        &unfolded(Unfolded::Image(CHECKOUT.to_string())),
    );
    let page = center(&html);
    in_order(
        &text(page),
        &[
            "Paquet à mettre à jour",
            "Image de base , debian 12.5",
            "openssl 3.0.11-1 3.0.14-1 2 4 CVE-2026-31789",
            "Application",
            "golang.org/x/crypto",
            "Tourne dans",
            "checkout-worker",
            "checkout-canary staging",
        ],
    );
    let links: Vec<&str> = page
        .split("href=\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .collect();
    assert_eq!(links.len(), 5, "one for each package");
    for link in links {
        assert_eq!(kd_api::scans::flaw_link(link), Some(link));
    }
    assert!(page.contains("rel=\"noreferrer\""));
    quiet(page);
    // The keyboard on a workload: its line has the ring, whole. It cuts what goes out of it.
    let mut ui = unfolded(Unfolded::Image(CHECKOUT.to_string()));
    let image = ui.scans.selected.clone().expect("the image");
    ui.scans.selected = Some(format!("{image}/Deployment/checkout/checkout-worker"));
    let html = both_lights("scans-image-run", || scans_fixture(report()), &ui);
    let lines = html.matches("<p class=\"on\"").count();
    assert_eq!(lines, 1, "the line of the workload");
}

#[test]
fn what_nobody_scanned_is_said_in_its_own_words() {
    let mut ui = unfolded(Unfolded::Image("ghcr.io/shop/front:3.3.0".to_string()));
    ui.scans.groups = [Group::NoFix, Group::Empty, Group::Unscanned].into();
    let html = page("scans-unscanned", &report(), &ui);
    let page = center(&html);
    in_order(
        &text(page),
        &[
            "Sans correctif publié 2",
            "memcached",
            "legacy-soap",
            "Rien trouvé 1",
            "static",
            "Sans rapport 2",
            "debug-tools",
            "– –",
            "front",
            "L'image a changé.",
        ],
    );
    quiet(page);
}

/// The page is about the images: the rules that are broken have a page of their own.
#[test]
fn a_cluster_with_policies_only_has_no_page_of_scans() {
    let html = page("scans-images-only", &report(), &scans_ui());
    assert!(!html.contains("role=\"tablist\""), "one part has no tab");
    let said = text(center(&html));
    assert!(
        said.contains("checkout-api") && !said.contains("olitique"),
        "{said}"
    );
    let mut rules = report();
    rules.tools = POLICIES_ONLY;
    rules.images.clear();
    let html = page("scans-policies-only", &rules, &scans_ui());
    assert!(!html.contains("scan-results"), "no entry");
    assert!(text(sidebar(&html)).contains("Conformité"));
}

/// No tool: no entry in the sidebar, and one sentence on the page the palette opened.
#[test]
fn without_a_tool_there_is_no_entry_and_the_page_says_why() {
    let none = ScansReport::default();
    let html = page("scans-none", &none, &scans_ui());
    assert!(!html.contains("scan-results"), "no entry");
    in_order(&text(center(&html)), &["Trivy Operator"]);
    let unknown = ScansReport {
        tools_unknown: true,
        ..ScansReport::default()
    };
    let other = page("scans-unknown", &unknown, &scans_ui());
    assert_ne!(text(center(&other)), text(center(&html)));
    let elsewhere = UiState {
        screen: Screen::Pods,
        ..UiState::default()
    };
    let html = page("scans-entry", &report(), &elsewhere);
    assert!(text(sidebar(&html)).contains("Résultats des scans"));
}

#[test]
fn what_is_being_read_and_what_was_refused_are_said() {
    let html = page("scans-reading", &reading_report(), &scans_ui());
    assert!(center(&html).contains("aria-busy=\"true\""));
    let mut own = report();
    // The Pods still say which images run.
    own.gaps = vec![refused()];
    for image in &mut own.images {
        (image.counts, image.fixes, image.doubt) = (None, None, None);
        image.scanned_at = None;
    }
    own.images_read = kd_api::scans::ScanProgress::default();
    let html = page("scans-refused", &own, &scans_ui());
    let said = text(center(&html));
    in_order(
        &said,
        &[
            "dev",
            "kubectl auth can-i list vulnerabilityreports.aquasecurity.github.io --all-namespaces",
            "Copier",
            "17 images tournent.",
            "Rapport non lu 17",
        ],
    );
    assert!(!said.contains("Sans rapport"), "nobody knows");
    // Without the Pods, nothing says what runs.
    let mut blind = report();
    blind.blind = true;
    let html = page(
        "scans-blind",
        &blind,
        &unfolded(Unfolded::Image(CHECKOUT.to_string())),
    );
    assert!(!html.contains("class=\"scn-side\""));
}

/// "Lu à" is the moment of an answer: when nothing could be read, the page was only tried.
#[test]
fn a_page_that_read_nothing_says_when_it_was_tried() {
    for (nothing_read, word, other) in [(true, "Essayé à", "Lu à"), (false, "Lu à", "Essayé à")]
    {
        let mut own = report();
        own.gaps = vec![refused()];
        own.nothing_read = nothing_read;
        let html = page("scans-tried", &own, &scans_ui());
        let said = text(center(&html));
        assert!(said.contains(word) && !said.contains(other), "{said}");

        let mut own = workload_scans();
        own.gaps = vec![refused()];
        own.nothing_read = nothing_read;
        let make = || tab_fixture(Some(own.clone()));
        let html = both_lights("scans-tab-tried", make, &tab_ui());
        let said = text(drawer(&html));
        assert!(said.contains(word) && !said.contains(other), "{said}");
    }
}

#[test]
fn the_filters_say_what_they_keep() {
    let mut ui = scans_ui();
    ui.scans.floor = Floor::Critical;
    ui.scans.fixable = true;
    let html = page("scans-filtered", &report(), &ui);
    let said = text(center(&html));
    in_order(
        &said,
        &["Avec un correctif 7", "Pas encore lues 1", "Sans rapport 2"],
    );
    assert!(!said.contains("Rien trouvé"));
    assert_eq!(center(&html).matches("aria-pressed=\"true\"").count(), 2);
}

/// "View" is the word of a saved view of a list.
#[test]
fn a_button_says_its_name_then_its_key() {
    let html = page("scans-buttons", &report(), &scans_ui());
    for title in ["Relire les rapports (r)", "Avec un correctif (f)"] {
        assert!(html.contains(&format!("title=\"{title}\"")), "{title}");
    }
    assert!(!html.contains("Vue «"));
    let tab = both_lights(
        "scans-tab-buttons",
        || tab_fixture(Some(workload_scans())),
        &tab_ui(),
    );
    assert!(drawer(&tab).contains("title=\"Relire les rapports (r)\""));
    assert!(!drawer(&tab).contains("Vue «"));
}

#[test]
fn the_page_holds_in_a_small_window_and_in_every_language() {
    let ui = unfolded(Unfolded::Image(CHECKOUT.to_string()));
    for locale in Locale::ALL {
        let name = format!("scans-{}", locale.code());
        let html = render_in(&name, scans_fixture(report()), ui.clone(), locale, SMALL);
        assert!(center(&html).contains("checkout-api"));
        let name = format!("scans-tab-{}", locale.code());
        let fixture = tab_fixture(Some(workload_scans()));
        let html = render_in(&name, fixture, tab_ui(), locale, SMALL);
        assert!(drawer(&html).contains("CVE-2026-31789"));
    }
}

// ---------------------------------------------------------------- the tab

#[test]
fn the_tab_of_a_workload_has_its_images_then_its_rules() {
    let mut ui = tab_ui();
    let detail = ui.detail.as_mut().expect("a detail");
    detail.scans.insert("api/no-fix".to_string());
    let html = both_lights("scans-tab", || tab_fixture(Some(workload_scans())), &ui);
    let drawer = drawer(&html);
    in_order(
        &text(drawer),
        &[
            "Scans",
            "Événements",
            "Lu à",
            "api",
            CHECKOUT,
            "4 critiques, 17 hautes, 41 moyennes, 77 basses.",
            "il y a 2 jours, sur debian 12.5",
            "Critique CVE-2026-31789 openssl 3.0.11-1 3.0.14-1",
            "golang.org/x/net ×2",
            "10 ",
            "2 ",
            "CVE-2026-45853",
            "118 ",
            "envoy envoyproxy/envoy:v1.29.1",
            "Pas de rapport.",
            "Règles non respectées",
            "require-requests-limits validate-resources Moyenne Kyverno",
            "KSV-0014 Root file system is not read-only Haute Trivy",
        ],
    );
    let tab = &drawer[drawer.find("class=\"scn-tab\"").expect("the tab")..];
    quiet(tab);
}

#[test]
fn the_tab_says_what_it_does_not_know() {
    let html = both_lights("scans-tab-reading", || tab_fixture(None), &tab_ui());
    assert!(drawer(&html).contains("aria-busy=\"true\""));
    // What came for another object is not about this one.
    let mut other = workload_scans();
    other.key.name = "front".to_string();
    let html = both_lights(
        "scans-tab-other",
        || tab_fixture(Some(other.clone())),
        &tab_ui(),
    );
    assert!(!drawer(&html).contains("CVE-"));

    let mut own = workload_scans();
    own.containers.clear();
    own.rules.clear();
    own.found = ScanTools::default();
    let html = both_lights(
        "scans-tab-nothing",
        || tab_fixture(Some(own.clone())),
        &tab_ui(),
    );
    assert_eq!(text(drawer(&html)).matches("Pas de rapport.").count(), 2);

    // The report of the image before: its numbers show with its name.
    let mut own = workload_scans();
    if let kd_api::scans::ContainerFinding::Read(flaws) = &mut own.containers[0].finding {
        flaws.doubt = Some(ScanDoubt::ImageChanged);
        flaws.scanned = Some("ghcr.io/shop/checkout-api:2.14.2".to_string());
    }
    let html = both_lights(
        "scans-tab-changed",
        || tab_fixture(Some(own.clone())),
        &tab_ui(),
    );
    in_order(
        &text(drawer(&html)),
        &["L'image a changé.", "ghcr.io/shop/checkout-api:2.14.2"],
    );
}

/// Without a scanner the detail has no such tab.
#[test]
fn a_cluster_without_a_scanner_has_no_tab() {
    let mut ui = tab_ui();
    let detail = ui.detail.as_mut().expect("a detail");
    detail.tab = kd_api::detail::DetailTab::Overview;
    for (tools, there) in [(ScanTools::default(), false), (BOTH, true)] {
        let fixture = scans_fixture(ScansReport {
            tools,
            ..ScansReport::default()
        });
        let html = render_in("scans-tab-none", fixture, ui.clone(), Locale::Fr, WINDOW);
        assert_eq!(text(drawer(&html)).contains("Scans"), there);
    }
}

/// What a screen reader has of `html`: its text, with nothing put between two pieces.
fn read(html: &str) -> String {
    let pieces = html.split('<');
    let pieces = pieces.map(|piece| piece.split_once('>').map_or(piece, |(_, text)| text));
    let text = pieces.collect::<String>();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A margin is no space: read aloud, "Avec un correctif8" is one word.
#[test]
fn a_title_and_its_count_are_two_words() {
    let html = page("scans-read", &report(), &scans_ui());
    let page = read(center(&html));
    for words in ["Avec un correctif 8", "Sans rapport 2", "9d ancien"] {
        assert!(page.contains(words), "{words} in {page}");
    }
}
