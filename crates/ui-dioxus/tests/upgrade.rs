//! The page "Before an upgrade" on screen, rendered headless with dioxus-ssr: what is to settle,
//! an answer that found nothing, what could not be read, its tabs, its unfolded rows, the Helm
//! releases, and the two ways in (U1 to U9 of `docs/behaviour.md`).
//!
//! With `KD_DIOXUS_DUMP_DIR` the pages are written, in both lights.

use dioxus::prelude::*;
use kd_api::upgrade::{UpgradeRead, UpgradeReport};
use kd_catalog::{Catalog, Locale};
use kd_tokens::room::Light;
use kd_ui_dioxus::fixture::fleet::dump_page_at;
use kd_ui_dioxus::fixture::group::nodes;
use kd_ui_dioxus::fixture::upgrade::{
    answer, calm_report, manifests_answer, refused, report, upgrade_fixture, upgrade_ui,
};
use kd_ui_dioxus::keys::{Effect, FocusTarget};
use kd_ui_dioxus::source::{Fixture, Source};
use kd_ui_dioxus::state::{Screen, UiState, WindowSize};
use kd_ui_dioxus::ui::{App, AppContext};
use kd_ui_dioxus::upgrade::UpgradeTab;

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
    let key = html.match_indices("upgrade.").any(|(at, own)| {
        html[at + own.len()..].starts_with(|next: char| next.is_ascii_lowercase())
    });
    assert!(!key, "{name} shows the key of a text");
    dump_page_at(name, &html, &catalog, window);
    html
}

/// The page `name` in French, in both lights, with plain spaces.
fn page(name: &str, report: &UpgradeReport, ui: &UiState) -> String {
    let fixture = || upgrade_fixture(Some(report.clone()));
    let mut night = ui.clone();
    night.light.system = Light::Night;
    let dark = format!("{name}-night");
    render_in(&dark, fixture(), night, Locale::Fr, WINDOW);
    render_in(name, fixture(), ui.clone(), Locale::Fr, WINDOW).replace(['\u{a0}', '\u{202f}'], " ")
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

/// The whole page, as tall as it is: for the pictures.
const TALL: WindowSize = WindowSize {
    width: 1440.0,
    height: 1200.0,
};

/// The part of `html` from the opening of the tag with `class` to its end.
fn from<'a>(html: &'a str, class: &str) -> &'a str {
    let at = html.find(class);
    &html[at.unwrap_or_else(|| panic!("no {class}"))..]
}

#[test]
fn the_page_says_what_to_settle_before_the_next_version() {
    let ui = upgrade_ui();
    let html = page("upgrade", &report(answer()), &ui);
    let shown = center(&html);
    in_order(
        &text(shown),
        &[
            "Passer de 1.31 à 1.32 1.33 1.34",
            "Copier en Markdown y",
            "Lu à 14:06",
            "7 points à régler avant de passer en 1.32",
            "2 autres à vérifier. 19 workloads s'arrêteront un moment pendant le drain de leur Node.",
            "Versions 1",
            "1.28 1.29 1.30 1.31 1.32 API server Kubelets 2 Nodes 9 Nodes 12 Nodes",
            "Acceptés par une API server 1.32",
            "2 Nodes en 1.28",
            "À mettre à jour avant l'API server : une 1.32 accepte les kubelets depuis la 1.29 Node",
            "API retirées en 1.32 2",
            "FlowSchema flowcontrol.apiserver.k8s.io/v1beta3 devient flowcontrol.apiserver.k8s.io/v1 servie depuis la 1.29",
            "Un client Appelée depuis le démarrage de l'API server. Seul son journal d'audit dit par qui Compteur d'appels",
            "argocd-flow argocd-controller l'a écrit en v1beta3 le 12/12. À vérifier : il a pu changer depuis Trace dans l'objet",
            "PriorityLevelConfiguration en v1beta3 : servie, sans trace d'utilisation",
            "14 releases Helm n'ont pas été lues.",
            "Leurs manifestes sont dans des Secrets. Lire les manifestes",
            "Drain des Nodes 5",
            "api Exige 1 Pod prêt sur 1 : n'autorise jamais d'en arrêter un PodDisruptionBudget payments worker-3",
            "checkout Exige 3 Pods prêts, 2 pour l'instant : débloqué quand 2 Pods de plus seront prêts PodDisruptionBudget checkout 3 Nodes",
            "importer-0 Dans 2 budgets, importer et batch : Kubernetes refuse l'éviction Pod batch worker-5",
            "debug-toolbox Sans contrôleur : le drain s'arrête, et rien ne le recrée si on le supprime Pod default worker-2",
            "ledger-db-0 Son volume est sur ce Node : il ne peut pas repartir ailleurs Pod payments worker-3",
            "19 workloads à 1 seul réplica : coupure le temps que le Pod reparte ailleurs",
            "412 Pods avec un emptyDir : son contenu est perdu avec le Pod",
            "Webhooks d'admission 1",
            "validate.policy.example.com Refuse les Pods et les Deployments : aucun Pod prêt derrière policy-webhook ValidatingWebhook policy-system",
            "Ce que cette page ne vérifie pas",
            "Argo CD, External Secrets, cert-manager",
            "jusqu'à la 1.38",
            "Les appels aux API dépréciées sont comptés par une seule API server",
        ],
    );
    // The sure ones have the dot, the others the ring.
    let rows = &shown[shown.find("upg-row").expect("a row")..];
    assert_eq!(rows.matches("class=\"bad\"").count(), 7);
    assert_eq!(rows.matches("class=\"watch\"").count(), 2);
    assert!(!text(shown).contains("Aucun Pod sans contrôleur"));
    // The bar: the title, then the tabs with what each has.
    let bar = from(&html, "class=\"mainbar");
    in_order(
        &text(&bar[..bar.find("</header>").expect("its end")]),
        &[
            "Avant une mise à jour",
            "Tout 9 Versions 1 API 2 Drain 5 Webhooks 1",
        ],
    );
    // The keyboard is on the first row.
    let current = from(shown, "upg-row on");
    assert!(text(current).contains("2 Nodes en 1.28"));
    for (name, light) in [
        ("upgrade-tall", Light::Day),
        ("upgrade-tall-night", Light::Night),
    ] {
        let mut ui = upgrade_ui();
        ui.light.system = light;
        let fixture = upgrade_fixture(Some(report(answer())));
        render_in(name, fixture, ui, Locale::Fr, TALL);
    }
}

/// Nothing found is not "you can upgrade": the page says what it read, and what it did not.
#[test]
fn an_answer_that_found_nothing_says_what_was_checked_and_what_was_not() {
    let html = page("upgrade-calm", &calm_report(), &upgrade_ui());
    let shown = center(&html);
    in_order(
        &text(shown),
        &[
            "Rien de bloquant dans ce qui a été lu",
            "7 workloads s'arrêteront un moment pendant le drain de leur Node. 1 vérification n'a pas pu être faite.",
            "Appels aux API dépréciées non lus.",
            "Le compte kind-admin n'a pas le droit de lire les métriques de l'API server.",
            "kubectl auth can-i get /metrics",
            "Copier",
            "Versions 1.34 1.35 1.36 1.37",
            "23 Nodes à 3 versions au plus de la 1.37",
            "API retirées en 1.37",
            "Ce cluster ne sert aucune des 2 API qui partent (ServiceCIDR v1beta1 et IPAddress v1beta1)",
            "6 releases Helm n'ont pas été lues.",
            "12 budgets laissent chacun partir au moins 1 Pod",
            "Aucun Pod sans contrôleur",
            "7 workloads à 1 seul réplica",
            "28 Pods avec un emptyDir",
            "4 webhooks refusent tout quand ils ne répondent pas : chacun a un Pod prêt",
            "Ce que cette page ne vérifie pas",
        ],
    );
    let said = text(shown);
    assert!(!said.contains("Le compteur est celui"), "it was not read");
    assert!(!shown.contains("class=\"bad\"") && !shown.contains("class=\"watch\""));
    let bar = from(&html, "class=\"mainbar");
    assert!(!bar[..bar.find("</header>").expect("its end")].contains("class=\"c\""));
}

#[test]
fn a_tab_shows_its_part_and_the_releases_once_they_were_read() {
    let mut ui = upgrade_ui();
    ui.upgrade.tab = UpgradeTab::Apis;
    let html = page("upgrade-apis", &report(manifests_answer()), &ui);
    let shown = text(center(&html));
    in_order(
        &shown,
        &[
            "Lu à 14:06",
            "API retirées en 1.32 2",
            "FlowSchema",
            "Manifestes des releases Helm 2 14 lus à 14:07, aucune valeur gardée",
            "PodSecurityPolicy policy/v1beta1 déjà retirée en 1.25, sans remplaçante",
            "metrics-server La révision 7 la nomme : la prochaine mise à jour de la release échouera Release Helm kube-system",
            "node-exporter La révision 3 la nomme",
            "12 autres releases : aucune API retirée jusqu'à la 1.32",
            "Ce que cette page ne vérifie pas",
        ],
    );
    for other in [
        "points à régler",
        "Kubelets",
        "Drain des Nodes",
        "Lire les manifestes",
    ] {
        assert!(!shown.contains(other), "{other}");
    }
    let bar = from(&html, "class=\"mainbar");
    in_order(&text(bar), &["Tout 11 Versions 1 API 4 Drain 5 Webhooks 1"]);
    // While they are read, the button waits.
    let mut reading = answer();
    reading.releases.reading = true;
    let html = page("upgrade-reading-releases", &report(reading), &ui);
    assert!(text(center(&html)).contains("Lecture des manifestes…"));
    let ask = from(center(&html), "upg-ask");
    let button = &ask[ask.find("<button").expect("its button")..];
    let button = &button[..button.find('>').expect("its end")];
    assert!(button.contains("aria-disabled=\"true\""), "{button}");
    assert!(!button.contains(" disabled"), "{button}");
    // Its line goes away once they are read: the page has the focus before.
    let effects = kd_ui_dioxus::upgrade::read_manifests();
    assert_eq!(effects.last(), Some(&Effect::Focus(FocusTarget::Table)));
}

#[test]
fn an_unfolded_row_shows_its_objects() {
    let mut ui = upgrade_ui();
    ui.upgrade.unfolded = [
        "upg-Versions--kubelets-1.28".to_string(),
        "upg-single".to_string(),
        "upg-empty-dirs".to_string(),
    ]
    .into();
    ui.upgrade.selected = Some("upg-Versions--kubelets-1.28".to_string());
    let html = page("upgrade-unfolded", &report(answer()), &ui);
    in_order(
        &text(center(&html)),
        &[
            "2 Nodes en 1.28",
            "worker-1 Node worker-2 Node",
            "API retirées en 1.32",
            "19 workloads à 1 seul réplica",
            "tool-0 Deployment tools",
            "tool-18 Deployment tools",
            "412 Pods avec un emptyDir",
            "storefront-0 Pod web",
            "et 212 de plus",
        ],
    );
}

/// What the account may not read takes its section, and only that one.
#[test]
fn a_refusal_names_the_right_and_leaves_the_rest() {
    let mut nodes_refused = answer();
    nodes_refused.versions.kubelets = None;
    nodes_refused.versions.findings = Default::default();
    nodes_refused.apis.apis[0].findings = Default::default();
    let refused = UpgradeReport {
        gaps: vec![
            refused(UpgradeRead::Nodes, "list nodes"),
            refused(
                UpgradeRead::Objects {
                    kind: "FlowSchema".to_string(),
                },
                "list flowschemas.flowcontrol.apiserver.k8s.io",
            ),
        ],
        ..report(nodes_refused)
    };
    let html = page("upgrade-refused", &refused, &upgrade_ui());
    in_order(
        &text(center(&html)),
        &[
            "5 points à régler avant de passer en 1.32",
            "2 vérifications n'ont pas pu être faites.",
            "Nodes non lus. Le compte kind-admin n'en a pas le droit. kubectl auth can-i list nodes Copier",
            "FlowSchemas : objets non lus.",
            "Versions",
            "FlowSchema en v1beta3 : servie, et son utilisation n'a pas pu être lue en entier",
            "PriorityLevelConfiguration en v1beta3 : servie, sans trace d'utilisation",
            "Drain des Nodes 5",
        ],
    );
    // A tab only says what is missing from it.
    let mut ui = upgrade_ui();
    ui.upgrade.tab = UpgradeTab::Drain;
    let html = page("upgrade-refused-drain", &refused, &ui);
    assert!(!text(center(&html)).contains("non lus"));
    // Nothing can be said without the version.
    let nothing = UpgradeReport {
        gaps: vec![kd_api::upgrade::UpgradeGap {
            read: UpgradeRead::Version,
            why: kd_api::upgrade::GapWhy::Failed,
            command: None,
            user: None,
        }],
        answer: None,
        ..report(answer())
    };
    let html = page("upgrade-no-version", &nothing, &upgrade_ui());
    in_order(
        &text(center(&html)),
        &[
            "La version du cluster n'a pas pu être lue, et tout ici en dépend",
            "Version de l'API server non lue. Le cluster ne l'a pas donné.",
        ],
    );
    assert!(!text(center(&html)).contains("Passer de"));
    // "Lu à" is the moment of an answer: there is none, the page was only tried.
    let said = text(center(&html));
    assert!(
        said.contains("Essayé à") && !said.contains("Lu à"),
        "{said}"
    );
}

#[test]
fn the_page_waits_for_its_first_answer() {
    let html = render_in(
        "upgrade-wait",
        upgrade_fixture(None),
        upgrade_ui(),
        Locale::Fr,
        WINDOW,
    );
    let shown = center(&html);
    assert!(shown.contains("aria-busy=\"true\""));
    assert!(text(shown).contains("Lecture du cluster…"));
}

/// A target further than the next version, past what the app knows, in a small window and in
/// each language.
#[test]
fn a_further_target_goes_through_each_version_in_each_language() {
    let mut far = answer();
    far.target = kd_api::upgrade::Minor(34);
    far.known_until = kd_api::upgrade::Minor(33);
    let html = page("upgrade-far", &report(far.clone()), &upgrade_ui());
    in_order(
        &text(center(&html)),
        &[
            "L'API server passe par chaque version, l'une après l'autre : 1.32, 1.33, 1.34",
            "API retirées jusqu'à la 1.34",
            "FlowSchema flowcontrol.apiserver.k8s.io/v1beta3 retirée en 1.32, devient",
            "Cette version de l'app connaît les retraits jusqu'à la 1.33. Les suivants ne sont pas vérifiés",
        ],
    );
    for locale in Locale::ALL {
        let name = format!("upgrade-small-{}", locale.code());
        let fixture = upgrade_fixture(Some(report(far.clone())));
        let html = render_in(&name, fixture, upgrade_ui(), locale, SMALL);
        let title = Catalog::french_utc()
            .with_locale(locale)
            .text(kd_catalog::upgrade::keys::TITLE);
        assert!(text(&html).contains(&title), "{name}");
    }
}

/// The page has no entry in the sidebar: the list of the Nodes and the palette open it, and
/// the entry of the Nodes stays lit.
#[test]
fn the_nodes_and_the_palette_lead_to_the_page() {
    let (fixture, ui) = nodes();
    let html = render_in("upgrade-nodes", fixture, ui, Locale::Fr, WINDOW);
    let button = from(center(&html), "upg-open");
    assert!(
        text(&button[button.find('>').expect("its tag")..]).starts_with("Avant une mise à jour")
    );

    let mut ui = upgrade_ui();
    assert_eq!(
        ui.sidebar_cursor,
        Screen::Kind(kd_ui_dioxus::overview::kinds::nodes())
    );
    let html = page("upgrade-sidebar", &report(answer()), &ui);
    let sidebar = from(&html, "<nav");
    let sidebar = &sidebar[..sidebar.find("</nav>").expect("its end")];
    assert!(!text(sidebar).contains("Avant une mise à jour"));
    assert_eq!(sidebar.matches(" active").count(), 1);
    assert!(text(from(sidebar, " active")).contains("Nodes"));

    ui = UiState::default();
    kd_ui_dioxus::palette::open_palette(&mut ui, kd_ui_dioxus::palette::PaletteMode::Search);
    kd_ui_dioxus::palette::set_query(&mut ui, "mise à jour".to_string());
    let html = page("upgrade-palette", &report(answer()), &ui);
    assert!(text(from(&html, "palette")).contains("Avant une mise à jour"));
}
