//! The page "All my clusters" on screen, rendered headless with dioxus-ssr: before the first
//! choice, before anything is read, while the clusters are read, and after; what each key does;
//! and its line at the top of the list of the contexts (Z1 to Z12 of `docs/behaviour.md`).
//!
//! With `KD_DIOXUS_DUMP_DIR` the pages are written, in both lights.

use dioxus::prelude::*;
use kd_api::clusters::{ClusterGap, ClusterPart, ClusterReading, GapWhy};
use kd_api::connection::{ConnectionFailure, ConnectionState};
use kd_api::issues::{IssueList, IssueReason, IssueSource};
use kd_api::{Code, Params};
use kd_catalog::{Catalog, Locale};
use kd_shell::clusters::{ClusterState, ClusterStep};
use kd_tokens::room::Light;
use kd_ui_dioxus::clusters::{
    Act, Ask, Enter, Noted, answer, approval, arrived, choose, enter, follow, hold_the_contexts,
    list_key, open, read, row_id, set_query, show_awaited, tick_all, typing,
};
use kd_ui_dioxus::fixture::clusters::{
    CHOSEN, NOW, OPEN, clusters_ui, contexts, fixture, irlande, login, noted, problem,
    read as read_states, request, ui_of, under_way,
};
use kd_ui_dioxus::fixture::fleet::dump_page_at;
use kd_ui_dioxus::keys::{Effect, KeyInput, KeyName};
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
    let key = html.match_indices("clusters.").any(|(at, own)| {
        html[at + own.len()..].starts_with(|next: char| next.is_ascii_lowercase())
    });
    assert!(!key, "{name} shows the key of a text");
    dump_page_at(name, &html, &catalog, window);
    html
}

/// The page `name` in French, in both lights, with plain spaces.
fn page_at(name: &str, is_open: bool, ui: &UiState, window: WindowSize) -> String {
    let mut night = ui.clone();
    night.light.system = Light::Night;
    let dark = format!("{name}-night");
    render_in(&dark, fixture(is_open), night, Locale::Fr, window);
    render_in(name, fixture(is_open), ui.clone(), Locale::Fr, window)
        .replace(['\u{a0}', '\u{202f}'], " ")
}

fn page(name: &str, ui: &UiState) -> String {
    page_at(name, true, ui, WINDOW)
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

/// The text of the row of `context`.
fn row(html: &str, context: &str) -> String {
    let html = center(html);
    let name = format!("title=\"{context}\"");
    let at = html.find(&name).expect("the row");
    let end = html[at..]
        .find("class=\"clu-row")
        .unwrap_or(html.len() - at);
    text(&html[at + name.len() + 1..at + end])
}

/// Presses `key` on the page of `ui`, what it shows noted as the window does.
fn press(ui: &mut UiState, key: KeyInput) -> Vec<Effect> {
    ui.clusters.noted = noted(&ui.clusters);
    let outcome = list_key(ui, &key);
    ui.clusters.noted = Noted::default();
    assert!(outcome.handled, "{key:?}");
    outcome.effects
}

fn plain(text: &str) -> KeyInput {
    KeyInput::plain(KeyName::Char(text.to_string()))
}

/// Changes the state of `context`.
fn with(ui: &mut UiState, context: &str, state: ClusterState) {
    let mut states = (*ui.clusters.states).clone();
    states.insert(context.to_string(), state);
    ui.clusters.states = states.into();
}

fn of(reading: ClusterReading) -> ClusterState {
    ClusterState {
        reading: Some(reading),
        ..ClusterState::default()
    }
}

// ---------------------------------------------------------------- what the page says

#[test]
fn the_clusters_with_problems_come_first() {
    let html = page("clusters", &clusters_ui());
    assert!(text(&html).contains("Tous mes clusters"));
    in_order(
        &text(center(&html)),
        &[
            "Choisir les clusters 6",
            "Lus entre 13:21 et 14:06 Tout lire r",
            "Au moins 7 problèmes critiques sur 3 clusters.",
            "1 cluster n'a rien à signaler, 1 a été lu à moitié, 1 n'a pas pu être lu et 1 lecture date de plus de 30 minutes.",
            "eks-francfort v1.30.8 · 1 Node sur 9 pas prêt 4 critiques et 1 à regarder",
            "Le Node ip-10-1-7-203 est NotReady 18m",
            "orders-worker ne peut pas télécharger son image orders 44m",
            "ledger-db attend un volume ledger 3h",
            "et 2 autres Lu à 14:05 Ouvrir",
            "eks-paris ouvert v1.31.4 · 12 Nodes 2 critiques et 3 à regarder",
            "et 2 autres En direct Ouvrir",
            "gke-analytics v1.31.2 · Nodes non lus Au moins 1 critique",
            "spark-driver redémarre en boucle analytics 26m",
            "Lu à moitié. jean@example.com n'a pas le droit de lister : Nodes, PersistentVolumeClaims.",
            "Lu à 14:06 Ouvrir",
            "homelab v1.29.2 Serveur 192.168.1.40:6443 injoignable Dernière lecture à 13:21 : rien à signaler",
            "Essayé à 14:06 Réessayer",
            "eks-irlande v1.31.4 · 6 Nodes Rien à signaler Lu à 14:05 Ouvrir",
            "aks-partage v1.29.9 · 4 Nodes 2 critiques",
            "Lu il y a 45 min Relire",
        ],
    );
    page_at("clusters-small", true, &clusters_ui(), SMALL);
}

#[test]
fn nothing_is_read_before_a_click() {
    let ui = ui_of(&CHOSEN, Default::default());
    let html = page("clusters-never", &ui);
    in_order(
        &text(center(&html)),
        &[
            "Rien n'est lu avant votre clic Tout lire r",
            "5 clusters n'ont pas encore été lus.",
            "« Tout lire » se connecte à chacun, le lit une fois, puis ferme la connexion. Le cluster ouvert est déjà à jour.",
            "eks-paris ouvert",
            "eks-francfort exec · aws Pas encore lu Lire",
            "homelab certificat client Pas encore lu Lire",
        ],
    );
}

/// "Nothing to report" is for a cluster that was read whole, and only lately.
#[test]
fn nothing_to_report_needs_a_whole_reading() {
    let quiet = "Rien à signaler";
    let mut ui = clusters_ui();
    assert!(row(&page("clusters-quiet", &ui), "eks-irlande").contains(quiet));
    let mut half = irlande();
    half.gaps = pods_gap(GapWhy::Timeout);
    with(&mut ui, "eks-irlande", of(half.clone()));
    let own = row(&page("clusters-half", &ui), "eks-irlande");
    assert!(!own.contains(quiet), "{own}");
    in_order(
        &own,
        &["Aucun problème dans ce qui a été lu", "Lu à moitié."],
    );
    half.blank = true;
    with(&mut ui, "eks-irlande", of(half));
    let own = row(&page("clusters-blank", &ui), "eks-irlande");
    assert!(own.contains("Rien n'a pu être lu"), "{own}");

    // Alone and quiet, but not read whole: the sentence says so too.
    let mut ui = ui_of(&["eks-irlande"], Default::default());
    with(&mut ui, "eks-irlande", of(irlande()));
    let html = page("clusters-one", &ui);
    assert!(text(center(&html)).contains("Rien à signaler sur 1 cluster."));
    let mut old = irlande();
    old.at = NOW - 31 * 60_000;
    with(&mut ui, "eks-irlande", of(old));
    let html = page("clusters-old", &ui);
    let own = text(center(&html));
    in_order(
        &own,
        &[
            "Toutes les lectures sont anciennes.",
            "Lu il y a 31 min Relire",
        ],
    );
    assert!(center(&html).contains("clu-row on old"));
}

fn pods_gap(why: GapWhy) -> Vec<ClusterGap> {
    vec![ClusterGap {
        part: ClusterPart::Pods,
        why,
        within: Vec::new(),
    }]
}

/// Whatever the reason, the row names what is missing.
#[test]
fn a_list_that_was_not_read_is_named() {
    for (why, said) in [
        (GapWhy::Forbidden, "n'a pas le droit de lister : Pods."),
        (GapWhy::Timeout, "Pas de réponse à temps pour : Pods."),
        (GapWhy::TooMuch, "Trop d'objets pour tout lire : Pods."),
        (GapWhy::Unreachable, "N'ont pas pu être lus : Pods."),
        (GapWhy::Failed, "N'ont pas pu être lus : Pods."),
    ] {
        let mut ui = clusters_ui();
        let mut half = irlande();
        half.gaps = pods_gap(why);
        with(&mut ui, "eks-irlande", of(half));
        let own = row(&page("clusters-gap", &ui), "eks-irlande");
        assert!(own.contains(said), "{own}");
    }
}

/// A context the kubeconfig lost keeps its row, which offers to take it off the page.
#[test]
fn a_context_that_is_gone_says_so() {
    let ui = ui_of(&[OPEN, "eks-tokyo"], Default::default());
    let html = page("clusters-gone", &ui);
    in_order(
        &row(&html, "eks-tokyo"),
        &["Ce contexte n'est plus dans le kubeconfig.", "Retirer"],
    );
    let mut ui = ui;
    let act = Enter::Act("eks-tokyo".to_string(), Act::Remove);
    let effects = enter(&mut ui, "clu-eks-tokyo", act);
    assert_eq!(ui.clusters.chosen, [OPEN]);
    let left = Ask::Keep(vec![OPEN.to_string()]);
    assert_eq!(effects, [Effect::Clusters(left)]);
}

/// What happened and what to do are two lines, as in the banner of the cluster that is open.
#[test]
fn a_refused_login_says_what_happened_then_what_to_do() {
    let failure = ConnectionFailure::new(
        Code::AuthUnauthorized,
        Params::from([("context".to_string(), "homelab".to_string())]),
    );
    let mut ui = clusters_ui();
    let failed = ClusterState {
        step: ClusterStep::Failed { at: NOW, failure },
        ..ClusterState::default()
    };
    with(&mut ui, "homelab", failed);
    let html = page("clusters-refused", &ui);
    assert!(
        center(&html).contains(
            "<p class=\"clu-said\"><b>Le serveur refuse les identifiants (401) sur homelab</b></p>\
             <p>Se reconnecter, puis réessayer</p>"
        ),
        "{}",
        row(&html, "homelab")
    );
}

// ---------------------------------------------------------------- while it reads

#[test]
fn one_cluster_signs_in_and_the_others_wait() {
    let mut ui = ui_of(&CHOSEN, under_way(login()));
    ui.clusters.asked = CHOSEN[1..].iter().map(ToString::to_string).collect();
    ui.clusters.order = CHOSEN.iter().map(ToString::to_string).collect();
    let html = page("clusters-login", &ui);
    in_order(
        &text(center(&html)),
        &[
            "Lecture : 2 sur 5 Arrêter",
            "6 problèmes critiques sur 2 clusters, lecture en cours.",
            "Une seule connexion à la fois demande votre accord ou votre navigateur. Les autres clusters attendent leur tour.",
            "eks-paris",
            "eks-francfort",
            "eks-irlande",
            "gke-analytics",
            "WDJB-MJHT",
            "Passer ce cluster",
            "aks-partage",
            "Attend son tour : ce cluster se connecte aussi avec un plugin",
            "homelab certificat client Lecture en cours",
        ],
    );
    assert!(center(&html).contains("href=\"https://device.example.com/activate\""));
    assert!(approval(&ui).is_none());
}

#[test]
fn the_approval_names_its_cluster_and_is_asked_once() {
    let mut ui = ui_of(&CHOSEN, under_way(ClusterStep::Approval(request())));
    ui.clusters.asked = CHOSEN[1..].iter().map(ToString::to_string).collect();
    let html = page("clusters-approval", &ui);
    let at = html.find("alertdialog").expect("the question");
    in_order(
        &text(&html[at..]),
        &[
            "Lancer le plugin d'authentification ?",
            "gke-gcloud-auth-plugin va s'exécuter pour se connecter à gke-analytics.",
            "Programme : /opt/homebrew/bin/gke-gcloud-auth-plugin",
            "1 autre cluster attend son tour pour se connecter.",
            "Passer ce cluster",
            "Approuver et se connecter",
        ],
    );
    // Nothing is asked over another page.
    let mut away = ui.clone();
    away.screen = Screen::Pods;
    assert!(approval(&away).is_none());
    // Answered, the question closes at once, and its answer goes out once.
    let mut refused = ui.clone();
    let skip = Ask::Skip("gke-analytics".to_string());
    assert_eq!(answer(&mut refused, false), [Effect::Clusters(skip)]);
    let approve = Ask::Approve(request().fingerprint);
    assert_eq!(answer(&mut ui, true), [Effect::Clusters(approve)]);
    assert!(approval(&ui).is_none());
    assert!(answer(&mut ui, true).is_empty());
    // Asked again later (its file changed back), it is a new question.
    let login = under_way(login());
    follow(&mut ui.clusters, login);
    follow(
        &mut ui.clusters,
        under_way(ClusterStep::Approval(request())),
    );
    assert!(approval(&ui).is_some());
}

/// A row never moves under the pointer while something is read.
#[test]
fn the_rows_keep_their_places_while_it_reads() {
    let mut ui = ui_of(&CHOSEN, Default::default());
    press(&mut ui, plain("r"));
    assert_eq!(ui.clusters.order, CHOSEN);
    follow(&mut ui.clusters, under_way(ClusterStep::Reading));
    let html = page("clusters-reading", &ui);
    let order = [
        OPEN,
        "eks-francfort",
        "eks-irlande",
        "gke-analytics",
        "aks-partage",
        "homelab",
    ];
    in_order(&text(center(&html)), &order);
    follow(&mut ui.clusters, read_states());
    let html = page("clusters-done", &ui);
    in_order(
        &text(center(&html)),
        &["eks-francfort", OPEN, "gke-analytics", "homelab"],
    );
}

// ---------------------------------------------------------------- the keys

#[test]
fn r_reads_every_cluster_but_the_open_one() {
    let mut ui = clusters_ui();
    let effects = press(&mut ui, plain("r"));
    let [Effect::Clusters(Ask::Read(contexts))] = effects.as_slice() else {
        panic!("{effects:?}");
    };
    let mut contexts = contexts.clone();
    contexts.sort();
    let mut wanted: Vec<String> = CHOSEN[1..].iter().map(ToString::to_string).collect();
    wanted.sort();
    assert_eq!(contexts, wanted);
    // Twice changes nothing while it reads.
    follow(&mut ui.clusters, under_way(ClusterStep::Reading));
    assert!(press(&mut ui, plain("r")).is_empty());
    // One more joins what is read.
    ui.clusters.noted = noted(&ui.clusters);
    let again = read(&mut ui, vec!["eks-irlande".to_string()]);
    assert_eq!(
        again,
        [Effect::Clusters(Ask::Read(vec!["eks-irlande".to_string()]))]
    );
    assert_eq!(ui.clusters.asked.len(), 5);
}

#[test]
fn the_arrows_go_through_the_clusters_and_their_problems() {
    let mut ui = clusters_ui();
    let down = press(&mut ui, plain("j"));
    let first = ui.clusters.selected.clone().expect("a problem");
    assert!(first.starts_with("clu-eks-francfort/"), "{first}");
    assert_eq!(down, [Effect::RevealIssue(first)]);
    press(&mut ui, KeyInput::plain(KeyName::ArrowUp));
    assert_eq!(ui.clusters.selected, Some(row_id("eks-francfort")));
    press(&mut ui, KeyInput::plain(KeyName::End));
    let last = ui.clusters.selected.clone().expect("the last one");
    assert!(last.starts_with("clu-aks-partage/"), "{last}");
    let html = page("clusters-cursor", &ui);
    assert_eq!(center(&html).matches("aria-current").count(), 1);
}

/// Enter on a problem opens its cluster on that problem, whatever its lists hold at first.
#[test]
fn enter_opens_the_cluster_on_its_problem() {
    let mut ui = clusters_ui();
    press(&mut ui, plain("j"));
    let effects = press(&mut ui, KeyInput::plain(KeyName::Enter));
    let name = "eks-francfort";
    assert_eq!(effects, [Effect::Clusters(Ask::Open(name.to_string()))]);
    assert_eq!(ui.screen, Screen::Clusters, "until its host runs");

    ui.reset_for_new_context();
    let effects = arrived(&mut ui, name);
    let sent = |effect: &Effect| matches!(effect, Effect::Send { .. });
    assert!(!effects.iter().any(sent), "{effects:?}");
    assert_eq!(ui.screen, Screen::Issues);
    // The choice and the readings stay for the way back.
    assert_eq!(ui.clusters.chosen, CHOSEN);
    assert!(ui.clusters.states.contains_key(name));

    // Its lists arrive one by one.
    let node = problem(IssueReason::NodeNotReady, "", "ip-10-1-7-203", 18);
    let other = problem(IssueReason::ImagePull, "orders", "orders-worker", 44);
    let list = |open| IssueList {
        open,
        ..IssueList::empty(NOW)
    };
    assert!(show_awaited(&mut ui, None).is_none());
    assert!(show_awaited(&mut ui, Some(&list(vec![other.clone()]))).is_none());
    let shown = show_awaited(&mut ui, Some(&list(vec![other.clone(), node.clone()])));
    assert_eq!(shown.as_deref(), Some(node.id.as_str()));
    assert_eq!(ui.issues.selected, Some(node.id.clone()));
    assert!(ui.issues.reveal, "in view once the list is drawn");
    // Then the user goes where they like.
    kd_ui_dioxus::issues::select(&mut ui, other.id.clone());
    assert!(show_awaited(&mut ui, Some(&list(vec![other, node]))).is_none());
}

/// The page as `host` has it, in French, with plain spaces.
fn hosted(name: &str, host: Fixture, ui: &UiState) -> String {
    render_in(name, host, ui.clone(), Locale::Fr, WINDOW).replace(['\u{a0}', '\u{202f}'], " ")
}

/// The problems of the open cluster come again only when they change: an hour without a change
/// is no old reading.
#[test]
fn the_open_cluster_is_never_an_old_reading() {
    let mut ui = ui_of(&["eks-irlande", OPEN], Default::default());
    with(&mut ui, "eks-irlande", of(irlande()));
    let mut host = fixture(true);
    let issues = host.data.issues.as_mut().expect("its problems");
    issues.at = NOW - 60 * 60_000;
    let html = hosted("clusters-open-quiet", host, &ui);
    let own = text(center(&html));
    in_order(
        &own,
        &[
            "2 problèmes critiques sur 1 cluster.",
            "1 cluster n'a rien à signaler.",
            OPEN,
            "En direct Ouvrir",
            "eks-irlande",
        ],
    );
    assert!(!html.contains(" old\""), "no row is dimmed");
}

/// A list without a problem that still waits for a source does not say that there is none.
#[test]
fn the_open_cluster_has_nothing_to_report_once_all_of_it_was_read() {
    let ui = ui_of(&[OPEN], Default::default());
    for (name, waits) in [("read", false), ("first", true)] {
        let mut host = fixture(true);
        let list = host.data.issues.as_mut().expect("its problems");
        list.open.clear();
        list.counts = Default::default();
        if waits {
            list.unanswered = vec![IssueSource::Deployments];
        }
        let html = hosted(&format!("clusters-open-{name}"), host, &ui);
        let own = text(center(&html));
        assert_eq!(own.contains("Rien à signaler"), !waits, "{name}: {own}");
    }
}

/// What is wrong with the connection of the open cluster is on its row. It is neither a
/// cluster nobody read, nor one that is up to date.
#[test]
fn an_open_cluster_that_is_not_connected_is_not_one_never_read() {
    let offline = || {
        let mut host = fixture(true);
        host.status.connection.state = ConnectionState::Offline;
        host
    };
    let mut ui = ui_of(&[OPEN, "eks-irlande"], Default::default());
    let html = hosted("clusters-open-offline", offline(), &ui);
    let own = text(center(&html));
    assert!(own.contains("« Tout lire » se connecte à chacun"), "{own}");
    assert!(!own.contains("Le cluster ouvert est déjà à jour"), "{own}");

    with(&mut ui, "eks-irlande", of(irlande()));
    let html = hosted("clusters-open-offline-read", offline(), &ui);
    let own = text(center(&html));
    assert!(own.contains("1 cluster n'a rien à signaler."), "{own}");
    assert!(!own.contains("Tout lire » se connecte"), "{own}");
    assert!(!own.contains("pas encore été lu"), "{own}");
}

/// The page came from another context: only the one it asked for lands on its problems.
#[test]
fn another_context_opens_as_it_always_did() {
    let mut ui = clusters_ui();
    press(&mut ui, KeyInput::plain(KeyName::Enter));
    ui.reset_for_new_context();
    assert!(arrived(&mut ui, "k3d-lab").is_empty());
    assert_eq!(ui.screen, Screen::Overview);
}

#[test]
fn the_open_cluster_shows_its_problems_at_once() {
    let mut ui = clusters_ui();
    ui.clusters.selected = Some(row_id(OPEN));
    let effects = press(&mut ui, KeyInput::plain(KeyName::Enter));
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::Clusters(_))),
        "{effects:?}"
    );
    assert_eq!(ui.screen, Screen::Issues);
}

// ---------------------------------------------------------------- the choice

#[test]
fn the_first_opening_offers_the_contexts() {
    let mut ui = ui_of(&[], Default::default());
    let html = page("clusters-choose", &ui);
    let own = text(center(&html));
    in_order(
        &own,
        &[
            "Quels clusters mettre sur cette page ?",
            "Choisir ne contacte rien.",
            "Tout cocher",
            "eks-paris",
            "rancher-edge-03",
            "Mettre 0 cluster sur la page",
            "8 contextes dans le kubeconfig",
        ],
    );
    assert!(!own.contains("Annuler"), "there is nothing to go back to");
    // Not the label of the field it stands in.
    assert!(center(&html).contains("aria-label=\"Tout cocher\""));
    // The one sign of Enter.
    assert!(own.contains("⌘↵") && !own.contains('↩'));
    assert!(center(&html).contains("disabled"));
    assert_eq!(center(&html).matches("clu-opt off").count(), 1);

    // The field types, the arrows move, Enter ticks, and one that cannot sign in stays out.
    assert!(typing(&ui));
    press(&mut ui, KeyInput::plain(KeyName::Enter));
    press(&mut ui, KeyInput::plain(KeyName::ArrowDown));
    press(&mut ui, KeyInput::plain(KeyName::Enter));
    set_query(&mut ui, "RANCHER".to_string());
    press(&mut ui, KeyInput::plain(KeyName::Enter));
    let ticked = &ui.clusters.choosing.as_ref().expect("a choice").ticked;
    assert_eq!(ticked.len(), 2);
    set_query(&mut ui, "lab".to_string());
    tick_all(&mut ui, &contexts(true));
    page("clusters-ticked", &ui);
    let mut done = KeyInput::plain(KeyName::Enter);
    done.command = true;
    let effects = press(&mut ui, done);
    let chosen = [OPEN, "eks-francfort", "homelab", "k3d-lab"];
    assert_eq!(ui.clusters.chosen, chosen, "in the order of the kubeconfig");
    let kept = Ask::Keep(chosen.map(str::to_string).to_vec());
    assert_eq!(effects.first(), Some(&Effect::Clusters(kept)));
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::Clusters(Ask::Read(_)))),
        "choosing contacts nothing"
    );
    assert!(!typing(&ui));
}

#[test]
fn escape_gives_the_choice_up() {
    let mut ui = clusters_ui();
    choose(&mut ui);
    tick_all(&mut ui, &contexts(true));
    press(&mut ui, KeyInput::plain(KeyName::Escape));
    assert_eq!(ui.clusters.chosen, CHOSEN);
    assert!(ui.clusters.choosing.is_none());
}

// ---------------------------------------------------------------- the way in

#[test]
fn the_list_of_the_contexts_leads_to_the_page() {
    let mut ui = clusters_ui();
    ui.screen = Screen::Pods;
    let _ = kd_ui_dioxus::picker::open_picker(&mut ui, None);
    let html = page("clusters-picker", &ui);
    in_order(
        &text(&html),
        &[
            "Tous mes clusters 6 clusters · Lus entre 13:21 et 14:06 G A",
            "eks-paris",
        ],
    );
    // Not over what a filter leaves.
    let mut filtered = ui.clone();
    kd_ui_dioxus::picker::set_query(&mut filtered, "eks".to_string());
    let html = page("clusters-picker-filtered", &filtered);
    assert!(!html.contains("clu-wall"));
    open(&mut ui);
    assert_eq!(ui.screen, Screen::Clusters);
    assert!(!ui.picker.open);
}

/// Before any context is open the page works too, and every way out leads to the list.
#[test]
fn before_a_context_is_open_the_list_is_behind_the_page() {
    let mut ui = ui_of(&CHOSEN[1..], read_states());
    ui.screen = Screen::Overview;
    ui.picker.pinned = true;
    ui.picker.open = true;
    page_at("clusters-picker-start", false, &ui, WINDOW);
    open(&mut ui);
    assert!(!ui.picker.open && ui.picker.pinned);
    let html = page_at("clusters-start", false, &ui, WINDOW);
    assert!(text(center(&html)).contains("eks-francfort"));
    assert!(!text(center(&html)).contains("ouvert"));
    hold_the_contexts(&mut ui);
    assert!(!ui.picker.open, "it stays on the page");
    let mut left = ui.clone();
    left.screen = Screen::Pods;
    hold_the_contexts(&mut left);
    assert!(left.picker.open && left.picker.pinned);
    press(&mut ui, KeyInput::plain(KeyName::Escape));
    assert!(ui.picker.open && ui.picker.pinned);
}

#[test]
fn every_language_has_its_words() {
    for locale in Locale::ALL {
        let code = locale.code();
        for (name, ui) in [
            ("clusters", clusters_ui()),
            ("clusters-login", ui_of(&CHOSEN, under_way(login()))),
            ("clusters-choose", ui_of(&[], Default::default())),
        ] {
            let name = format!("{name}-{code}");
            let html = render_in(&name, fixture(true), ui, locale, WINDOW);
            assert!(!center(&html).contains('{'), "{name}");
        }
    }
}
