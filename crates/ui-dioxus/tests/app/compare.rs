//! The page "Compare" on screen, rendered headless with dioxus-ssr: two namespaces of a cluster,
//! the menu of a side, the hidden groups, another cluster before it is read, while it is reached
//! and after, and the two ways in (S1 to S10 of `docs/behaviour.md`).
//!
//! With `KD_DIOXUS_DUMP_DIR` the pages are written, in both lights.

use dioxus::prelude::*;
use kd_api::Code;
use kd_api::compare::{CompareGroup, CompareReport, Comparison, OtherCluster, Side};
use kd_api::connection::{ConnectionFailure, ConnectionState};
use kd_catalog::{Catalog, Locale};
use kd_tokens::room::Light;
use kd_ui_dioxus::compare::{follow, toggle_menu};
use kd_ui_dioxus::fixture::compare::{
    OTHER, approval, asked, compare_fixture, compare_ui, namespaces, other, place, report,
    two_clusters, ui_of,
};
use kd_ui_dioxus::fixture::fleet::dump_page_at;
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

/// The whole page, as tall as it is: for the pictures.
const TALL: WindowSize = WindowSize {
    width: 1440.0,
    height: 1240.0,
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
    let key = html.match_indices("compare.").any(|(at, own)| {
        html[at + own.len()..].starts_with(|next: char| next.is_ascii_lowercase())
    });
    assert!(!key, "{name} shows the key of a text");
    dump_page_at(name, &html, &catalog, window);
    html
}

/// The page `name` in French, in both lights, with plain spaces.
fn page_at(name: &str, report: Option<&CompareReport>, ui: &UiState, window: WindowSize) -> String {
    let fixture = || compare_fixture(report.cloned());
    let mut night = ui.clone();
    night.light.system = Light::Night;
    let dark = format!("{name}-night");
    render_in(&dark, fixture(), night, Locale::Fr, window);
    render_in(name, fixture(), ui.clone(), Locale::Fr, window).replace(['\u{a0}', '\u{202f}'], " ")
}

fn page(name: &str, report: &CompareReport, ui: &UiState) -> String {
    page_at(name, Some(report), ui, WINDOW)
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

/// The part of `html` from the opening of the tag with `class` to its end.
fn from<'a>(html: &'a str, class: &str) -> &'a str {
    let at = html.find(class);
    &html[at.unwrap_or_else(|| panic!("no {class}"))..]
}

#[test]
fn two_namespaces_are_side_by_side() {
    let mut ui = compare_ui();
    ui.compare.unfolded.insert("Deployment/api".to_string());
    let html = page_at("compare", Some(&report()), &ui, TALL);
    assert!(text(&html).contains("Comparer"));
    assert!(
        center(&html).contains("title=\"Côté gauche (1)"),
        "not a view"
    );
    in_order(
        &text(center(&html)),
        &[
            "Montrer Versions 3 Réplicas 3 CPU et mémoire 3 Configuration 3 Volumes 1 Réseau 2 Autres champs 2",
            "Copier en Markdown y",
            "Lu à 14:06",
            "9 objets diffèrent et 4 n'existent que d'un côté. 23 sont pareils.",
            "Une différence n'est pas une erreur",
            "Objet Ce qui diffère shop eks-paris shop-staging eks-paris",
            "Diffèrent 9",
            "api Deployment Image et 8 autres …/shop/api : 1.8.2 …/shop/api : 1.9.0-rc.1",
            "Réplicas HorizontalPodAutoscaler 3 à 10 1",
            "CPU demandé api 250m 100m",
            "Variable LOG_LEVEL api valeur non affichée différente, non affichée",
            "Variable CHECKOUT_V2 api absente présente",
            "9 lignes diffèrent, 41 sont pareilles Ouvrir dans shop Ouvrir dans shop-staging",
            "search Deployment search-staging à droite Image et 2 autres",
            "redis Release Helm Chart",
            "D'un seul côté 4",
            "nightly-report CronJob présent absent",
            "mailhog Deployment absent présent",
            "stripe-live Secret présent · Opaque absent",
            "23 objets pareils 6 Deployments, 5 Services, 7 ConfigMaps, 5 Secrets",
            "Ce que la page ne dit pas",
            "leur contenu n'a pas été lu",
        ],
    );
}

/// "Lu à" is the moment of an answer: when nothing could be read, the page was only tried.
#[test]
fn a_page_that_read_nothing_says_when_it_was_tried() {
    let mut own = report();
    for (nothing_read, word, other) in [(true, "Essayé à", "Lu à"), (false, "Lu à", "Essayé à")]
    {
        own.answer = Some(Comparison {
            nothing_read,
            ..Comparison::default()
        });
        let said = text(center(&page("compare-tried", &own, &compare_ui())));
        assert!(said.contains(word) && !said.contains(other), "{said}");
    }
}

/// No side is called right or wrong: nothing of the page has the colour of a problem.
#[test]
fn a_difference_has_no_colour_of_a_problem() {
    let mut ui = compare_ui();
    ui.compare.unfolded.insert("Deployment/api".to_string());
    let html = page("compare-plain", &report(), &ui);
    for word in ["critical", "warning", "badge", "bad"] {
        assert!(!center(&html).contains(word), "{word}");
    }
}

#[test]
fn a_hidden_group_leaves_the_page() {
    let mut ui = compare_ui();
    ui.compare.hidden = [CompareGroup::Replicas, CompareGroup::Resources].into();
    ui.compare.unfolded.insert("same".to_string());
    let html = page("compare-hidden", &report(), &ui);
    let shown = center(&html);
    assert_eq!(shown.matches("cmp-chip off").count(), 2);
    in_order(
        &text(shown),
        &[
            "Diffèrent 8",
            "api Deployment Image et 4 autres",
            "D'un seul côté 4",
            "1 objet ne diffère que par ce qui est masqué worker · Réplicas, CPU et mémoire",
            "23 objets pareils",
            "Deployments cart, catalog, mailer, media, pricing, storefront",
        ],
    );
}

#[test]
fn the_menu_of_the_right_side_offers_the_other_clusters() {
    let mut ui = compare_ui();
    toggle_menu(&mut ui, Side::Right);
    let html = page("compare-menu", &report(), &ui);
    let menu = from(center(&html), "cmp-menu");
    in_order(
        &text(menu),
        &[
            "Namespaces de eks-paris",
            "billing",
            "shop à gauche",
            "shop-staging",
            "Un autre cluster",
            OTHER,
            "kind-local",
            "legacy-oidc",
            "Choisir un autre cluster ne contacte rien : la page demande avant de le lire.",
        ],
    );
    assert_eq!(menu.matches("option fixed").count(), 1);
    // The highlight of the keyboard goes over a cluster that cannot be opened too.
    let options = menu.matches("role=\"option\"").count();
    ui.compare.menu.as_mut().expect("the menu").cursor = options - 1;
    let html = page("compare-menu-last", &report(), &ui);
    let menu = from(center(&html), "cmp-menu");
    let last = menu.rsplit("<li").next().expect("the last choice");
    assert!(last.contains("legacy-oidc"), "{last}");
    assert!(last.contains("class=\"option sel fixed\""), "{last}");
    assert_eq!(menu.matches("class=\"option sel").count(), 1);
    toggle_menu(&mut ui, Side::Left);
    let html = page("compare-menu-left", &report(), &ui);
    assert!(!text(from(center(&html), "cmp-menu")).contains("Un autre cluster"));
}

#[test]
fn the_page_asks_for_a_side_first() {
    let html = page_at("compare-choose", None, &ui_of(None), WINDOW);
    in_order(
        &text(center(&html)),
        &[
            "shop eks-paris Choisir un namespace, ou un autre cluster",
            "Avec quoi comparer shop ?",
            "La page ne fait que lire.",
            "Choisir 2",
        ],
    );
    assert!(!center(&html).contains("fbar"));
    let html = page_at("compare-wait", None, &compare_ui(), WINDOW);
    assert!(center(&html).contains("aria-busy"));
}

#[test]
fn the_page_asks_before_it_reads_another_cluster() {
    let ui = ui_of(Some(place(Some(OTHER), "shop")));
    let html = page("compare-ask", &asked(Some(false)), &ui);
    in_order(
        &text(center(&html)),
        &[
            "eks-paris shop · le cluster ouvert eks-francfort pas encore lu",
            "Lire eks-francfort une fois ?",
            "eks-paris reste ouvert à côté. Rien de ce qui est lu n'est gardé sur le disque.",
            "Cluster eks-francfort B7E1.gr7.eu-central-1.eks.example.com",
            "Accès Le plugin aws sera lancé. Vous ne l'avez pas encore approuvé",
            "Lire et comparer ↵ Annuler",
        ],
    );
    // A cluster and its address are two words.
    assert!(read(center(&html)).contains("eks-francfort B7E1.gr7"));
    let field = from(center(&html), "cmp-namespace\" type");
    assert!(field.contains("value=\"shop\""));
}

/// The same question as when a context is opened, with the path of the program.
#[test]
fn a_new_plugin_is_approved_in_the_same_dialog() {
    let waiting = other(OtherCluster::Approval(approval()));
    let mut ui = ui_of(Some(waiting.right.clone()));
    follow(&mut ui, Some(&waiting));
    let html = page("compare-approval", &waiting, &ui);
    let dialog = text(from(&html, "role=\"alertdialog\""));
    for part in ["aws", "/opt/homebrew/bin/aws", OTHER] {
        assert!(dialog.contains(part), "{part} is not in {dialog}");
    }
    ui.screen = Screen::Overview;
    let html = page("compare-approval-elsewhere", &waiting, &ui);
    assert!(!html.contains("/opt/homebrew/bin/aws"));
}

#[test]
fn a_login_and_a_failure_are_said_on_the_page() {
    let login = other(OtherCluster::Connecting(ConnectionState::Interactive {
        plugin: "aws".to_string(),
        url: Some("https://device.sso.example.com".to_string()),
        device_code: Some("WDJB-MJHT".to_string()),
        stderr_tail: Vec::new(),
    }));
    let ui = ui_of(Some(login.right.clone()));
    let html = page("compare-login", &login, &ui);
    let shown = text(center(&html));
    in_order(
        &shown,
        &["WDJB-MJHT", "https://device.sso.example.com", "Annuler"],
    );

    let mut params = kd_api::Params::new();
    params.insert("plugin".into(), "aws".into());
    let failure = ConnectionFailure {
        relogin_command: Some("aws sso login --profile francfort".to_string()),
        ..ConnectionFailure::new(Code::AuthCredentialsExpired, params)
    };
    let mut failed = two_clusters();
    failed.other = Some(OtherCluster::Failed(failure));
    let html = page("compare-failed", &failed, &ui);
    in_order(
        &text(center(&html)),
        &[
            "aws sso login --profile francfort",
            "Réessayer",
            "Copier la commande",
            "8 objets diffèrent",
        ],
    );
    // The last answer is still there: nothing to go back to.
    assert!(!text(center(&html)).contains("Annuler"));
}

#[test]
fn two_clusters_say_that_the_second_is_closed() {
    let report = two_clusters();
    let mut ui = ui_of(Some(report.right.clone()));
    ui.compare.unfolded.insert("Deployment/api".to_string());
    let html = page_at("compare-clusters", Some(&report), &ui, TALL);
    in_order(
        &text(center(&html)),
        &[
            "8 objets diffèrent",
            "Ingresses, non comparés. eks-francfort : jean@example.com n'a pas le droit de les lister.",
            "kubectl auth can-i list ingresses.networking.k8s.io -n shop --context=eks-francfort",
            "Copier",
            "eks-paris shop · le cluster ouvert",
            "eks-francfort shop · lu à 14:06, connexion fermée",
            "Ouvrir dans eks-paris eks-francfort n'est pas ouvert",
        ],
    );
}

#[test]
fn a_small_window_reads_in_every_language() {
    for locale in Locale::ALL {
        let name = format!("compare-small-{}", locale.code());
        let report = two_clusters();
        let mut ui = ui_of(Some(report.right.clone()));
        ui.compare.unfolded.insert("Deployment/api".to_string());
        let html = render_in(&name, compare_fixture(Some(report)), ui, locale, SMALL);
        let title = Catalog::french_utc()
            .with_locale(locale)
            .text(kd_catalog::compare::keys::TITLE);
        assert!(text(&html).contains(&title), "{name}");
        let name = format!("compare-ask-{}", locale.code());
        let ui = ui_of(Some(place(Some(OTHER), "shop")));
        let fixture = compare_fixture(Some(asked(Some(false))));
        render_in(&name, fixture, ui, locale, SMALL);
    }
}

/// The page has no entry in the sidebar: the list of the Namespaces and the palette open it,
/// and the entry of the Namespaces stays lit.
#[test]
fn the_namespaces_and_the_palette_lead_to_the_page() {
    let button = |name: &str, (fixture, ui): (Fixture, UiState)| {
        let html = render_in(name, fixture, ui, Locale::Fr, WINDOW);
        let shown = center(&html);
        shown.find("cmp-way").map(|at| text(&shown[at..]))
    };
    let own = button("compare-namespaces", namespaces()).expect("a button");
    assert!(own.contains("Comparer"));
    let nodes = kd_ui_dioxus::fixture::group::nodes();
    assert_eq!(button("compare-nodes", nodes), None);

    let namespaces = Screen::Kind(kd_ui_dioxus::overview::kinds::namespaces());
    let ui = compare_ui();
    assert_eq!(ui.sidebar_cursor, namespaces);
    let html = page("compare-sidebar", &report(), &ui);
    let sidebar = from(&html, "<nav");
    let sidebar = &sidebar[..sidebar.find("</nav>").expect("its end")];
    assert!(!text(sidebar).contains("Comparer"));
    assert_eq!(sidebar.matches(" active").count(), 1);
    assert!(text(from(sidebar, " active")).contains("Namespaces"));

    let mut ui = UiState::default();
    kd_ui_dioxus::palette::open_palette(&mut ui, kd_ui_dioxus::palette::PaletteMode::Search);
    kd_ui_dioxus::palette::set_query(&mut ui, "comparer".to_string());
    let html = page("compare-palette", &report(), &ui);
    assert!(text(from(&html, "palette")).contains("Comparer"));
}

/// What a screen reader has of `html`: its text, with nothing put between two pieces.
fn read(html: &str) -> String {
    let pieces = html.split('<');
    let pieces = pieces.map(|piece| piece.split_once('>').map_or(piece, |(_, text)| text));
    let text = pieces.collect::<String>();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A margin is no space: read aloud, "apiDeployment" is one word.
#[test]
fn the_name_and_the_kind_of_an_object_are_two_words() {
    let html = page("compare-read", &report(), &compare_ui());
    let page = read(center(&html));
    for words in [
        "api Deployment",
        "search Deployment search-staging à droite",
        "mailhog Deployment",
        "23 objets pareils 6 Deployments",
    ] {
        assert!(page.contains(words), "{words} in {page}");
    }
}
