use kd_api::compare::SetAside;
use kd_api::{NamespaceFilter, Params};
use kd_catalog::Locale;

use super::*;
use crate::fixture::compare::{
    COMPARE_NOW, OPEN, OTHER, answer, approval as plugin, asked, compare_ui, contexts, line, other,
    place, refused, report, text, two_clusters, ui_of,
};
use crate::keys::handle_key;

fn plain(text: &str) -> String {
    text.replace(['\u{a0}', '\u{202f}'], " ")
}

fn named(name: KeyName) -> KeyInput {
    KeyInput {
        key: name,
        ..KeyInput::char("")
    }
}

/// The page of `report`, in French.
fn shown_of(report: &CompareReport, ui: &CompareUi) -> Center {
    crate::fixture::compare::center(report, ui)
}

fn page_of(report: &CompareReport, ui: &CompareUi) -> Page {
    shown_of(report, ui).page.expect("an answer")
}

fn rows(page: &Page) -> Vec<&Row> {
    let lines = page.lines.iter();
    lines
        .filter_map(|line| match line {
            Line::Row(row) => Some(row.as_ref()),
            _ => None,
        })
        .collect()
}

fn folds(page: &Page) -> Vec<&Fold> {
    let lines = page.lines.iter();
    lines
        .filter_map(|line| match line {
            Line::Fold(fold) => Some(fold),
            _ => None,
        })
        .collect()
}

fn said(cells: &[Cell; 2]) -> [String; 2] {
    [&cells[0], &cells[1]].map(|cell| plain(&joined(&cell.parts)))
}

fn hiding(groups: &[CompareGroup]) -> CompareUi {
    CompareUi {
        hidden: groups.iter().copied().collect(),
        ..CompareUi::default()
    }
}

/// Presses `key` on the page of `report`, as the window does: its rows are there for the key.
fn press_in(ui: &mut UiState, report: Option<&CompareReport>, key: &KeyInput) -> KeyOutcome {
    let pods = crate::fixture::screen_two_pods();
    let kinds = crate::fixture::upgrade::kinds();
    let contexts = contexts();
    let left = left(ui, contexts.first());
    let right = ui.compare.right.clone();
    let world = World {
        contexts: &contexts,
        left: &left,
        right: right.as_ref(),
        now: COMPARE_NOW,
    };
    let center = center(&Catalog::french_utc(), &world, report, &ui.compare);
    ui.compare.shown = Some(Shown {
        asks: matches!(center.panel, Some(Panel::Ask(_))),
        failed: matches!(center.panel, Some(Panel::Failed(_))),
        answered: center.page.is_some(),
        stops: center.page.as_ref().map(stops).unwrap_or_default(),
    });
    handle_key(
        ui,
        key,
        &KeyContext {
            table: &pods,
            picker: &[],
            picker_files: &[],
            chain_focus: &[],
            chain_objects: &[],
            chain_shown: false,
            chain_steps: &[],
            logs: Default::default(),
            known_chain: false,
            exec_block: None,
            edit_block: None,
            dialog_open: false,
            current_context: None,
            palette: &[],
            kind_views: &[],
            issues: None,
            namespace_token: false,
            kinds: &kinds,
        },
    )
}

fn press(ui: &mut UiState, key: KeyInput) -> KeyOutcome {
    press_in(ui, Some(&report()), &key)
}

/// The requests in `effects`.
fn sent(effects: &[Effect]) -> Vec<CompareRequest> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Send {
                command: Command::Compare { request },
                ..
            } => Some(request.clone()),
            _ => None,
        })
        .collect()
}

// ---------------------------------------------------------------- the two sides

#[test]
fn the_left_side_is_the_namespace_the_user_is_in() {
    let contexts = contexts();
    let open = contexts.first();
    let mut ui = ui_of(None);
    assert_eq!(left(&ui, open), "shop", "the one of the context");
    assert_eq!(left(&ui, contexts.get(1)), "default");
    ui.namespace = NamespaceFilter::one("billing");
    assert_eq!(left(&ui, open), "billing", "the one of the lists");
    ui.namespace = NamespaceFilter::from_names(["billing", "monitoring"]);
    assert_eq!(left(&ui, open), "shop");
    ui.compare.left = Some("web".to_string());
    assert_eq!(left(&ui, open), "web", "the one picked on the page");
}

#[test]
fn the_page_asks_once_for_two_sides_and_says_when_it_is_left() {
    let contexts = contexts();
    let open = contexts.first();
    let mut ui = ui_of(None);
    assert_eq!(query(&ui, open), None, "the right side is not chosen");
    assert_eq!(subscription(None, 1, None), None);

    ui.compare.right = Some(place(None, "shop-staging"));
    let wanted = query(&ui, open);
    let (command, sent) = subscription(None, 1, wanted.clone()).expect("a question");
    assert_eq!(
        command,
        Command::Compare {
            request: CompareRequest::Ask {
                left: "shop".to_string(),
                right: place(None, "shop-staging"),
            }
        }
    );
    assert_eq!(subscription(sent.as_ref(), 1, wanted.clone()), None);
    assert!(subscription(sent.as_ref(), 2, wanted).is_some());

    ui.screen = Screen::Pods;
    let (command, after) = subscription(sent.as_ref(), 1, query(&ui, open)).expect("it is left");
    assert_eq!(
        command,
        Command::Compare {
            request: CompareRequest::Leave
        }
    );
    assert_eq!(after, None);
}

#[test]
fn a_report_about_two_other_sides_is_not_shown() {
    let report = report();
    let right = place(None, "shop-staging");
    assert!(about(Some(&report), "shop", Some(&right)).is_some());
    assert!(about(Some(&report), "billing", Some(&right)).is_none());
    assert!(
        about(
            Some(&report),
            "shop",
            Some(&place(Some(OTHER), "shop-staging"))
        )
        .is_none()
    );
    assert!(about(Some(&report), "shop", None).is_none());
}

fn offer(all: bool) -> Offer {
    Offer {
        open: OPEN.to_string(),
        namespaces: ["billing", "shop", "shop-staging"]
            .map(str::to_string)
            .to_vec(),
        all,
        clusters: contexts()
            .into_iter()
            .filter(|own| !own.current)
            .map(|own| Cluster {
                label: own.short_name,
                hint: "x".to_string(),
                supported: own.auth.is_supported(),
                context: own.name,
            })
            .collect(),
    }
}

fn menu(side: Side, query: &str) -> SideMenu {
    SideMenu {
        side,
        query: query.to_string(),
        cursor: 0,
    }
}

#[test]
fn the_menu_has_the_namespaces_and_only_the_right_side_the_other_clusters() {
    let catalog = Catalog::french_utc();
    let right = place(None, "shop-staging");
    let of = |menu: &SideMenu, all| choices(&catalog, menu, "shop", Some(&right), &offer(all));
    let labels =
        |rows: &[Choice]| -> Vec<String> { rows.iter().map(|own| own.label.clone()).collect() };

    let rows = of(&menu(Side::Left, ""), true);
    assert_eq!(labels(&rows), ["billing", "shop", "shop-staging"]);
    assert_eq!(rows[0].group.as_deref(), Some("Namespaces de eks-paris"));
    assert!(rows[1].checked);
    assert_eq!(rows[2].hint.as_deref(), Some("à droite"));

    let rows = of(&menu(Side::Right, ""), true);
    let all = [
        "billing",
        "shop",
        "shop-staging",
        OTHER,
        "kind-local",
        "legacy-oidc",
    ];
    assert_eq!(labels(&rows), all);
    assert_eq!(rows[1].hint.as_deref(), Some("à gauche"));
    assert!(rows[2].checked);
    assert_eq!(rows[3].group.as_deref(), Some("Un autre cluster"));
    assert_eq!(rows[3].pick, Pick::Context(OTHER.to_string()));
    assert_eq!(rows[5].pick, Pick::Nothing, "the app cannot open it");

    assert_eq!(labels(&of(&menu(Side::Right, "FRANC"), true)), [OTHER]);
    // An account that may not list the namespaces can name one.
    assert!(of(&menu(Side::Left, "payments"), true).is_empty());
    assert_eq!(
        labels(&of(&menu(Side::Left, "payments"), false)),
        ["payments"]
    );
    assert!(of(&menu(Side::Left, "Not a name"), false).is_empty());
}

/// Picks `pick` for `side`; nothing is sent by a pick, whatever it is.
fn picked(ui: &mut UiState, side: Side, one: Pick) {
    let contexts = contexts();
    toggle_menu(ui, side);
    let effects = pick(ui, one, contexts.first());
    assert_eq!(sent(&effects), [], "a pick reads nothing by itself");
}

#[test]
fn a_pick_changes_a_side_and_two_namespaces_change_places() {
    let namespace = |name: &str| Pick::Namespace(name.to_string());
    let mut ui = compare_ui();
    ui.compare.unfolded.insert("Deployment/api".to_string());
    picked(&mut ui, Side::Left, namespace("billing"));
    assert_eq!(ui.compare.left.as_deref(), Some("billing"));
    assert_eq!(ui.compare.right, Some(place(None, "shop-staging")));
    assert_eq!(ui.compare.menu, None);
    assert!(ui.compare.unfolded.is_empty(), "other rows");

    picked(&mut ui, Side::Left, namespace("shop-staging"));
    assert_eq!(ui.compare.left.as_deref(), Some("shop-staging"));
    assert_eq!(ui.compare.right, Some(place(None, "billing")));
    picked(&mut ui, Side::Right, namespace("shop-staging"));
    assert_eq!(ui.compare.left.as_deref(), Some("billing"));
    assert_eq!(ui.compare.right, Some(place(None, "shop-staging")));

    // A namespace is not compared with itself.
    let mut ui = ui_of(None);
    picked(&mut ui, Side::Right, namespace("shop"));
    assert_eq!(ui.compare.right, None);
}

#[test]
fn another_cluster_is_only_named_and_cancel_comes_back() {
    let context = |name: &str| Pick::Context(name.to_string());
    let mut ui = compare_ui();
    picked(&mut ui, Side::Right, context(OTHER));
    assert_eq!(ui.compare.right, Some(place(Some(OTHER), "shop")));
    picked(&mut ui, Side::Right, context("kind-local"));
    assert_eq!(ui.compare.right, Some(place(Some("kind-local"), "shop")));
    assert_eq!(sent(&cancel(&mut ui)), []);
    assert_eq!(ui.compare.right, Some(place(None, "shop-staging")));

    // The left side became what was on the right: it is not compared with itself.
    let mut swapped = compare_ui();
    picked(&mut swapped, Side::Right, context(OTHER));
    let namespace = Pick::Namespace("shop-staging".to_string());
    picked(&mut swapped, Side::Left, namespace);
    cancel(&mut swapped);
    assert_eq!(swapped.compare.left.as_deref(), Some("shop-staging"));
    assert_eq!(swapped.compare.right, None);

    toggle_menu(&mut ui, Side::Right);
    assert_eq!(pick(&mut ui, Pick::Nothing, contexts().first()), []);
    assert!(ui.compare.menu.is_some(), "a context the app cannot open");
}

#[test]
fn the_menu_keeps_its_keys() {
    let catalog = Catalog::french_utc();
    let contexts = contexts();
    let mut ui = compare_ui();
    toggle_menu(&mut ui, Side::Right);
    let rows = choices(
        &catalog,
        &menu(Side::Right, ""),
        "shop",
        ui.compare.right.as_ref(),
        &offer(true),
    );
    let press = |ui: &mut UiState, key: KeyInput| menu_key(ui, &key, &rows, contexts.first());
    for _ in 0..3 {
        press(&mut ui, named(KeyName::ArrowDown));
    }
    let outcome = press(&mut ui, named(KeyName::ArrowUp));
    assert_eq!(outcome.effects, [Effect::RevealNamespaceRow(2)]);
    press(&mut ui, named(KeyName::ArrowDown));
    assert!(!press(&mut ui, KeyInput::char("1")).handled, "it is typed");
    assert!(press(&mut ui, named(KeyName::Enter)).handled);
    assert_eq!(ui.compare.right, Some(place(Some(OTHER), "shop")));

    toggle_menu(&mut ui, Side::Left);
    assert!(press(&mut ui, named(KeyName::Escape)).handled);
    assert_eq!(ui.compare.menu, None);
    assert!(ui.compare.right.is_some(), "Escape only closes the menu");
}

// ---------------------------------------------------------------- another cluster

#[test]
fn the_other_cluster_is_read_only_when_the_user_asks() {
    let mut ui = ui_of(Some(place(Some(OTHER), "shop")));
    let asks = asked(Some(false));
    let center = shown_of(&asks, &ui.compare);
    let Some(Panel::Ask(question)) = &center.panel else {
        panic!("not a question: {:?}", center.panel);
    };
    assert_eq!(plain(&question.title), "Lire eks-francfort une fois ?");
    assert_eq!(question.server, "B7E1.gr7.eu-central-1.eks.example.com");
    assert!(plain(&joined(&question.access)).contains("Vous ne l'avez pas encore approuvé"));
    let known = shown_of(&asked(Some(true)), &ui.compare);
    let Some(Panel::Ask(question)) = known.panel else {
        panic!("not a question");
    };
    assert!(plain(&joined(&question.access)).contains("Vous l'avez déjà approuvé"));
    // Not looked up: the page says neither.
    let unknown = shown_of(&asked(None), &ui.compare);
    let Some(Panel::Ask(question)) = unknown.panel else {
        panic!("not a question");
    };
    assert_eq!(
        plain(&joined(&question.access)),
        "Le plugin aws sera lancé. Kubetaro n'en lance jamais un que vous n'avez pas approuvé."
    );
    // Before the host answered, what the kubeconfig says of it.
    let outcome = press_in(&mut ui, None, &KeyInput::char("j"));
    assert_eq!(sent(&outcome.effects), []);

    ui.compare.typed = Some("Not a name".to_string());
    assert_eq!(read(&mut ui), []);
    ui.compare.typed = Some(" shop-eu ".to_string());
    let outcome = press_in(&mut ui, Some(&asks), &named(KeyName::Enter));
    let namespace = "shop-eu".to_string();
    assert_eq!(sent(&outcome.effects), [CompareRequest::Read { namespace }]);
    assert_eq!(ui.compare.right, Some(place(Some(OTHER), "shop-eu")));

    let mut ui = ui_of(Some(place(Some(OTHER), "shop")));
    let outcome = press_in(&mut ui, Some(&asks), &named(KeyName::Escape));
    assert!(outcome.handled);
    assert_eq!(sent(&outcome.effects), []);
    assert_eq!(ui.compare.right, None);
}

/// The menu lists the namespaces of the open cluster only: the cluster chosen again brings the
/// question back, with its field, in place of what was read.
#[test]
fn the_cluster_that_was_read_asks_for_its_namespace_when_it_is_chosen_again() {
    let mut read_once = two_clusters();
    read_once.access = asked(Some(true)).access;
    let mut ui = ui_of(Some(read_once.right.clone()));
    assert!(shown_of(&read_once, &ui.compare).page.is_some());
    let again = |ui: &mut UiState| picked(ui, Side::Right, Pick::Context(OTHER.to_string()));

    again(&mut ui);
    assert_eq!(ui.compare.menu, None);
    let center = shown_of(&read_once, &ui.compare);
    let Some(Panel::Ask(question)) = &center.panel else {
        panic!("not a question: {:?}", center.panel);
    };
    assert_eq!(plain(&question.title), "Lire eks-francfort une fois ?");
    assert!(center.page.is_none(), "in place of the answer");
    assert_eq!(
        namespace_asked(&ui.compare),
        "shop",
        "the one that was read"
    );

    // Escape: the answer is there again, and nothing was sent.
    ui.compare.typed = Some("shop-e".to_string());
    let outcome = press_in(&mut ui, Some(&read_once), &named(KeyName::Escape));
    assert!(outcome.handled);
    assert_eq!(sent(&outcome.effects), []);
    assert_eq!(ui.compare.right, Some(read_once.right.clone()));
    assert_eq!(ui.compare.typed, None);
    assert!(shown_of(&read_once, &ui.compare).page.is_some());

    again(&mut ui);
    ui.compare.typed = Some("shop-eu".to_string());
    let outcome = press_in(&mut ui, Some(&read_once), &named(KeyName::Enter));
    let namespace = "shop-eu".to_string();
    assert_eq!(sent(&outcome.effects), [CompareRequest::Read { namespace }]);
    assert_eq!(ui.compare.right, Some(place(Some(OTHER), "shop-eu")));
    let mut second = two_clusters();
    second.right = place(Some(OTHER), "shop-eu");
    assert!(shown_of(&second, &ui.compare).page.is_some(), "its answer");

    // Another side was picked meanwhile: the question was about the other cluster.
    again(&mut ui);
    picked(
        &mut ui,
        Side::Right,
        Pick::Namespace("shop-staging".to_string()),
    );
    assert!(shown_of(&report(), &ui.compare).page.is_some());
}

/// Chosen again before it was read, or while it is read: there is nothing to come back to.
#[test]
fn a_cluster_chosen_again_before_its_answer_changes_nothing() {
    for state in [OtherCluster::Ask, OtherCluster::Reading] {
        let report = other(state);
        let mut ui = ui_of(Some(report.right.clone()));
        let before = shown_of(&report, &ui.compare);
        picked(&mut ui, Side::Right, Pick::Context(OTHER.to_string()));
        follow(&mut ui, Some(&report));
        assert_eq!(shown_of(&report, &ui.compare), before);
        assert!(shown_of(&two_clusters(), &ui.compare).page.is_some());
        // One Escape is enough.
        let outcome = press_in(&mut ui, Some(&asked(None)), &named(KeyName::Escape));
        assert!(outcome.handled);
        assert_eq!(ui.compare.right, None);
    }
}

#[test]
fn a_new_plugin_asks_on_the_page_only_and_once() {
    let waiting = other(OtherCluster::Approval(plugin()));
    let mut ui = ui_of(Some(waiting.right.clone()));
    follow(&mut ui, Some(&waiting));
    assert_eq!(approval(&ui), Some(&plugin()));
    ui.screen = Screen::Pods;
    assert_eq!(approval(&ui), None);
    ui.screen = Screen::Compare;
    let fingerprint = plugin().fingerprint;
    let effects = super::answer(&mut ui, true);
    assert_eq!(sent(&effects), [CompareRequest::Approve { fingerprint }]);
    let focus = Effect::Focus(FocusTarget::of_region(Region::Table));
    assert!(effects.contains(&focus), "the button goes away with it");
    // The same report again, before the host took the answer.
    follow(&mut ui, Some(&waiting));
    assert_eq!(approval(&ui), None);
    follow(&mut ui, Some(&other(OtherCluster::Reading)));
    // It asks again another time.
    follow(&mut ui, Some(&waiting));
    assert_eq!(approval(&ui), Some(&plugin()));
    let fingerprint = plugin().fingerprint;
    let effects = super::answer(&mut ui, false);
    assert_eq!(sent(&effects), [CompareRequest::Reject { fingerprint }]);
    // What was read before can still be there: no field takes the focus then.
    assert!(effects.contains(&focus));
    assert_eq!(answer_of(&mut ui, true), [], "nothing is asked");
}

fn answer_of(ui: &mut UiState, approve: bool) -> Vec<CompareRequest> {
    sent(&super::answer(ui, approve))
}

#[test]
fn each_state_of_the_other_cluster_has_its_panel() {
    let ui = CompareUi::default();
    let panel = |state: OtherCluster| shown_of(&other(state), &ui).panel;
    let busy = |state| match panel(state) {
        Some(Panel::Busy(banner)) => banner,
        other => panic!("not busy: {other:?}"),
    };
    let reading = busy(OtherCluster::Reading);
    assert_eq!(plain(&reading.title), "Lecture de shop sur eks-francfort…");
    let login = busy(OtherCluster::Connecting(ConnectionState::Interactive {
        plugin: "aws".to_string(),
        url: Some("https://device.example.com".to_string()),
        device_code: Some("WDJB-MJHT".to_string()),
        stderr_tail: Vec::new(),
    }));
    assert!(login.device_code.is_some());
    assert!(login.url.is_some());
    assert!(!busy(OtherCluster::Approval(plugin())).title.is_empty());

    let failure = kd_api::connection::ConnectionFailure {
        relogin_command: Some("aws sso login".to_string()),
        ..kd_api::connection::ConnectionFailure::new(
            kd_api::Code::AuthCredentialsExpired,
            Params::new(),
        )
    };
    let Some(Panel::Failed(banner)) = panel(OtherCluster::Failed(failure.clone())) else {
        panic!("not failed");
    };
    assert!(banner.command.is_some());

    // The last answer stays under a failure, and `r` tries the other cluster again.
    let mut failed = two_clusters();
    failed.other = Some(OtherCluster::Failed(failure));
    let center = shown_of(&failed, &ui);
    assert!(center.page.is_some());
    assert!(matches!(center.panel, Some(Panel::Failed(_))));
    let mut ui = ui_of(Some(failed.right.clone()));
    let outcome = press_in(&mut ui, Some(&failed), &KeyInput::char("r"));
    let namespace = "shop".to_string();
    assert_eq!(sent(&outcome.effects), [CompareRequest::Read { namespace }]);
}

#[test]
fn a_namespace_that_does_not_exist_is_said() {
    let ui = CompareUi::default();
    // It was read: its plugin is approved, and nothing will ask again.
    let mut gone = asked(Some(true));
    gone.other = Some(OtherCluster::Closed);
    gone.absent = vec![Side::Right];
    let Some(Panel::Ask(question)) = shown_of(&gone, &ui).panel else {
        panic!("another namespace can be tried");
    };
    let note = question.note.expect("a note");
    assert_eq!(plain(&note), "eks-francfort n'a pas de namespace shop.");
    assert!(plain(&joined(&question.access)).contains("Vous l'avez déjà approuvé"));

    let gone = CompareReport {
        absent: vec![Side::Left, Side::Right],
        answer: None,
        ..report()
    };
    let Some(Panel::Absent(names)) = shown_of(&gone, &ui).panel else {
        panic!("nothing was compared");
    };
    let names: Vec<String> = names.iter().map(|name| plain(name)).collect();
    assert_eq!(
        names,
        [
            "eks-paris n'a pas de namespace shop.",
            "eks-paris n'a pas de namespace shop-staging."
        ]
    );
}

#[test]
fn a_click_without_the_open_cluster_says_why_nothing_was_read() {
    let said = "eks-paris n'est pas connecté : rien n'a été lu. Réessayez quand il le sera.";
    let ui = CompareUi::default();
    let mut refused = asked(Some(true));
    refused.not_connected = true;
    let Some(Panel::Ask(question)) = shown_of(&refused, &ui).panel else {
        panic!("not a question");
    };
    assert_eq!(question.note.as_deref().map(plain).as_deref(), Some(said));
    // What was read before stays, with a way to try again.
    let mut refused = two_clusters();
    refused.not_connected = true;
    let center = shown_of(&refused, &ui);
    assert!(center.page.is_some());
    let Some(Panel::Failed(banner)) = center.panel else {
        panic!("nothing says it: {:?}", center.panel);
    };
    assert_eq!(plain(&banner.title), said);
}

// ---------------------------------------------------------------- the words

#[test]
fn the_sides_say_what_they_are_and_when_they_were_read() {
    let catalog = Catalog::french_utc();
    let contexts = contexts();
    let names = |report: Option<&CompareReport>, right: Option<&ComparedPlace>| {
        let world = World {
            contexts: &contexts,
            left: "shop",
            right,
            now: COMPARE_NOW,
        };
        side_names(&catalog, &world, report).map(|own| (own.big, plain(&own.small)))
    };
    let pair = |big: &str, small: &str| (big.to_string(), small.to_string());
    let one = report();
    assert_eq!(
        names(Some(&one), Some(&one.right)),
        [pair("shop", OPEN), pair("shop-staging", OPEN)]
    );
    let two = two_clusters();
    let read = pair(OTHER, "shop · lu à 14:06, connexion fermée");
    let open = pair(OPEN, "shop · le cluster ouvert");
    assert_eq!(names(Some(&two), Some(&two.right)), [open.clone(), read]);
    let asks = asked(Some(false));
    let before = pair(OTHER, "pas encore lu");
    assert_eq!(names(Some(&asks), Some(&asks.right)), [open, before]);
    let [_, choose] = names(None, None);
    assert_eq!(choose.0, "Choisir");
}

#[test]
fn a_row_shows_its_first_difference_and_counts_the_others() {
    let page = page_of(&report(), &CompareUi::default());
    assert_eq!(
        plain(&page.lede),
        "9 objets diffèrent et 4 n'existent que d'un côté. 23 sont pareils."
    );
    let rows = rows(&page);
    let told: Vec<(String, [String; 2])> = rows
        .iter()
        .map(|row| {
            let what = plain(&joined(&row.what));
            (
                format!("{} {} · {what}", row.name, row.kind),
                said(&row.cells),
            )
        })
        .collect();
    let row = |name: &str, left: &str, right: &str| {
        (name.to_string(), [left.to_string(), right.to_string()])
    };
    assert_eq!(
        told,
        [
            row(
                "api Deployment · Image et 8 autres",
                "…/shop/api:1.8.2",
                "…/shop/api:1.9.0-rc.1"
            ),
            row(
                "search Deployment · Image et 2 autres",
                "…/shop/search:4.2.0",
                "…/shop/search:4.3.1"
            ),
            row("worker Deployment · Réplicas et 1 autre", "4", "1"),
            row(
                "postgres StatefulSet · Taille du volume",
                "data 100Gi",
                "data 10Gi"
            ),
            row(
                "storefront Ingress · Hôtes",
                "shop.example.com",
                "staging.shop.example.com"
            ),
            row("api Service · Port", "http 80 → 8080", "http 80 → 8081"),
            row(
                "api-config ConfigMap · Clé et 2 autres",
                "valeur non affichée",
                "différente, non affichée"
            ),
            row(
                "shop-db ExternalSecret · Store",
                "ClusterSecretStore aws-main",
                "ClusterSecretStore aws-sandbox"
            ),
            row("redis Release Helm · Chart", "redis 19.1.0", "redis 19.6.2"),
        ]
    );
    assert_eq!(rows[1].tag.as_deref(), Some("search-staging à droite"));
    assert_eq!(rows[0].tag, None);
}

#[test]
fn an_unfolded_row_has_every_line_and_the_way_to_both_objects() {
    let mut ui = CompareUi::default();
    ui.unfolded.insert("Deployment/api".to_string());
    let page = page_of(&report(), &ui);
    let row = rows(&page)[0];
    let inside = row.inside.as_ref().expect("unfolded");
    assert_eq!(
        plain(&inside.counts),
        "9 lignes diffèrent, 41 sont pareilles"
    );
    let lines: Vec<(String, [String; 2])> = inside
        .lines
        .iter()
        .map(|line| (plain(&joined(&line.label)), said(&line.cells)))
        .collect();
    let line = |label: &str, left: &str, right: &str| {
        (label.to_string(), [left.to_string(), right.to_string()])
    };
    assert_eq!(
        lines[..2],
        [
            line(
                "Image api",
                "registry.example.com/shop/api:1.8.2",
                "registry.example.com/shop/api:1.9.0-rc.1"
            ),
            line("Réplicas HorizontalPodAutoscaler", "3 à 10", "1"),
        ]
    );
    assert_eq!(
        lines[5..],
        [
            line(
                "Variable LOG_LEVEL api",
                "valeur non affichée",
                "différente, non affichée"
            ),
            line(
                "Variable DATABASE_PASSWORD api",
                "Secret shop-db · password",
                "Secret shop-db-rw · password"
            ),
            line("Variable CHECKOUT_V2 api", "absente", "présente"),
            line("readinessProbe.periodSeconds api", "10", "30"),
        ]
    );
    let Door::Open(_, open, key) = &inside.doors[1] else {
        panic!("both are in the open cluster");
    };
    assert_eq!(open, "Ouvrir dans shop-staging");
    assert_eq!(key.namespace.as_deref(), Some("shop-staging"));

    // The other cluster is not open: its objects are not either.
    let page = page_of(&two_clusters(), &ui);
    let inside = rows(&page)[0].inside.as_ref().expect("unfolded");
    assert!(matches!(&inside.doors[0], Door::Open(_, open, _) if open == "Ouvrir dans eks-paris"));
    assert!(
        matches!(&inside.doors[1], Door::Closed(text) if plain(text) == "eks-francfort n'est pas ouvert")
    );
    let ways: Vec<bool> = page
        .lines
        .iter()
        .filter_map(|line| match line {
            Line::Lone(own) => Some(own.enter == Enter::Nothing),
            _ => None,
        })
        .collect();
    assert_eq!(ways, [false, true, true, false]);
}

#[test]
fn a_hidden_group_leaves_the_rows_and_is_counted() {
    let ui = hiding(&[CompareGroup::Replicas, CompareGroup::Resources]);
    let page = page_of(&report(), &ui);
    let own = rows(&page);
    assert_eq!(own.len(), 8, "the worker differs by them only");
    assert_eq!(plain(&joined(&own[0].what)), "Image et 4 autres");
    assert_eq!(plain(&joined(&own[1].what)), "Image");
    let own = folds(&page);
    assert_eq!(
        plain(&own[0].title),
        "1 objet ne diffère que par ce qui est masqué"
    );
    assert_eq!(plain(&own[0].about), "worker · Réplicas, CPU et mémoire");
    assert_eq!(plain(&own[1].title), "23 objets pareils");
    // The count of the page and the ones of the groups stay those of the two sides.
    assert!(page.lede.starts_with('9'));
    assert!(page.groups.contains(&(CompareGroup::Replicas, 3)));
    assert_eq!(page.lines[0], Line::Section("Diffèrent".to_string(), 8));

    let mut ui = compare_ui();
    let effects = toggle_group(&mut ui, CompareGroup::Volumes);
    assert_eq!(
        effects,
        [Effect::SaveCompareHidden([CompareGroup::Volumes].into())]
    );
    assert_eq!(ui.compare.for_new_context().hidden.len(), 1, "it is kept");
    toggle_group(&mut ui, CompareGroup::Volumes);
    assert!(ui.compare.hidden.is_empty());
}

#[test]
fn an_object_with_unlisted_lines_never_leaves_with_a_group() {
    let mut own = report();
    let answer = own.answer.as_mut().expect("an answer");
    answer.differ.truncate(1);
    answer.differ[0].lines.truncate(1);
    answer.differ[0].more = 12;
    answer.differ_total = 1;
    let page = page_of(&own, &hiding(&[CompareGroup::Versions]));
    let rows = rows(&page);
    assert_eq!(rows.len(), 1);
    assert_eq!(plain(&joined(&rows[0].what)), "et 12 autres");
    let copy = copy_of(&own, &CompareUi::default(), &Catalog::french_utc());
    assert!(copy.contains("12 de plus non listées"), "{copy}");
}

#[test]
fn what_is_neither_the_same_nor_different_is_said() {
    let mut own = report();
    own.answer = Some(Comparison {
        unknown: vec!["api".to_string(), "web".to_string()],
        unknown_total: 2,
        aside: vec![
            SetAside {
                side: Side::Left,
                total: 3,
            },
            SetAside {
                side: Side::Right,
                total: 1,
            },
        ],
        ..Comparison::default()
    });
    let page = page_of(&own, &CompareUi::default());
    assert_eq!(plain(&page.lede), "0 objet diffère.");
    let said: Vec<String> = page
        .gaps
        .iter()
        .map(|gap| plain(&format!("{} {}", gap.what, gap.why)))
        .collect();
    assert_eq!(
        said,
        [
            "Releases Helm dont un chart n'est pas connu : api, web. Au moins d'un côté, les \
             objets lus ne suffisent pas à le connaître : la page ne peut pas dire si elles sont \
             pareilles.",
            "Autres versions de ConfigMaps et de Secrets faites par Kustomize, que rien de ce qui \
             est lu n'utilise, non comparées. shop : 3, shop-staging : 1."
        ]
    );
    let copy = copy_of(&own, &CompareUi::default(), &Catalog::french_utc());
    assert!(copy.contains("shop-staging : 1."), "{copy}");
    assert!(copy.contains("api, web"), "{copy}");
}

#[test]
fn what_was_not_read_is_said_once_for_each_reason() {
    let mut own = two_clusters();
    let answer = own.answer.as_mut().expect("an answer");
    let mut late = refused(ComparedKind::CronJob, "cronjobs.batch");
    (late.why, late.command, late.user) = (GapWhy::Timeout, None, None);
    answer.gaps = vec![
        refused(ComparedKind::Ingress, "ingresses.networking.k8s.io"),
        refused(ComparedKind::Secret, "secrets"),
        refused(ComparedKind::Release, "secrets"),
        late,
        CompareGap {
            read: ComparedRead::Autoscalers,
            ..refused(
                ComparedKind::Deployment,
                "horizontalpodautoscalers.autoscaling",
            )
        },
    ];
    let page = page_of(&own, &CompareUi::default());
    let gaps: Vec<(String, usize)> = page
        .gaps
        .iter()
        .map(|gap| {
            (
                plain(&format!("{} {}", gap.what, gap.why)),
                gap.commands.len(),
            )
        })
        .collect();
    let refusal = "eks-francfort : jean@example.com n'a pas le droit de les lister.";
    assert_eq!(
        gaps,
        [
            (
                format!("Ingresses, Secrets, Releases Helm, non comparés. {refusal}"),
                2
            ),
            (
                "CronJobs, non comparés. eks-francfort : la réponse n'est pas arrivée à temps."
                    .to_string(),
                0
            ),
            (
                format!(
                    "HorizontalPodAutoscalers, non lus : un nombre de réplicas est peut-être \
                     celui qu'ils ont choisi. {refusal}"
                ),
                1
            ),
        ]
    );
    // Two names of Secrets are shown as a difference, and may be one Secret.
    let secrets = CompareGap {
        unchecked: true,
        ..refused(ComparedKind::Secret, "secrets")
    };
    let ingresses = refused(ComparedKind::Ingress, "ingresses.networking.k8s.io");
    own.answer.as_mut().expect("an answer").gaps = vec![ingresses, secrets];
    let page = page_of(&own, &CompareUi::default());
    assert_eq!(
        plain(&page.gaps[0].why),
        format!(
            "{refusal} Les noms qui y renvoient n'ont pas pu être vérifiés : deux noms \
             différents sont peut-être un même objet."
        )
    );
}

#[test]
fn an_image_shows_what_differs_of_it() {
    let own = |left: &str, right: &str, whole: bool| {
        let parts = image_parts(left, right, whole);
        let strong: Vec<&str> = parts
            .iter()
            .filter(|part| part.tone == Tone::Strong)
            .map(|part| part.text.as_str())
            .collect();
        (joined(&parts), strong.concat())
    };
    let told = |text: &str, strong: &str| (text.to_string(), strong.to_string());
    assert_eq!(
        own("r.io:5000/shop/api:1", "r.io:5000/shop/api:2", false),
        told("…/shop/api:1", "1")
    );
    assert_eq!(
        own("r.io:5000/shop/api:1", "r.io:5000/shop/api:2", true),
        told("r.io:5000/shop/api:1", "1")
    );
    // Another registry, the same version: the place stands out, whole.
    assert_eq!(
        own("eu.r.io/shop/api:1", "us.r.io/shop/api:1", false),
        told("eu.r.io/shop/api:1", "eu.r.io/shop/api")
    );
    assert_eq!(own("redis", "redis:7", false), told("redis", ""));
    let digest = format!("shop/api@sha256:{}", "ab".repeat(32));
    assert_eq!(
        own(&digest, "shop/api:1", false),
        told("shop/api@sha256:abababababab…", "@sha256:abababababab…")
    );
    // The same content in two registries: only the place differs.
    let digest = format!("@sha256:{}", "ab".repeat(32));
    let moved = |whole: bool| {
        let (eu, us) = (
            format!("eu.r.io/api{digest}"),
            format!("us.r.io/api{digest}"),
        );
        own(&eu, &us, whole).1
    };
    assert_eq!([moved(false), moved(true)], ["eu.r.io/api"; 2]);
}

#[test]
fn nothing_differs_and_nothing_at_all_are_not_said_alike() {
    let mut own = report();
    let answer = own.answer.as_mut().expect("an answer");
    answer.differ.clear();
    answer.differ_total = 0;
    answer.lone.clear();
    answer.lone_total = 0;
    let page = page_of(&own, &CompareUi::default());
    assert_eq!(plain(&page.lede), "23 objets lus, pareils des deux côtés.");
    assert_eq!(page.lines.len(), 1);
    own.answer = Some(Comparison::default());
    let page = page_of(&own, &CompareUi::default());
    assert!(plain(&page.lede).starts_with("Rien à comparer"));
    assert!(page.lines.is_empty());
    // Nobody knows what a side that was refused has.
    let gaps = vec![refused(ComparedKind::Deployment, "deployments.apps")];
    own.answer = Some(Comparison {
        gaps,
        ..Comparison::default()
    });
    let page = page_of(&own, &CompareUi::default());
    assert_eq!(plain(&page.lede), "Rien n'a été comparé.");
}

// ---------------------------------------------------------------- in Markdown

fn copy_of(report: &CompareReport, ui: &CompareUi, catalog: &Catalog) -> String {
    let contexts = contexts();
    let world = World {
        contexts: &contexts,
        left: &report.left,
        right: Some(&report.right),
        now: COMPARE_NOW,
    };
    plain(&markdown(catalog, &world, Some(report), ui).expect("a copy"))
}

#[test]
fn the_copy_has_every_line_and_names_the_hidden_groups() {
    let catalog = Catalog::french_utc();
    let copy = copy_of(&report(), &CompareUi::default(), &catalog);
    for part in [
        "# Comparer\n",
        "shop (eks-paris) à côté de shop-staging (eks-paris)",
        "Lu le ",
        "**9 objets diffèrent et 4 n'existent que d'un côté. 23 sont pareils.**",
        "## Diffèrent\n\n### api (Deployment)\n\n| Ce qui diffère | shop | shop-staging |\n| --- |",
        "| Variable DATABASE\\_PASSWORD api | Secret shop-db · password | Secret shop-db-rw",
        "### search (Deployment, search-staging à droite)",
        "## D'un seul côté\n\n- nightly-report (CronJob) · shop\n- mailhog (Deployment) · shop-staging",
        "\n\n**23 objets pareils** 6 Deployments, 5 Services, 7 ConfigMaps, 5 Secrets",
        "## Ce que la page ne dit pas\n\n- Les Secrets",
    ] {
        assert!(copy.contains(part), "{part:?} is not in\n{copy}");
    }
    assert!(!copy.contains("Laissé hors"));

    let ui = hiding(&[CompareGroup::Versions, CompareGroup::Configuration]);
    let copy = copy_of(&report(), &ui, &catalog);
    assert!(copy.contains("Laissé hors de cette copie : Versions, Configuration."));
    assert!(!copy.contains("DATABASE"));
    assert!(!copy.contains("1.9.0-rc.1"));

    let copy = copy_of(&two_clusters(), &CompareUi::default(), &catalog);
    assert!(copy.contains("shop (eks-paris) à côté de shop (eks-francfort)"));
    assert!(copy.contains("`kubectl auth can-i list ingresses.networking.k8s.io -n shop"));
}

/// "Lu le" is the day of an answer: when nothing could be read, the page was only tried.
#[test]
fn the_copy_of_a_page_that_read_nothing_says_when_it_was_tried() {
    let mut own = report();
    own.answer = Some(Comparison {
        nothing_read: true,
        ..Comparison::default()
    });
    for (locale, tried) in [
        (Locale::Fr, "Essayé le "),
        (Locale::En, "Tried on "),
        (Locale::Es, "Intentado el "),
        (Locale::De, "Versucht am "),
        (Locale::Pt, "Tentado em "),
    ] {
        let catalog = Catalog::french_utc().with_locale(locale);
        let copy = copy_of(&own, &CompareUi::default(), &catalog);
        assert!(copy.contains(tried), "{copy}");
    }
}

#[test]
fn a_name_of_a_cluster_cannot_write_the_copy() {
    let mut own = report();
    let answer = own.answer.as_mut().expect("an answer");
    answer.differ[0].lines = vec![line(
        ComparedField::Variable,
        "A|B\n# title",
        "",
        text("<b>|[x](http://example.com)"),
        ComparedValue::Absent,
    )];
    let copy = copy_of(&own, &CompareUi::default(), &Catalog::french_utc());
    assert!(!copy.contains("\n# title"), "{copy}");
    assert!(!copy.contains("[x]("), "{copy}");
    let row = copy
        .lines()
        .find(|line| line.contains("Variable A"))
        .expect("its row");
    let bars = row.matches('|').count() - row.matches("\\|").count();
    assert_eq!(bars, 4, "{row}");
}

#[test]
fn a_page_without_an_answer_is_not_copied() {
    let contexts = contexts();
    let asks = asked(Some(true));
    let world = World {
        contexts: &contexts,
        left: "shop",
        right: Some(&asks.right),
        now: COMPARE_NOW,
    };
    let ui = CompareUi::default();
    let catalog = Catalog::french_utc().with_locale(Locale::En);
    assert_eq!(markdown(&catalog, &world, Some(&asks), &ui), None);
    assert_eq!(markdown(&catalog, &world, None, &ui), None);
}

// ---------------------------------------------------------------- the keys

#[test]
fn the_keys_walk_the_rows_and_open_the_object_of_a_side() {
    let mut ui = compare_ui();
    press(&mut ui, named(KeyName::ArrowRight));
    assert!(ui.compare.unfolded.contains("Deployment/api"));
    let outcome = press(&mut ui, KeyInput::char("j"));
    let left = "Deployment/api/left".to_string();
    assert_eq!(outcome.effects, [Effect::RevealIssue(left.clone())]);
    press(&mut ui, KeyInput::char("j"));
    assert_eq!(ui.compare.selected.as_deref(), Some("Deployment/api/right"));
    // ← folds the row they are in.
    press(&mut ui, named(KeyName::ArrowLeft));
    assert_eq!(ui.compare.selected.as_deref(), Some("Deployment/api"));
    assert!(ui.compare.unfolded.is_empty());

    press(&mut ui, named(KeyName::Enter));
    ui.compare.selected = Some(left);
    press(&mut ui, named(KeyName::Enter));
    let open = ui.detail.as_ref().expect("the object");
    assert_eq!(open.key.name, "api");
    assert_eq!(open.key.namespace.as_deref(), Some("shop"));
}

#[test]
fn the_keys_choose_a_side_read_again_and_copy() {
    let mut ui = compare_ui();
    press(&mut ui, KeyInput::char("2"));
    assert_eq!(
        ui.compare.menu.as_ref().map(|menu| menu.side),
        Some(Side::Right)
    );
    close_menu(&mut ui);
    press(&mut ui, KeyInput::char("1"));
    assert_eq!(
        ui.compare.menu.as_ref().map(|menu| menu.side),
        Some(Side::Left)
    );
    close_menu(&mut ui);
    let outcome = press(&mut ui, KeyInput::char("r"));
    assert_eq!(sent(&outcome.effects), [CompareRequest::Refresh]);
    let outcome = press(&mut ui, KeyInput::char("y"));
    assert_eq!(outcome.effects, [Effect::CopyCompare]);
    let mut ui = ui_of(None);
    assert_eq!(press_in(&mut ui, None, &KeyInput::char("y")).effects, []);
}

#[test]
fn the_unlisted_objects_are_counted() {
    let mut own = report();
    let mut long = answer("shop-staging");
    long.differ_total = 1_200;
    long.lone_total = 5;
    own.answer = Some(long);
    let page = page_of(&own, &CompareUi::default());
    let more: Vec<String> = page
        .lines
        .iter()
        .filter_map(|line| match line {
            Line::More(text) => Some(plain(text)),
            _ => None,
        })
        .collect();
    assert_eq!(
        more,
        [
            "1 191 objets de plus ne sont pas listés.",
            "1 objet de plus n'est pas listé."
        ]
    );
}
