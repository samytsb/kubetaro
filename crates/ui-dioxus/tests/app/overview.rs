//! Headless renders of the Overview (dioxus-ssr) over the Nodes and the Pods of a fixture
//! ([`kd_ui_dioxus::fixture::fleet`]) with the history that goes with it: the headline, the
//! lead chart and its lanes, the problems, the second row, what is marked and what follows
//! it, and each state of the page (O1, O3 and O5 of `docs/behaviour.md`): calm, no Node, a
//! refusal with its check, an account that sees a part or nothing, a start without the
//! cluster, the first minutes, a moment of the past.
//!
//! With `KD_DIOXUS_DUMP_DIR` each page is written for a browser.

use std::sync::Arc;

use dioxus::prelude::*;
use kd_api::connection::IdentityStatus;
use kd_api::fleet::{FleetSnapshot, NodeSource, NodesUnread, PodCoverage, PodTrouble};
use kd_api::issues::{Issue, IssueList, IssueReason, IssueSource};
use kd_api::overview::{NodeCounts, OverviewBucket, OverviewSummary, PodCounts, Reading};
use kd_api::resources::{KindCategory, KindList, ResourceId, ResourceKind, argo, cert_manager};
use kd_api::{Code, Freshness, Kind, OverviewRange};
use kd_catalog::{Catalog, Locale};
use kd_tokens::room::Light;
use kd_ui_dioxus::fixture::{self, fleet};
use kd_ui_dioxus::frame::SidebarFold;
use kd_ui_dioxus::overview::Stop;
use kd_ui_dioxus::overview::marks::Mark;
use kd_ui_dioxus::page::APP_CSS;
use kd_ui_dioxus::source::{Fixture, Source};
use kd_ui_dioxus::state::{Region, Screen, UiState, WindowSize};
use kd_ui_dioxus::ui::{App, AppContext};

/// No-break space, as the catalog writes it in numbers and before `:`.
const NBSP: char = '\u{a0}';

/// One minute, in milliseconds.
const MINUTE: i64 = 60_000;

/// The smallest window of the app.
const SMALL: WindowSize = WindowSize {
    width: 1100.0,
    height: 700.0,
};

/// A kind of the generic browser.
fn kind(group: &str, plural: &str, name: &str, category: KindCategory) -> ResourceKind {
    let id = ResourceId::of(group, plural);
    ResourceKind {
        id,
        kind: Kind::Resource(id),
        name: name.to_string(),
        group: group.to_string(),
        version: "v1".to_string(),
        plural: plural.to_string(),
        namespaced: plural != "nodes",
        can_list: true,
        can_watch: true,
        category,
        dedicated_page: false,
    }
}

/// The screen 2 fixture with `fleet`, its issues and its history of `range`.
fn page_of(fleet: FleetSnapshot, issues: Vec<Issue>, range: OverviewRange) -> Fixture {
    let mut fixture = fixture::screen_two();
    fleet::furnish(&mut fixture, fleet, fleet::explained(issues));
    fleet::remember(&mut fixture, range);
    fixture.kinds = Arc::new(KindList {
        kinds: vec![
            kind("", "nodes", "Node", KindCategory::Cluster),
            kind("apps", "deployments", "Deployment", KindCategory::Workloads),
            kind("", "services", "Service", KindCategory::Network),
            kind(
                "",
                "persistentvolumeclaims",
                "PersistentVolumeClaim",
                KindCategory::Storage,
            ),
        ],
        discovered_at: Some(fixture::NOW),
        ..KindList::default()
    });
    fixture
}

/// A cluster of `nodes` Nodes where Pods fail, over a day.
fn broken(nodes: usize) -> Fixture {
    let (fleet, issues) = fleet::with_issues(nodes);
    page_of(fleet, issues, OverviewRange::Day)
}

/// The Overview as the app opens it.
fn overview_ui() -> UiState {
    UiState {
        screen: Screen::Overview,
        sidebar_cursor: Screen::Overview.into(),
        window: WindowSize {
            width: 1440.0,
            height: 900.0,
        },
        ..UiState::default()
    }
}

/// The Overview with `mark` pinned.
fn pinned(mark: Mark) -> UiState {
    let mut ui = overview_ui();
    ui.marks.pin = mark;
    ui
}

fn render_source(source: &Source, ui: UiState, catalog: Catalog) -> String {
    let context = AppContext {
        source: source.clone(),
        catalog,
        preferences: None,
        initial: ui,
        downloads: None,
    };
    let mut dom = VirtualDom::new(App).with_root_context(context);
    dom.rebuild_in_place();
    let html = dioxus_ssr::render(&dom);
    // The clock draws the page again every second: Dioxus compares the two drawings, and
    // refuses a list where some elements have a key and others none.
    dom.mark_all_dirty();
    dom.render_immediate_to_vec();
    assert_eq!(dioxus_ssr::render(&dom), html, "the same page, drawn again");
    html
}

/// Renders the page and writes it as `name` for a browser. No page has a script or the key
/// of a text.
fn render(name: &str, fixture: Fixture, ui: UiState) -> String {
    render_in(name, fixture, ui, Catalog::french_utc())
}

/// [`render`] in the language of `catalog`.
fn render_in(name: &str, fixture: Fixture, ui: UiState, catalog: Catalog) -> String {
    let source = Source::fixture(fixture);
    let window = ui.window;
    let html = render_source(&source, ui, catalog.clone());
    fleet::dump_page_at(name, &html, &catalog, window);
    assert!(!html.contains("<script"), "{name}");
    for raw in [">overview.", "\"overview.", ">room.", "\"room."] {
        assert!(!html.contains(raw), "{name}: a raw key");
    }
    html
}

fn count(html: &str, needle: &str) -> usize {
    html.matches(needle).count()
}

/// What `html` holds between `from` and `to`.
fn between<'h>(html: &'h str, from: &str, to: &str) -> &'h str {
    let after = html.split_once(from).map(|(_, after)| after);
    let part = after.and_then(|after| after.split_once(to));
    part.map(|(part, _)| part)
        .unwrap_or_else(|| panic!("{from} … {to} missing"))
}

/// The text of `html` without its elements.
fn text_of(html: &str) -> String {
    let mut text = String::new();
    let mut inside = false;
    for letter in html.chars() {
        match letter {
            '<' => inside = true,
            '>' => inside = false,
            _ if !inside => text.push(letter),
            _ => {}
        }
    }
    text.replace("&#39;", "'").replace("&amp;", "&")
}

/// The layer of the picture of the header, whole: nothing of the cluster is in it, and
/// nothing of ours is where the script puts its canvas (O8, O10).
fn header_layer(shown: bool) -> String {
    format!(
        "<div id=\"header-fx\" class=\"header-fx\" aria-hidden=\"true\" data-shown=\"{shown}\"></div>"
    )
}

/// The Overview, in every state its Nodes have, has the same layer under it.
#[test]
fn the_header_of_every_state_has_its_layer_and_nothing_of_the_cluster_in_it() {
    let states = [
        ("nodes-1", fleet::with_issues(1)),
        ("nodes-6", fleet::with_issues(6)),
        ("nodes-40", fleet::with_issues(40)),
        ("nodes-500", fleet::with_issues(500)),
        ("nodes-calm", (fleet::calm(40), Vec::new())),
        ("nodes-refused", (fleet::refused(40), Vec::new())),
        ("nodes-partial", (fleet::partial(40), Vec::new())),
        ("nodes-offline", (fleet::offline(40), Vec::new())),
        ("nodes-empty", (fleet::empty(), Vec::new())),
    ];
    for (name, (snapshot, issues)) in states {
        let html = render(
            name,
            page_of(snapshot, issues, OverviewRange::Day),
            overview_ui(),
        );
        // Before the panel: everything of the page is painted over it.
        let before = between(&html, "class=\"app", "<aside class=\"side");
        assert_eq!(count(before, &header_layer(true)), 1, "{name}");
        assert_eq!(count(&html, "header-fx\""), 2, "{name}: one layer");
    }
}

/// On another screen, under the context picker and before a first context, the same layer
/// is there and says that it is not shown.
#[test]
fn the_picture_of_the_header_is_shown_on_the_overview_only() {
    let mut pods = overview_ui();
    pods.show_screen(Screen::Pods);
    let mut picker = overview_ui();
    picker.picker.open = true;
    let launch = fixture::welcome();
    for (name, fixture, ui) in [
        ("header-pods", broken(6), pods),
        ("header-picker", broken(6), picker),
        ("header-no-context", launch, overview_ui()),
    ] {
        let html = render(name, fixture, ui);
        assert_eq!(count(&html, &header_layer(false)), 1, "{name}");
        assert!(!html.contains("class=\"main over\""), "{name}");
    }
}

/// The page of the approved picture: the headline in the header, then on the slab the lead
/// chart with its lanes, the problems, the cabinets, the namespaces, the free room and the
/// last line.
#[test]
fn the_overview_follows_the_approved_picture() {
    let html = render("day", broken(500), overview_ui());
    let order = [
        "<div class=\"main over\"",
        "class=\"mainbar on-air\"",
        "class=\"over-page\"",
        "class=\"hero-since",
        "class=\"hero-title",
        "class=\"hero-cause",
        "hero-btn f-control first",
        "class=\"deck on-slab\"",
        "id=\"stop-lead\"",
        "class=\"deck-range",
        "class=\"lead-svg\"",
        "class=\"fibre\"",
        "class=\"lead-number",
        "class=\"lead-legend\"",
        "class=\"lead-lane",
        "class=\"lead-disc first\"",
        "id=\"stop-problems\"",
        "class=\"pb-n first\"",
        "id=\"stop-cabinets\"",
        "id=\"stop-names\"",
        "id=\"stop-free\"",
        "id=\"stop-last\"",
    ];
    let mut last = 0;
    for part in order {
        let at = html[last..]
            .find(part)
            .unwrap_or_else(|| panic!("{part} missing or out of order"));
        last += at;
    }
    let text = text_of(&html);
    for words in [
        "Depuis 06:29",
        "checkout-api redémarre en boucle",
        "5 problèmes",
        "CrashLoopBackOff",
        "498 Nodes prêts sur 500",
        "1 NotReady",
        "1 SchedulingDisabled",
        "ESO ne peut plus lire le provider",
        "Place libre",
        "demandé",
        "231 Services",
    ] {
        assert!(text.contains(words), "{words} missing");
    }
    // Four lanes, five numbered causes, and one element for the pointer over all the cells.
    assert_eq!(count(&html, "class=\"lead-lane f-micro\""), 4);
    assert_eq!(count(&html, "class=\"lead-disc"), 5);
    assert_eq!(count(&html, "class=\"cabs-glass\""), 1);
    assert_eq!(count(&html, "class=\"meter f-secondary\""), 3);
    // The cabinets and the lead chart show the same second: the number of the headline button,
    // of the chart and of the zones is one.
    let failing = fleet::snapshot(500).counts.failing();
    assert!(text.contains(&format!("{failing} Pods en échec")));
    let zones = between(&html, "id=\"stop-cabinets\"", "id=\"stop-names\"");
    for zone in &fleet::snapshot(500).zones {
        assert!(zones.contains(&format!("{} Pods en échec", zone.failing)));
    }
    // The app has no measure of what is used: it never says it.
    assert!(!text.contains("utilisé"));
    // The old page is gone.
    assert!(!html.contains("ov-health") && !html.contains("kc-ring"));
}

/// The windows of the design: each has the whole page, and nothing scrolls in any of them.
#[test]
fn each_window_has_its_page() {
    use SidebarFold::{Auto, Open};
    for (name, width, height, fold, small, tall) in [
        ("small", 1100.0, 700.0, Auto, true, 512),
        ("small-open", 1100.0, 700.0, Open, true, 512),
        ("middle", 1280.0, 800.0, Auto, false, 570),
        ("usual", 1440.0, 900.0, Auto, false, 670),
        ("large", 1920.0, 1080.0, Auto, false, 850),
        ("largest", 2560.0, 1440.0, Auto, false, 1210),
    ] {
        let mut ui = overview_ui();
        ui.window = WindowSize { width, height };
        ui.fold = fold;
        let html = render(name, broken(40), ui);
        assert!(
            html.contains(&format!(
                "class=\"deck on-slab\" style=\"height:{tall}px;\""
            )),
            "{name}"
        );
        assert_eq!(count(&html, "class=\"lead-lane f-micro"), 4, "{name}");
        assert_eq!(count(&html, "class=\"pb\""), 5, "{name}");
        for stop in Stop::ALL {
            let id = format!("id=\"{}\"", stop.id());
            assert_eq!(count(&html, &id), 1, "{name}: {id}");
        }
        let app = between(&html, "class=\"app", "\"");
        assert_eq!(app.contains(" sm"), small, "{name}: {app}");
        assert!(!app.contains(" big"), "{name}: {app}");
    }
}

/// More Nodes than have a place: a sentence says so in the place of the cabinets, and the
/// rest of the page stays where it is.
#[test]
fn too_many_nodes_leave_the_other_charts_in_their_places() {
    let html = render("nodes-620", broken(620), overview_ui());
    assert!(!html.contains("id=\"stop-cabinets\""));
    let note = between(&html, "class=\"deck-notes\"", "</section>");
    assert!(text_of(note).contains("500"), "{note}");
    let few = render("nodes-forty", broken(40), overview_ui());
    for stop in ["stop-lead", "stop-problems", "stop-names", "stop-free"] {
        let place = |html: &str| {
            let part = between(html, &format!("id=\"{stop}\""), ">").to_string();
            between(&part, "style=\"", "\"").to_string()
        };
        assert_eq!(place(&html), place(&few), "{stop}");
    }
}

/// A banner takes its height from the headline: the charts do not move.
#[test]
fn a_banner_does_not_move_the_charts() {
    for (name, width, height, tall) in [
        ("banner", 1440.0, 900.0, 670),
        ("banner-small", 1100.0, 700.0, 512),
    ] {
        let mut fixture = broken(40);
        fixture.status.connection.identity = IdentityStatus::Different {
            user: "bob".to_string(),
            groups: Vec::new(),
        };
        let mut ui = overview_ui();
        ui.window = WindowSize { width, height };
        let html = render(name, fixture, ui);
        assert_eq!(count(&html, "<section class=\"banner"), 1);
        let deck = format!("class=\"deck on-slab\" style=\"height:{tall}px;\"");
        assert!(html.contains(&deck), "{name}");
    }
}

/// The slab scrolls when a sentence or a check has no place in it, and only then.
#[test]
fn the_slab_scrolls_for_a_check_that_does_not_fit_and_not_otherwise() {
    let mut small = overview_ui();
    small.window = SMALL;
    let mut fixture = broken(40);
    if let Some(summary) = fixture.data.overview_summary.as_mut() {
        summary.kinds.services = Reading::Forbidden {
            at: fixture::NOW - MINUTE,
        };
    }
    let html = render("small-refused", fixture, small.clone());
    assert!(html.contains("class=\"deck on-slab tall\""));
    let html = render("small-forty", broken(40), small);
    assert!(html.contains("class=\"deck on-slab\""));
}

/// The open issues beside the chart: the numbers of its discs, what each opens, and the
/// whole text of what may be cut.
#[test]
fn the_problems_have_the_numbers_of_the_chart() {
    let html = render("problems", broken(40), overview_ui());
    let list = between(&html, "id=\"stop-problems\"", "</section>");
    let rows: Vec<&str> = list.split("<li ").skip(1).collect();
    assert_eq!(rows.len(), 5);
    for (index, row) in rows.iter().enumerate() {
        let rank = format!(">{}</span>", index + 1);
        assert!(row.contains(&rank), "{row}");
        assert!(row.contains("depuis") && row.contains(&format!("{NBSP}min</b>")));
    }
    assert!(rows[0].contains(
        "title=\"1. checkout-api redémarre en boucle, ns-storefront/checkout-api, depuis 06:29,"
    ));
    assert!(!list.contains("pb-all"), "all of them have a row");

    // Forty, of which the host sent thirty.
    let (fleet, mut issues) = fleet::with_issues(40);
    for number in issues.len()..30 {
        let reason = IssueReason::CrashLoopBackOff;
        issues.push(fleet::issue(
            reason,
            "Deployment",
            "ns-edge",
            &format!("edge-{number}"),
        ));
    }
    issues[1].since = None;
    let mut fixture = page_of(fleet, issues, OverviewRange::Day);
    if let Some(list) = fixture.data.issues.as_mut() {
        list.more_open = 10;
    }
    let html = render("forty-problems", fixture, overview_ui());
    let list = between(&html, "id=\"stop-problems\"", "</section>");
    assert_eq!(count(list, "<li "), 5);
    assert!(text_of(list).contains("40 problèmes"));
    assert!(text_of(list).contains("Voir les 40 problèmes"));
    // Nobody knows since when: the row says nothing of it.
    assert_eq!(count(list, "class=\"pb-s\""), 4);

    // Pods fail and no issue names them: "0 problème" would sound wrong beside them.
    let failing = page_of(fleet::snapshot(40), Vec::new(), OverviewRange::Day);
    let html = render("no-issue", failing, overview_ui());
    let list = text_of(between(&html, "id=\"stop-problems\"", "</section>"));
    assert!(
        list.contains("Problèmes") && !list.contains("0 problème"),
        "{list}"
    );
    assert!(
        list.contains("aucun problème n'en nomme encore la cause"),
        "{list}"
    );
}

/// A long name gives way in its middle: what is wrong with the object and the end of its name
/// stay in sight.
#[test]
fn a_problem_with_a_long_name_says_what_is_wrong() {
    let row = |name: &str, window: WindowSize| {
        let reason = IssueReason::ContainerFailed;
        let mut issue = fleet::issue(reason, "Pod", "kd-win-rollouts", name);
        issue.cause.state = Some("Error".to_string());
        let fixture = page_of(fleet::snapshot(40), vec![issue], OverviewRange::Day);
        let mut ui = overview_ui();
        ui.window = window;
        let html = render("long-problem", fixture, ui);
        let row = between(&html, "id=\"stop-problems\"", "</section>");
        between(row, "<li ", "</li>").to_string()
    };
    let wrong = format!(" est en échec{NBSP}: Error");
    let long = "d783ec0c-d27c-45f4-803a-47d5fd158acf.answers.1";
    let (mut titles, mut objects) = (Vec::new(), Vec::new());
    for window in [
        WIDE,
        overview_ui().window,
        WindowSize {
            width: 1280.0,
            height: 800.0,
        },
        SMALL,
    ] {
        let row = row(long, window);
        let title = between(&row, "class=\"pb-t\">", "<");
        assert!(title.ends_with(&format!("wers.1{wrong}")), "{title}");
        let object = between(&row, "class=\"pb-o\">", "<");
        assert!(object.ends_with("wers.1"), "{object}");
        // The whole of both for the pointer and a screen reader.
        let say = format!("1. {long}{wrong}, kd-win-rollouts/{long}, depuis ");
        for name in ["title", "aria-label"] {
            assert!(row.contains(&format!("{name}=\"{say}")), "{row}");
        }
        titles.push(title.contains('…'));
        objects.push(object.contains('…'));
    }
    assert!(titles[1..].iter().all(|cut| *cut), "{titles:?}");
    assert!(objects[1..].iter().all(|cut| *cut), "{objects:?}");

    let row = row("api-0", overview_ui().window);
    assert!(
        row.contains(&format!("class=\"pb-t\">api-0{wrong}<")),
        "{row}"
    );
    assert!(
        row.contains("class=\"pb-o\">kd-win-rollouts/api-0<"),
        "{row}"
    );
}

/// The state is whole: the name gives way first, then the words before the state.
#[test]
fn what_is_wrong_is_never_cut_in_the_title_of_a_problem() {
    let end = format!("{NBSP}: CreateContainerConfigError");
    for (name, kept) in [
        ("api-s2", "api-s2"),
        ("payments-api-7c9d8f6b5d-x2k4z", "-x2k4z"),
    ] {
        for (width, height) in [(1440.0, 900.0), (1280.0, 800.0), (1100.0, 700.0)] {
            let mut issue = fleet::issue(IssueReason::CannotStart, "Pod", "kd-it-app", name);
            issue.cause.state = Some("CreateContainerConfigError".to_string());
            let fixture = page_of(fleet::snapshot(40), vec![issue], OverviewRange::Day);
            let mut ui = overview_ui();
            ui.window = WindowSize { width, height };
            let html = render("cannot-start", fixture, ui);
            let list = between(&html, "id=\"stop-problems\"", "</section>");
            let title = between(list, "class=\"pb-t\">", "<");
            assert!(title.ends_with(&end), "{width}: {title}");
            assert!(title.contains(kept), "{width}: {title}");
            let say = format!("1. {name} ne peut pas démarrer{end}, kd-it-app/{name}");
            for whole in ["title", "aria-label"] {
                assert!(list.contains(&format!("{whole}=\"{say}")), "{list}");
            }
        }
    }
}

/// The line of the object keeps its `/`, and what tells two names apart.
#[test]
fn two_objects_of_a_namespace_are_told_apart_in_the_small_window() {
    let day = 24 * 60 * MINUTE;
    let issues = ["crash-loop-back-off", "init-crash-loop-back-off"].map(|name| {
        let reason = IssueReason::CrashLoopBackOff;
        let mut issue = fleet::issue(reason, "Pod", "kd-it-golden", name);
        issue.since = Some(fixture::NOW - 3 * day);
        issue
    });
    let fixture = page_of(fleet::snapshot(40), issues.to_vec(), OverviewRange::Day);
    let mut ui = overview_ui();
    ui.window = SMALL;
    let html = render("two-objects", fixture, ui);
    let list = between(&html, "id=\"stop-problems\"", "</section>");
    let objects: Vec<&str> = list
        .split("class=\"pb-o\">")
        .skip(1)
        .map(|rest| &rest[..rest.find('<').expect("its end")])
        .collect();
    assert_eq!(objects.len(), 2);
    assert_ne!(objects[0], objects[1]);
    for object in objects {
        let cut = object.starts_with("kd-it-golden/") && object.contains('…');
        assert!(cut, "{object}");
    }
}

/// The first list of the Pods failed for another reason than a missing right: nothing is being
/// read any more, no right is to be checked, and nothing says how the cluster is.
#[test]
fn pods_that_failed_are_said_not_awaited() {
    let page = |name: &str, pods: &Freshness, unanswered: Vec<IssueSource>| {
        let mut fleet = fleet::unread(40);
        // The whole list was refused, and the one of a namespace failed; or there is one list.
        fleet.coverage = match pods {
            Freshness::Forbidden { .. } => PodCoverage::Namespaces(0),
            _ => PodCoverage::All,
        };
        let mut fixture = page_of(fleet, Vec::new(), OverviewRange::Day);
        let summary = fixture.data.overview_summary.as_mut().expect("a summary");
        summary.pods.freshness = pods.clone();
        let list = fixture.data.issues.as_mut().expect("the issues");
        list.pods = pods.clone();
        list.unreadable.clear();
        list.failed = vec![IssueSource::Pods];
        list.unanswered = unanswered;
        text_of(&render(name, fixture, overview_ui()))
    };
    let refused = Freshness::Forbidden { at: fixture::NOW };
    for (name, pods) in [("all", Freshness::Untracked), ("namespace", refused)] {
        // Another namespace has not answered yet.
        let waits = page(
            &format!("pods-{name}-one-failed"),
            &pods,
            vec![IssueSource::Pods],
        );
        assert!(waits.contains("Lecture du cluster…"), "{name}: {waits}");
        assert!(!waits.contains("kubectl"), "{name}: {waits}");
        let text = page(&format!("pods-{name}-failed"), &pods, Vec::new());
        for said in [
            "Les Pods n'ont pas pu être lus",
            &format!("Le cluster n'a pas donné ses Pods{NBSP}: son état n'est pas connu."),
        ] {
            assert!(text.contains(said), "{name}, {said}: {text}");
        }
        for wrong in [
            "Tout va bien",
            "0 problème",
            "0 Pod",
            "Lecture du cluster",
            "kubectl",
        ] {
            assert!(!text.contains(wrong), "{name}, {wrong}: {text}");
        }
    }
}

/// An account that may list no Pod: the page says what could not be read, with its check. It
/// never says that all is well, and it counts nothing.
#[test]
fn what_nobody_could_read_is_not_called_well() {
    for (name, nodes, title) in [
        ("unread", 0, "Ni les Nodes ni les Pods n'ont pu être lus"),
        (
            "unread-small",
            0,
            "Ni les Nodes ni les Pods n'ont pu être lus",
        ),
        ("unread-pods", 40, "Les Pods n'ont pas pu être lus"),
    ] {
        let mut fixture = page_of(fleet::unread(nodes), Vec::new(), OverviewRange::Day);
        fixture.status.connection.context = Some("prod-eu-west".to_string());
        let mut ui = overview_ui();
        if name.ends_with("small") {
            ui.window = SMALL;
        }
        let html = render(name, fixture, ui);
        let text = text_of(&html);
        let shown = text_of(&format!("<h2 {}", between(&html, "<h2 ", "</h2>")));
        assert_eq!(shown, title);
        assert!(
            html.contains(">kubectl auth can-i list pods --all-namespaces --context=prod-eu-west<")
        );
        for wrong in [
            "Tout va bien",
            "0 problème",
            "0 Pod",
            "aucun en échec",
            "Aucun Pod",
        ] {
            assert!(!text.contains(wrong), "{name}: {wrong}");
        }
        assert!(!html.contains("class=\"lead-number") && !html.contains("class=\"hero calm"));
    }
}

/// The longest titles are German. What is cut is whole in its tooltip.
#[test]
fn a_long_title_stays_beside_the_picture() {
    let (fleet, mut issues) = fleet::with_issues(40);
    issues.truncate(1);
    let object = "customer-notification-dispatcher-external-credentials";
    issues.push(fleet::issue(
        IssueReason::ImagePull,
        "Deployment",
        "ns-billing",
        object,
    ));
    issues.swap(0, 1);
    for (name, width, height) in [
        ("long-title", 1440.0, 900.0),
        ("long-title-small", 1100.0, 700.0),
    ] {
        let mut ui = overview_ui();
        ui.window = WindowSize { width, height };
        let fixture = page_of(fleet.clone(), issues.clone(), OverviewRange::Day);
        let german = Catalog::french_utc().with_locale(kd_catalog::Locale::De);
        let html = render_in(name, fixture, ui, german);
        assert!(
            html.contains("class=\"hero tall") || html.contains("class=\"hero low tall"),
            "{name}"
        );
        let title = between(&html, "<h2 ", ">");
        assert!(title.contains("two") && title.contains(object), "{title}");
    }
}

/// A title on two lines is several texts, and WebKit drops the space where a line ends: a screen
/// reader has the sentence of the tooltip apart (O1).
#[test]
fn a_screen_reader_has_the_whole_title() {
    let (fleet, mut issues) = fleet::with_issues(40);
    issues.truncate(1);
    for (name, object) in [
        ("title-long", "customer-notification-dispatcher-credentials"),
        ("title-hyphen", "payments-api"),
    ] {
        let mut issues = issues.clone();
        let reason = IssueReason::ImagePull;
        issues.insert(0, fleet::issue(reason, "Deployment", "ns-billing", object));
        let fixture = page_of(fleet.clone(), issues, OverviewRange::Day);
        let html = render(name, fixture, overview_ui());
        let title = between(&html, "<h2 ", "</h2>");
        let tip = between(title, " title=\"", "\"");
        assert!(tip.contains(object), "{tip}");
        assert_eq!(between(title, "aria-label=\"", "\""), tip);
    }
}

/// The light says nothing of the cluster (O7): by night the page is the same, but for the
/// name of the light and its button.
#[test]
fn by_night_the_page_is_the_same_in_another_light() {
    let day = render("usual", broken(500), overview_ui());
    let mut ui = overview_ui();
    ui.light.system = Light::Night;
    let night = render("night", broken(500), ui);
    assert!(night.contains("data-light=\"night\""));
    let without_light = |html: &str, code: &str| {
        let button = between(html, "<button id=\"light\"", "</button>");
        html.replace(button, "")
            .replace(&format!("data-light=\"{code}\""), "")
    };
    assert_eq!(without_light(&day, "day"), without_light(&night, "night"));
}

/// The mark of the keyboard is drawn on its stop, and the other charts follow what it points
/// at.
#[test]
fn the_keyboard_mark_is_drawn_and_the_charts_follow_it() {
    let mut ui = overview_ui();
    ui.focus = Region::Table;
    ui.overview.cursor = Some(Stop::Namespaces);
    ui.overview.mark = Some(0);
    ui.marks.point = Mark {
        namespace: Some("ns-storefront".into()),
        ..Mark::default()
    };
    let html = render("mark-namespace", broken(500), ui);
    assert!(html.contains("class=\"deck-names cur\""));
    assert_eq!(count(&html, "names-row f-secondary lit on"), 1);
    assert_eq!(count(&html, "names-row f-secondary dim"), 5);
    // The lead chart draws its own curve, the cabinets count again.
    assert!(html.contains("class=\"lead-svg scoped\"") && html.contains("class=\"own\""));
    // A screen reader hears the bar.
    let said = between(&html, "class=\"said\"", "</p>");
    assert!(said.contains("ns-storefront"), "{said}");

    // On the headline it stands on the air, so it is not the mint of the slab.
    let mut ui = overview_ui();
    ui.focus = Region::Table;
    ui.overview.cursor = Some(Stop::Headline);
    let html = render("mark-headline", broken(40), ui);
    assert!(html.contains("class=\"hero cur\"") && html.contains("hero-btn f-control first on\""));
    let ink = ".over-page .hero.cur, .over-page .hero-btn.on { outline-color: var(--r-ink); }";
    assert!(APP_CSS.contains(ink), "a ring one can see by day");
}

/// Behind a dialog the mark of the keyboard is not drawn: the keys are for the dialog.
#[test]
fn the_keyboard_mark_is_not_drawn_behind_a_dialog() {
    let mut ui = overview_ui();
    ui.focus = Region::Table;
    ui.overview.cursor = Some(Stop::Namespaces);
    let mark = "class=\"deck-names cur\"";
    assert!(render("mark-alone", broken(40), ui.clone()).contains(mark));
    ui.shortcuts_open = true;
    let html = render("mark-behind", broken(40), ui);
    assert!(html.contains("class=\"deck-names\"") && !html.contains(mark));
}

/// Each mark reaches every chart that knows the thing.
#[test]
fn what_is_marked_shows_in_all_the_charts() {
    let snapshot = fleet::snapshot(500);
    let plain = render("plain", broken(500), overview_ui());
    for mark in [" dim\"", "class=\"cabs-mark", "class=\"lead-disc on\""] {
        assert!(!plain.contains(mark), "{mark} with nothing marked");
    }

    let light = pinned(Mark {
        trouble: Some(PodTrouble::ImagePull),
        ..Mark::default()
    });
    let html = render("mark-status", broken(500), light);
    assert_eq!(count(&html, "lead-key f-micro dim"), 2);
    assert_eq!(count(&html, " dim\"><path class=\"ground\""), 3);
    // The zones count that status alone.
    let image = snapshot.counts.image_pull_back_off;
    let zones: u32 = between(&html, "id=\"stop-cabinets\"", "id=\"stop-names\"")
        .split("class=\"cabs-zone")
        .skip(1)
        .map(|zone| {
            let number = between(zone, "<b>", "</b>");
            number.parse::<u32>().expect("a number")
        })
        .sum();
    assert_eq!(zones, image);

    let node = pinned(Mark {
        seat: Some(3),
        ..Mark::default()
    });
    let html = render("mark-node", broken(500), node);
    assert_eq!(count(&html, "class=\"cabs-mark"), 1);
    let name = &snapshot.node(3).expect("a Node").name;
    // The free room is the one of that Node; its name is beside its cell.
    let free = between(&html, "id=\"stop-free\"", "</h3>");
    assert!(free.contains(name.as_ref()), "{free}");
    let tip = between(&html, "class=\"deck-tip", "</div>");
    assert!(tip.contains(name.as_ref()), "{tip}");

    let (_, issues) = fleet::with_issues(500);
    let issue = pinned(Mark {
        issue: Some(issues[1].id.clone()),
        ..Mark::default()
    });
    let html = render("mark-issue", broken(500), issue);
    assert_eq!(count(&html, "class=\"lead-disc on\""), 1);
    assert_eq!(
        count(&html, "class=\"pb lit\""),
        1,
        "its row, as its number"
    );
}

/// What is left on a Node that takes no Pod is not free: the figure leaves it out, the end
/// of the bar is hatched and says so in words, and such a Node, marked, has no room at all.
#[test]
fn the_room_of_a_node_that_takes_no_pod_is_not_free() {
    let (snapshot, _) = fleet::with_issues(6);
    let places = |open: bool| -> u64 {
        let nodes = snapshot.seats.iter().flatten();
        nodes
            .filter(|node| (node.ready == Some(true) && !node.cordoned) == open)
            .map(|node| u64::from(node.allocatable.pods.expect("read")) - u64::from(node.pods))
            .sum()
    };
    assert!(places(false) > 0, "the fixture has such Nodes");
    let html = render("small-room", broken(6), overview_ui());
    let free = between(&html, "id=\"stop-free\"", "</section>");
    assert!(text_of(free).contains(&format!("{} libres", places(true))));
    let closed = format!("{} sur des Nodes indisponibles", places(false));
    assert!(free.contains(&closed), "{closed} in {free}");
    assert_eq!(count(free, "class=\"closed\""), 3);

    // A Pod that ended in failure is still on its Node, and leaves its place.
    let (mut ended, issues) = fleet::with_issues(6);
    let mut nodes = ended.seats.iter_mut().flatten().map(Arc::make_mut);
    let node = nodes
        .find(|node| node.ready == Some(true) && !node.cordoned)
        .expect("an open Node");
    node.requested.as_mut().expect("read").pods -= 1;
    let ended = page_of(ended, issues, OverviewRange::Day);
    let html = render("small-room-ended", ended, overview_ui());
    let free = text_of(between(&html, "id=\"stop-free\"", "</section>"));
    assert!(free.contains(&format!("{} libres", places(true) + 1)));

    let seat = (0..snapshot.seats.len())
        .find(|seat| {
            let node = snapshot.node(*seat as u16);
            node.is_some_and(|node| node.ready == Some(false))
        })
        .expect("a Node that is not ready");
    let mark = pinned(Mark {
        seat: Some(seat as u16),
        ..Mark::default()
    });
    let html = render("mark-closed-node", broken(6), mark);
    let free = text_of(between(&html, "id=\"stop-free\"", "</section>"));
    assert_eq!(count(&free, "0 libre"), 1, "{free}");
    assert!(free.contains("0 cœur"), "{free}");
}

/// A moment of the past: the figures are those of that period, what has no history goes
/// away, and the page says that the cabinets are those of now. The light of the frame does not
/// change (O7).
#[test]
fn a_moment_of_the_past_has_its_figures_and_says_what_is_of_now() {
    let fixture = broken(500);
    let series = fixture.data.overview_series.clone().expect("a history");
    let moment = |index: usize| {
        pinned(Mark {
            moment: Some(series.buckets[index].start),
            ..Mark::default()
        })
    };
    let index = series.buckets.len() - 3;
    let pods = series.buckets[index].pods.expect("a count");
    let html = render("past", fixture, moment(index));
    let text = text_of(&html);
    assert!(between(&html, "class=\"app", "\"").contains(" past"));
    assert!(text.contains(&format!("{} Pods en échec", pods.failing())));
    assert!(html.contains("class=\"cross\"") && html.contains("class=\"lead-pill"));
    assert!(html.contains("class=\"hero-now"));
    // What has no history leaves its place empty.
    assert!(!html.contains("id=\"stop-free\"") && !html.contains("id=\"stop-last\""));
    // The issues that had begun at the end of that hour, with the numbers of now.
    let list = between(&html, "id=\"stop-problems\"", "</section>");
    assert!(
        text_of(list).contains("2 problèmes encore ouverts"),
        "{list}"
    );
    assert!(
        list.contains(">2</span>") && !list.contains(">3</span>"),
        "{list}"
    );
    assert!(!list.contains("pb-all"));
    // The zones say how many still fail, the headline has no button: they open the lists
    // of now.
    assert!(text.contains("encore"));
    assert!(!html.contains("class=\"hero-acts\""));
    // The small window has the sentence too.
    let mut ui = moment(index);
    ui.window = SMALL;
    let html = render("past-small", broken(500), ui);
    assert!(html.contains("class=\"hero-now"));
    // An hour when the app was closed has no number, and says so.
    let closed = (series.buckets.iter())
        .position(|bucket| bucket.covered == 0)
        .expect("a hole");
    let html = render("past-closed", broken(500), moment(closed));
    let list = between(&html, "id=\"stop-problems\"", "</section>");
    assert!(text_of(list).contains("0 problème encore ouvert"), "{list}");
    let title = text_of(between(&html, "<h2 ", "</h2>"));
    assert!(title.contains("fermée"), "{title}");
    assert!(html.contains("≥"), "at least those that still fail");
    assert!(html.contains("data-light=\"day\""), "the light stays");
}

#[test]
fn a_calm_cluster_says_so_and_shows_what_runs() {
    // The small window has the same parts.
    let mut small = overview_ui();
    small.window = SMALL;
    let forty = page_of(fleet::calm(40), Vec::new(), OverviewRange::Day);
    let html = render("calm-small", forty, small);
    assert!(html.contains("class=\"hero calm\"") && html.contains("id=\"stop-problems\""));
    // The Pods that ended are in the list: the bar and the sentence count them alike.
    let mut ended = fleet::calm(40);
    ended.counts.succeeded = 50;
    let total = Catalog::french_utc().count(u64::from(ended.counts.total()));
    let ended = page_of(ended, Vec::new(), OverviewRange::Day);
    let html = render("calm-ended", ended, overview_ui());
    let bar = text_of(between(&html, "class=\"mainbar", "class=\"mb-right"));
    let sentence = text_of(between(&html, "class=\"hero-cause", "</p>"));
    for words in [bar, sentence] {
        assert!(words.contains(&format!("{total} Pods")), "{total}: {words}");
    }
    let calm = page_of(fleet::calm(500), Vec::new(), OverviewRange::Day);
    let html = render("calm", calm, overview_ui());
    let text = text_of(&html);
    assert!(html.contains("class=\"hero calm\""));
    assert!(html.contains("class=\"flow\"") && !html.contains("class=\"threads"));
    assert!(html.contains("class=\"k k-calm\""));
    assert!(
        text.contains("6 namespaces"),
        "the namespaces and their Pods"
    );
    assert!(html.contains("167 Nodes"), "a zone says how large it is");
    // Beside the chart, what ended in its period: the troubles it draws, the newest first.
    let list = between(&html, "id=\"stop-problems\"", "</section>");
    let words = text_of(list);
    assert!(
        words.contains("0 problème") && words.contains("Terminés dans les dernières 24"),
        "{words}"
    );
    let failed = words.find("en échec").expect("a Pod that failed");
    assert!(
        failed < words.find("Pending").expect("one that waited"),
        "{words}"
    );
    for gone in [
        "class=\"lead-legend\"",
        "class=\"lead-disc",
        "class=\"fibre\"",
    ] {
        assert!(!html.contains(gone), "{gone}");
    }
}

/// O1: what waits now did not end. The two sentences never deny each other.
#[test]
fn a_pod_that_waits_is_not_denied_by_the_list_of_what_ended() {
    let mut waits = fleet::calm(40);
    waits.counts.pending = 1;
    let mut fixture = page_of(waits, Vec::new(), OverviewRange::Hour);
    let series = fixture.data.overview_series.as_mut().expect("a history");
    let last = series.buckets.len() - 1;
    for bucket in &mut series.buckets[..last] {
        bucket.pods = Some(PodCounts {
            running: 100,
            ..PodCounts::default()
        });
    }
    let html = render("calm-waits", fixture, overview_ui());
    assert!(text_of(&html).contains("et 1 en attente"));
    let list = text_of(between(&html, "id=\"stop-problems\"", "</section>"));
    assert!(
        list.contains(
            "Aucun échec ni aucune attente terminés n'ont été comptés sur cette période."
        ),
        "{list}"
    );
}

/// A problem that ended in its first minute did not last "0 min".
#[test]
fn an_ended_problem_shorter_than_a_minute_says_so() {
    let mut fixture = page_of(fleet::calm(40), Vec::new(), OverviewRange::Hour);
    let series = fixture.data.overview_series.as_deref_mut();
    let series = series.expect("the history");
    series.bucket_ms = 20_000;
    for (index, bucket) in series.buckets.iter_mut().enumerate() {
        if let Some(pods) = bucket.pods.as_mut() {
            (pods.pending, pods.crash_loop_back_off) = (0, 0);
            (pods.image_pull_back_off, pods.failed) = (0, u32::from(index == 30));
        }
    }
    let mut ui = overview_ui();
    ui.overview.range = OverviewRange::Hour;
    let html = render("ended-at-once", fixture, ui);
    let list = between(&html, "<ol class=\"ended\">", "</ol>");
    assert_eq!(count(list, "<li "), 1, "{list}");
    assert!(list.contains("<b>moins d&#39;une minute</b>"), "{list}");
}

/// An issue without a start has its rank and its words, but no place on the time axis: no
/// fibre is drawn to a moment nobody knows.
#[test]
fn an_issue_without_a_start_has_no_fibre() {
    let (fleet, mut issues) = fleet::with_issues(40);
    issues.truncate(1);
    issues[0].since = None;
    let html = render(
        "no-start",
        page_of(fleet, issues, OverviewRange::Day),
        overview_ui(),
    );
    assert!(html.contains("class=\"hero-title"));
    assert!(!html.contains("class=\"fibre") && !html.contains("class=\"lead-disc"));
}

/// The history is read each minute: a problem found since stands at its end, with its number and
/// its line, also when it is the only one.
#[test]
fn an_issue_newer_than_the_history_has_its_number_and_its_line() {
    let (fleet, mut issues) = fleet::with_issues(40);
    issues.truncate(1);
    let mut fixture = page_of(fleet, issues, OverviewRange::Day);
    let read = fixture.data.overview_series.as_ref().expect("a history").at;
    let list = fixture.data.issues.as_mut().expect("the issues");
    list.open[0].since = Some(read + 20_000);
    let html = render("newer-than-the-history", fixture, overview_ui());
    assert!(html.contains("class=\"lead-disc first\""));
    assert!(html.contains("class=\"fibre\""));
}

/// How long is in words from the first second, as it is a minute and a month later.
#[test]
fn the_age_of_a_problem_is_in_words() {
    const DAY: i64 = 86_400;
    for (seconds, age) in [
        (20, "1 min"),
        (90, "1 min"),
        (180, "3 min"),
        // The days too, as the periods of the page.
        (DAY, "1 j"),
        (42 * DAY + 3_600, "42 j"),
    ] {
        let (fleet, mut issues) = fleet::with_issues(6);
        issues.truncate(1);
        issues[0].since = Some(fixture::NOW - seconds * 1_000);
        let html = render(
            "first-minute",
            page_of(fleet, issues, OverviewRange::Day),
            overview_ui(),
        );
        let since = text_of(between(&html, "class=\"hero-since", "</p>"));
        let since = since.replace(NBSP, " ");
        assert!(since.ends_with(&format!(", {age}")), "{seconds} s: {since}");
    }
}

/// `T` shows the numbers of a chart, with the two states the curves leave out.
#[test]
fn every_chart_has_its_table() {
    for (name, stop, words) in [
        (
            "table-lead",
            Stop::Lead,
            vec!["Succeeded", "Unknown", "Synchros en échec"],
        ),
        (
            "table-free",
            Stop::FreeRoom,
            vec!["CPU", "Nodes indisponibles"],
        ),
        ("table-names", Stop::Namespaces, vec!["ns-storefront"]),
        (
            "table-cabinets",
            Stop::Cabinets,
            vec!["worker-001", "NotReady"],
        ),
    ] {
        let mut ui = overview_ui();
        ui.marks.table = Some(stop);
        let html = render(name, broken(40), ui);
        let table = between(&html, "class=\"deck-table", "</table>");
        for word in words {
            assert!(table.contains(word), "{name}: {word}");
        }
        // The words that place it belong to it alone: a rule of the frame for the same word
        // would move the table.
        let class = between(&html, "class=\"deck-table", "\"");
        for word in class.split_whitespace() {
            let rule = format!("\n.{word} {{");
            assert!(
                word == "f-micro" || !APP_CSS.contains(&rule),
                "{name}: {word}"
            );
        }
    }
}

/// Empties the namespaces of `fleet` from `kept` on, as the core does when their last Pod goes:
/// the slot stays, without a name.
fn emptied(mut fleet: FleetSnapshot, kept: usize) -> FleetSnapshot {
    for namespace in fleet.namespaces.iter_mut().skip(kept) {
        namespace.name = "".into();
        namespace.total = 0;
    }
    fleet
}

#[test]
fn a_namespace_without_a_pod_is_not_counted() {
    let page = |kept| {
        let fleet = emptied(fleet::calm(40), kept);
        page_of(fleet, Vec::new(), OverviewRange::Day)
    };
    let mut ui = overview_ui();
    ui.marks.table = Some(Stop::Namespaces);
    let html = render("table-names-emptied", page(4), ui);
    let table = between(&html, "class=\"deck-table", "</table>");
    assert_eq!(count(table, "<tr"), 5, "the head and four rows: {table}");
    assert!(text_of(table).contains("4 namespaces"), "{table}");
    // Without one Pod there is no chart, as before the first one.
    let html = render("no-namespace", page(0), overview_ui());
    assert!(!html.contains(Stop::Namespaces.id()));
}

/// The free room of `catalog`'s page with `milli` thousandths of a core and `places` for Pods
/// left: the first meter as it is written, then what a screen reader says of the meter `mark`.
fn free_room(milli: u32, places: u16, mark: usize, catalog: &Catalog) -> [String; 2] {
    let mut fleet = fleet::calm(3);
    let mut left = Some((milli, places));
    for node in fleet.seats.iter_mut().flatten() {
        let node = Arc::make_mut(node);
        let (cores, places) = left.take().unwrap_or_default();
        let offered = node.allocatable.cpu_milli.expect("what it offers");
        let asked = node.requested.as_mut().expect("what its Pods ask for");
        asked.cpu_milli = offered - cores;
        node.allocatable.pods = Some(node.pods + places);
    }
    let mut ui = overview_ui();
    ui.focus = Region::Table;
    ui.overview.cursor = Some(Stop::FreeRoom);
    ui.overview.mark = Some(mark);
    let page = page_of(fleet, Vec::new(), OverviewRange::Day);
    let html = render_in("free-cores", page, ui, catalog.clone());
    let meters = between(&html, "id=\"stop-free\"", "</section>");
    let written = between(meters, "class=\"value\"", "class=\"track\"");
    let said = between(&html, "class=\"said\"", "</p>");
    let said = said.split_once('>').expect("its text").1;
    let said = said.split(". ").next().unwrap_or(said);
    [text_of(written), said.to_string()].map(|text| text.replace(NBSP, " "))
}

/// "1 core", "1.5 cores", "2 cores" for 1 960 thousandths: the word agrees with the number
/// that is written, in the language of the page, for the eyes and for a screen reader.
#[test]
fn the_word_after_the_free_cores_agrees_with_the_number() {
    let french = Catalog::french_utc();
    let english = french.clone().with_locale(kd_catalog::Locale::En);
    let words = |catalog| [1_000, 1_500, 1_960].map(|milli| free_room(milli, 5, 0, catalog));
    assert_eq!(
        words(&french),
        ["1 cœur libre", "1,5 cœur libre", "2 cœurs libres"].map(|text| [text; 2])
    );
    assert_eq!(
        words(&english),
        ["1 core free", "1.5 cores free", "2 cores free"].map(|text| [text; 2])
    );
    let places = |places, catalog| free_room(1_000, places, 2, catalog)[1].clone();
    assert_eq!(places(1, &french), "1 place de Pod libre");
    assert_eq!(places(5, &french), "5 places de Pod libres");
    assert_eq!(places(1, &english), "1 Pod place free");
}

#[test]
fn the_page_says_when_the_history_fills() {
    let mut fixture = broken(40);
    if let Some(series) = fixture.data.overview_series.as_mut() {
        let last = series.buckets.len() - 1;
        for (index, bucket) in series.buckets.iter_mut().enumerate() {
            if index < last {
                *bucket = OverviewBucket {
                    start: bucket.start,
                    ..OverviewBucket::default()
                };
            } else {
                bucket.covered = 3 * MINUTE;
            }
        }
        series.collecting_since = Some(fixture::NOW - 3 * MINUTE);
    }
    let html = render("first-minutes", fixture, overview_ui());
    let note = format!("L&#39;historique se remplit{NBSP}: 3{NBSP}min enregistrées");
    assert_eq!(count(&html, &note), 1, "on the lead chart");
    // The numbers of now are there, and no line at zero for the time nobody counted.
    assert!(html.contains("class=\"lead-number") && html.contains("class=\"lead-note"));
}

/// The place of the legend of the lead chart, its left edge and its top.
fn legend_at(html: &str) -> (f64, f64) {
    let style = between(html, "class=\"lead-legend\" style=\"", "\"");
    let of = |name: &str| {
        let value = style.split_once(name).expect("a length").1;
        let value = value.split_once("px").expect("in pixels").0;
        value.parse::<f64>().expect("a number")
    };
    (of("left:"), of("top:"))
}

/// The attribute `name` of the element that starts `part`, a number.
fn number(part: &str, name: &str) -> f64 {
    let value = between(part, &format!(" {name}=\""), "\"");
    value.parse().expect("a number")
}

#[test]
fn no_number_of_the_scale_stands_beside_the_legend() {
    for nodes in [6, 40, 500] {
        // Only the last hour was counted: the curves leave no place at the right.
        let mut fixture = broken(nodes);
        let series = fixture.data.overview_series.as_mut().expect("a history");
        let last = series.buckets.len() - 1;
        for bucket in &mut series.buckets[..last] {
            *bucket = OverviewBucket {
                start: bucket.start,
                ..OverviewBucket::default()
            };
        }
        series.collecting_since = Some(series.buckets[last].start);
        let mut ui = overview_ui();
        ui.window = SMALL;
        let html = render(&format!("scale-{nodes}"), fixture, ui);
        let numbers = scale_apart(&nodes.to_string(), &html);
        assert!(!numbers.is_empty(), "{nodes}: the lines have a number");
    }
}

/// The numbers of the scale, each at its right end and its height: none is near the legend. What
/// stands at its height, or just under it, is far from its end.
fn scale_apart(name: &str, html: &str) -> Vec<f64> {
    let (left, legend) = legend_at(html);
    let lead = between(html, "class=\"lead-svg", "</svg>");
    // In French its three values take less than 400 px here.
    let end = left + 400.0;
    let ticks = lead.split("<text class=\"tick halo\"").skip(1).map(|tick| {
        let (x, y) = (number(tick, "x"), number(tick, "y"));
        // A line of the legend is 20 px high, a figure 8.
        let level = y > legend && y - 8.0 < legend + 35.0;
        assert!(
            !level || x > end + 40.0,
            "{name}: {x}, {y} by a legend at {legend}"
        );
        x
    });
    ticks.collect()
}

/// The wide window, where the line of the scale may be right under the legend.
const WIDE: WindowSize = WindowSize {
    width: 1920.0,
    height: 930.0,
};

/// A day of which only the last `hours` had Pods that fail, 25 and `pending` more. Before them
/// all was well, or the app was closed.
fn unwell_for(hours: usize, pending: u32, closed: bool) -> Fixture {
    let unwell = PodCounts {
        running: 40 - pending,
        pending,
        crash_loop_back_off: 3,
        image_pull_back_off: 4,
        failed: 18,
        ..PodCounts::default()
    };
    let well = PodCounts {
        running: 65,
        ..PodCounts::default()
    };
    let (mut fleet, issues) = fleet::with_issues(6);
    fleet.counts = unwell;
    let mut fixture = page_of(fleet, issues, OverviewRange::Day);
    let series = fixture.data.overview_series.as_mut().expect("a history");
    let first = series.buckets.len() - hours;
    for (index, bucket) in series.buckets.iter_mut().enumerate() {
        let pods = if index >= first { unwell } else { well };
        let pods = (index >= first || !closed).then_some(pods);
        *bucket = OverviewBucket {
            start: bucket.start,
            covered: pods.map_or(0, |_| 60 * MINUTE),
            pods,
            ..OverviewBucket::default()
        };
    }
    let since = if closed { first } else { 0 };
    series.collecting_since = Some(series.buckets[since].start);
    fixture
}

/// Hollow is waiting: the line of a Pod that waits ends in a ring, the one of a Pod that fails in
/// a disc.
#[test]
fn the_line_of_a_pod_that_waits_ends_in_a_ring() {
    let mut fixture = unwell_for(3, 2, false);
    let series = fixture.data.overview_series.as_mut().expect("a history");
    for pods in series
        .buckets
        .iter_mut()
        .filter_map(|bucket| bucket.pods.as_mut())
    {
        *pods = PodCounts {
            running: pods.running,
            pending: pods.pending,
            ..PodCounts::default()
        };
    }
    let html = render("two-wait", fixture, overview_ui());
    let band = between(&html, "class=\"band k-pending", "</g>");
    assert_eq!(count(band, "<circle class=\"end\""), 2, "{band}");
    let ring = between(APP_CSS, ".lead-svg .band.k-pending circle.end {", "}");
    assert!(ring.contains("fill: none;") && ring.contains("stroke: var(--c);"));
}

/// With 27 to 32 Pods there is one line, at 20: no other can say the scale. It is at the height
/// of the legend, right under it or lower.
#[test]
fn the_only_line_of_the_scale_keeps_its_number() {
    let usual = overview_ui().window;
    let mut near = 0;
    for (name, window) in [("usual", usual), ("small", SMALL), ("wide", WIDE)] {
        for pending in [2, 3, 5, 7] {
            for closed in [true, false] {
                let mut ui = overview_ui();
                ui.window = window;
                let name = format!("scale-one-{name}-{pending}-{closed}");
                let html = render(&name, unwell_for(1, pending, closed), ui);
                let lead = between(&html, "class=\"lead-svg", "</svg>");
                assert_eq!(count(lead, "class=\"grid\""), 1, "{name}: one line");
                assert_eq!(scale_apart(&name, &html).len(), 1, "{name}");
                let (_, legend) = legend_at(&html);
                let line = between(lead, "class=\"grid\" d=\"M", "H");
                let line = line.split_once(' ').expect("a point").1;
                let line: f64 = line.parse().expect("a height");
                near += usize::from((legend + 36.0..legend + 46.0).contains(&line));
            }
        }
    }
    assert!(near > 0, "a line is right under the legend");
}

/// The failures began long ago: what is before them is under the legend, where a number would
/// be one more of its values.
#[test]
fn no_number_of_the_scale_stands_under_the_legend() {
    for hours in 9..24 {
        for pending in 0..8 {
            let mut ui = overview_ui();
            ui.window = WIDE;
            let name = format!("scale-long-{hours}-{pending}");
            scale_apart(&name, &render(&name, unwell_for(hours, pending, false), ui));
        }
    }
}

/// The line of the main cause goes over the whole height, often just before the threads rise.
#[test]
fn no_number_of_the_scale_is_struck_by_the_line_of_the_cause() {
    for minutes in (0..180).step_by(10) {
        let mut fixture = unwell_for(1, 2, false);
        let series = fixture.data.overview_series.as_ref().expect("a history");
        let rise = series.buckets.last().expect("an hour").start;
        let issues = fixture.data.issues.as_mut().expect("the problems");
        issues.open[0].since = Some(rise - minutes * MINUTE);
        let name = format!("scale-cause-{minutes}");
        let html = render(&name, fixture, overview_ui());
        let lead = between(&html, "class=\"lead-svg", "</svg>");
        let cause = between(lead, "class=\"fibre\" d=\"M", " ");
        let cause: f64 = cause.parse().expect("a place");
        let ends = scale_apart(&name, &html);
        assert_eq!(ends.len(), 1, "{name}");
        // Its two figures take 14 px.
        let clear = cause < ends[0] - 15.0 || cause > ends[0] + 1.0;
        assert!(
            clear,
            "{name}: a number ends at {}, the line is at {cause}",
            ends[0]
        );
    }
}

/// The lanes have one ground: a line over the whole period, whatever was counted of it.
#[test]
fn every_lane_has_its_axis() {
    let html = render("lanes", broken(40), overview_ui());
    let lead = between(&html, "class=\"lead-svg", "</svg>");
    let axis = |lane: &str| between(lane, "class=\"base\" d=\"M", "\"").to_string();
    let lanes: Vec<&str> = lead.split("<g class=\"lane").skip(1).collect();
    assert!(lanes.len() > 2, "{}", lanes.len());
    let ends = |lane: &&str| {
        let axis = axis(lane);
        let (x0, rest) = axis.split_once(' ').expect("a start");
        let (_, x1) = rest.split_once('H').expect("an end");
        (x0.to_string(), x1.to_string())
    };
    let nodes = lanes.iter().find(|lane| lane.starts_with(" level"));
    assert_eq!(ends(nodes.expect("the lane of the Nodes")), ends(&lanes[0]));
}

#[test]
fn the_hatching_of_a_closed_app_is_not_under_the_words() {
    // The first `closed` hours of the day, then two in the evening.
    let page = |fixture: Fixture, name: &str, window: WindowSize, closed: usize| {
        let mut fixture = fixture;
        let series = fixture.data.overview_series.as_mut().expect("a history");
        let count = series.buckets.len();
        let counted = series.buckets[count - 2];
        for (index, bucket) in series.buckets.iter_mut().enumerate() {
            let start = bucket.start;
            let shut = index < closed || (count - 5..count - 3).contains(&index);
            *bucket = if shut {
                OverviewBucket::default()
            } else {
                counted
            };
            bucket.start = start;
        }
        series.collecting_since = Some(series.buckets[0].start - MINUTE);
        let mut ui = overview_ui();
        ui.window = window;
        let html = render(name, fixture, ui);
        let holes: Vec<f64> = html
            .split("<rect fill=\"url(#lead-hatch)\"")
            .skip(1)
            .map(|rect| number(rect, "y"))
            .collect();
        assert_eq!(holes.len(), 2, "{name}");
        (html, holes)
    };
    let usual = overview_ui().window;
    for (name, window) in [("closed", usual), ("closed-small", SMALL)] {
        let (html, holes) = page(broken(40), name, window, 12);
        let (_, legend) = legend_at(&html);
        assert!(holes[0] >= legend + 20.0, "{name}: {holes:?}, {legend}");
        assert!(holes[1] < legend, "{name}: the other one is whole");
        // Its own words are on the hatching, not on the legend.
        let words = between(&html, "class=\"lead-hole f-micro\" style=\"", "\"");
        let top = words.split_once("top:").expect("a top").1;
        let top: f64 = top
            .split_once("px")
            .expect("in pixels")
            .0
            .parse()
            .expect("a number");
        assert!(top >= holes[0], "{name}: {top}, {holes:?}");
    }
    // Over what runs there is no legend: only the number and its sentence stay clear.
    let calm = page_of(fleet::calm(40), Vec::new(), OverviewRange::Day);
    let (_, holes) = page(calm, "closed-calm", usual, 12);
    assert!(holes[0] >= 60.0 && holes[1] < 20.0, "{holes:?}");
}

#[test]
fn a_refusal_of_the_nodes_is_said_with_its_check() {
    let mut fixture = page_of(fleet::refused(40), Vec::new(), OverviewRange::Day);
    fixture.status.connection.context = Some("prod-eu-west".to_string());
    let html = render("refused", fixture, overview_ui());
    let text = text_of(&html);
    // The reading lists every namespace: so does the check, in the context in use.
    assert!(
        html.contains(">kubectl auth can-i list nodes --all-namespaces --context=prod-eu-west<"),
        "the copyable check is cluster-wide and names the context"
    );
    assert!(text.contains("Copier la commande"));
    // What is free is not known: it is not there, and no Node is said to be ready.
    assert!(!html.contains("id=\"stop-free\"") && !text.contains("prêts sur"));
    assert!(
        html.contains("id=\"stop-cabinets\""),
        "the Nodes its Pods name"
    );
}

#[test]
fn an_account_that_sees_a_part_is_told_so() {
    let partial = page_of(fleet::partial(40), Vec::new(), OverviewRange::Day);
    let html = render("partial", partial, overview_ui());
    let text = text_of(&html);
    assert!(text.contains("3 namespaces"), "{text}");
    // The Pods of the others take room too: what is free is not known.
    assert!(!html.contains("id=\"stop-free\""));
    // The refusal of the whole list is not one of what this account reads.
    assert!(!html.contains("class=\"hero-kept\""));

    let mut calm = fleet::calm(40);
    calm.coverage = PodCoverage::Namespaces(3);
    let html = render(
        "partial-calm",
        page_of(calm, Vec::new(), OverviewRange::Day),
        overview_ui(),
    );
    let cause = between(&html, "class=\"hero-cause", "</p>");
    assert!(
        cause.contains("dans 3 namespaces visibles, aucun en échec."),
        "all is well in what was read: {cause}"
    );
}

/// The word agrees with the number wherever the page writes a number of Pods: the sentence, the
/// cell of a Node, its tooltip, and what a screen reader hears. After the places of a Node it
/// is theirs.
#[test]
fn one_pod_is_not_written_in_the_plural() {
    let page = |pods: u16, places: Option<u16>, coverage: PodCoverage| {
        let mut fleet = emptied(fleet::calm(1), 1);
        fleet.coverage = coverage;
        fleet.counts = PodCounts {
            running: u32::from(pods),
            ..PodCounts::default()
        };
        fleet.namespaces[0].total = u32::from(pods);
        for node in fleet.seats.iter_mut().flatten() {
            let node = Arc::make_mut(node);
            (node.pods, node.allocatable.pods) = (pods, places);
        }
        page_of(fleet, Vec::new(), OverviewRange::Day)
    };
    let heard = |stop: Stop| {
        let mut ui = overview_ui();
        ui.focus = Region::Table;
        ui.overview.cursor = Some(stop);
        ui.overview.mark = Some(0);
        ui.marks.point = Mark {
            seat: Some(0),
            ..Mark::default()
        };
        ui
    };
    for (pods, words) in [(1, "1 Pod"), (2, "2 Pods")] {
        let some = page(pods, None, PodCoverage::Namespaces(1));
        let html = render(&format!("pods-{pods}"), some, heard(Stop::Cabinets));
        let cause = text_of(between(&html, "class=\"hero-cause", "</p>"));
        let sentence = format!("{words} dans 1 namespace visible, aucun en échec.");
        assert!(cause.ends_with(&sentence), "{cause}");
        let cell = between(&html, "class=\"node\"", "</g>");
        assert!(cell.contains(&format!(">{words}<")), "{cell}");
        let tip = between(&html, "class=\"deck-tip", "</div>");
        assert!(tip.contains(&format!(">{words}<")), "{tip}");
        let said = between(&html, "class=\"said\"", "</p>");
        assert!(
            said.contains(&format!("{NBSP}: {words}, 0 en échec")),
            "{said}"
        );
        assert!(!html.contains("1 Pods"), "nowhere");

        let all = page(pods, Some(110), PodCoverage::All);
        let html = render(&format!("pods-all-{pods}"), all, heard(Stop::Namespaces));
        let cause = text_of(between(&html, "class=\"hero-cause", "</p>"));
        assert!(
            cause.ends_with(&format!("{words}, aucun en échec.")),
            "{cause}"
        );
        let cell = between(&html, "class=\"node\"", "</g>");
        assert!(cell.contains(&format!(">{pods}/110 Pods<")), "{cell}");
        let said = between(&html, "class=\"said\"", "</p>");
        assert!(said.ends_with(&format!(", {words}")), "{said}");
        assert!(!html.contains("1 Pods"), "nowhere");
    }
}

/// The text of the lane of the Nodes.
fn nodes_lane(html: &str) -> String {
    let lead = between(html, "id=\"stop-lead\"", "id=\"stop-problems\"");
    let lanes = lead.split("class=\"lead-lane").skip(1);
    let texts = lanes.map(|lane| text_of(between(lane, ">", "</button>")));
    texts.last().expect("a lane")
}

/// What the last period of the open table says of the Nodes.
fn nodes_cell(html: &str) -> String {
    let table = between(html, "class=\"deck-table-rows", "</table>");
    last_cell(table, "Nodes non prêts ou isolés")
}

/// What the last period of `table` says under `column`.
fn last_cell(table: &str, column: &str) -> String {
    let (head, body) = table.split_once("<tbody>").expect("the rows");
    let place = head
        .split("</th>")
        .position(|name| text_of(name).ends_with(column))
        .expect("the column");
    // The first cell of a row is a `th`.
    let row = between(body, "</th>", "</tr>");
    let cell = row.split("</td>").nth(place - 1).expect("a cell");
    text_of(cell)
}

/// The app was just opened again: the period under way has no count of the Nodes yet, and the
/// lane has the one of now, as the last line and as the table. Without one, and in a past
/// period that has none, it has its name alone: never a zero nobody counted.
#[test]
fn a_period_without_a_count_of_the_nodes_does_not_say_zero() {
    let page = |nodes: Reading<NodeCounts>| {
        let mut fixture = page_of(fleet::calm(2), Vec::new(), OverviewRange::Hour);
        let series = fixture.data.overview_series.as_mut().expect("a history");
        for bucket in series.buckets.iter_mut().rev().take(2) {
            *bucket = OverviewBucket {
                start: bucket.start,
                ..OverviewBucket::default()
            };
        }
        let past = &mut series.buckets[10];
        (past.nodes_total, past.nodes_ready) = (None, None);
        let past = past.start;
        let summary = fixture.data.overview_summary.as_mut().expect("a summary");
        summary.kinds.nodes = nodes;
        (fixture, past)
    };
    let ready = |not_ready: u32| Reading::Ready {
        value: NodeCounts {
            ready: 2 - not_ready,
            not_ready,
            ..NodeCounts::default()
        },
        at: fixture::NOW,
        truncated: false,
    };
    let mut ui = overview_ui();
    ui.overview.range = OverviewRange::Hour;
    let html = render("nodes-now", page(ready(1)).0, ui.clone());
    assert_eq!(
        nodes_lane(&html).trim_start_matches('>'),
        "1 Node indisponible"
    );
    let (waits, past) = page(Reading::Pending);
    let html = render("nodes-unread", waits, ui.clone());
    let name = "Nodes non prêts ou isolés";
    assert_eq!(nodes_lane(&html).trim_start_matches('>'), name);
    let mut table = ui.clone();
    table.marks.table = Some(Stop::Lead);
    let html = render("nodes-now-table", page(ready(1)).0, table.clone());
    assert_eq!(nodes_cell(&html), "1");
    let html = render("nodes-unread-table", page(Reading::Pending).0, table);
    assert_eq!(nodes_cell(&html), "–");
    ui.marks.pin = Mark {
        moment: Some(past),
        ..Mark::default()
    };
    let html = render("nodes-past", page(ready(1)).0, ui);
    assert_eq!(nodes_lane(&html).trim_start_matches('>'), name);
}

/// The lanes and the last row of the table count nothing while their source did not answer, nor
/// once it is lost. A minute that was read has a true zero. The Nodes have an answer of their
/// own: they wait for no other, but nobody reads them on a cluster that is lost.
#[test]
fn a_period_that_nobody_counted_has_no_zero() {
    let lost = Freshness::PossiblyStale {
        last_proof: fixture::NOW - 5 * MINUTE,
    };
    let page = |pods: &Freshness, events: &Freshness, covered: i64| {
        let mut fixture = page_of(fleet::calm(2), Vec::new(), OverviewRange::Hour);
        let series = fixture.data.overview_series.as_mut().expect("a history");
        // The lanes write the period before while the last one holds no minute.
        for bucket in series.buckets.iter_mut().rev().take(2) {
            *bucket = OverviewBucket {
                start: bucket.start,
                ..OverviewBucket::default()
            };
        }
        series.buckets.last_mut().expect("a period").covered = covered;
        let summary = fixture.data.overview_summary.as_mut().expect("a summary");
        summary.pods.freshness = pods.clone();
        summary.warnings.freshness = events.clone();
        fixture
    };
    let mut ui = overview_ui();
    ui.overview.range = OverviewRange::Hour;
    let mut table = ui.clone();
    table.marks.table = Some(Stop::Lead);
    let (live, unread) = (Freshness::Live, Freshness::Untracked);
    let cases = [
        ("unread", &unread, &unread, 0, false, false, true),
        ("pods-only", &live, &unread, 0, true, false, true),
        ("both", &live, &live, 0, true, true, true),
        ("lost", &lost, &lost, 0, false, false, false),
        ("lost-later", &lost, &lost, MINUTE, true, true, true),
    ];
    for (name, pods, events, covered, restarts, warnings, nodes) in cases {
        let html = render(name, page(pods, events, covered), ui.clone());
        let lead = between(&html, "id=\"stop-lead\"", "id=\"stop-problems\"");
        let text = text_of(lead);
        assert_eq!(text.contains("0 redémarrage"), restarts, "{name}: {text}");
        assert_eq!(text.contains("0 Warning Event"), warnings, "{name}: {text}");
        if !restarts {
            assert!(text.contains("Redémarrages"), "{name}: {text}");
        }
        let said = if nodes {
            "0 Node indisponible"
        } else {
            "Nodes non prêts ou isolés"
        };
        assert_eq!(nodes_lane(&html).trim_start_matches('>'), said, "{name}");
        let html = render(name, page(pods, events, covered), table.clone());
        let table = between(&html, "class=\"deck-table-rows", "</table>");
        for (column, counted) in [
            ("Redémarrages", restarts),
            ("Warning Events", warnings),
            ("Nodes non prêts ou isolés", nodes),
        ] {
            let cell = last_cell(table, column);
            assert_eq!(cell, if counted { "0" } else { "–" }, "{name}: {column}");
        }
    }
}

/// "Tout va bien" is said of what was read: not before every source of the problems answered.
#[test]
fn all_is_well_once_every_source_of_the_problems_has_answered() {
    type Change = fn(&mut Fixture);
    fn own(fixture: &mut Fixture) -> &mut OverviewSummary {
        fixture.data.overview_summary.as_mut().expect("a summary")
    }
    fn list(fixture: &mut Fixture) -> &mut IssueList {
        fixture.data.issues.as_mut().expect("the issues")
    }
    let page = |name: &str, change: Change| {
        let mut fixture = page_of(fleet::calm(40), Vec::new(), OverviewRange::Day);
        change(&mut fixture);
        text_of(&render(name, fixture, overview_ui()))
    };
    let calm = ["Tout va bien", "Vérifié à", "0 problème"];
    // The list names the sources that this cluster does not serve too: nothing waits for them.
    let not_served: Change = |fixture| {
        list(fixture).unanswered = vec![IssueSource::Applications, IssueSource::Certificates];
    };
    for (name, change) in [("answered", (|_| {}) as Change), ("not-served", not_served)] {
        let text = page(name, change);
        for words in calm {
            assert!(text.contains(words), "{name}, {words}: {text}");
        }
    }
    let waits: [(&str, Change); 6] = [
        ("waits-deployments", |fixture| {
            own(fixture).kinds.deployments = Reading::Pending;
        }),
        ("waits-claims", |fixture| {
            own(fixture).kinds.persistent_volume_claims = Reading::Pending;
        }),
        // The summary has them, and the list was made before.
        ("waits-list", |fixture| {
            list(fixture).unanswered = vec![IssueSource::Deployments];
        }),
        ("waits-external-secrets", |fixture| {
            list(fixture).unanswered = vec![IssueSource::ExternalSecrets];
        }),
        // Pods that are listed again, in a namespace picked a moment ago.
        ("waits-pods", |fixture| {
            let at = Freshness::PossiblyStale {
                last_proof: fixture::NOW,
            };
            own(fixture).pods.freshness = at.clone();
            list(fixture).pods = at;
            list(fixture).unanswered = vec![IssueSource::Pods];
        }),
        // Nobody knows yet what the cluster serves.
        ("waits-discovery", |fixture| {
            Arc::make_mut(&mut fixture.kinds).discovered_at = None;
        }),
    ];
    for (name, change) in waits {
        let text = page(name, change);
        for words in calm {
            assert!(!text.contains(words), "{name}, {words}: {text}");
        }
        assert!(text.contains("Lecture du cluster…"), "{name}: {text}");
    }
}

/// With many sources the sentence under the headline is still whole: what was read, then the
/// sources that fit, how many the others are and why. Where a time over a title of two lines
/// leaves one line, the count is in the tooltip only.
#[test]
fn the_line_of_what_was_not_read_is_never_cut() {
    let sources = [
        IssueSource::ExternalSecrets,
        IssueSource::SecretStores,
        IssueSource::Deployments,
        IssueSource::Nodes,
        IssueSource::PersistentVolumeClaims,
        IssueSource::Applications,
        IssueSource::Certificates,
    ];
    let small_and_old = |locale| match locale {
        Locale::Fr => "Impossible de lire les ExternalSecrets et 6 autres\u{a0}: accès refusé",
        Locale::De => "Nicht lesbar (Zugriff verweigert): ExternalSecrets und 6 weitere",
        Locale::Es => "No se puede leer los ExternalSecrets y 6 más: acceso denegado",
        Locale::Pt => "Não é possível ler os ExternalSecrets e mais 6: acesso negado",
        // Its title is on one line.
        Locale::En => {
            "1,426 Pods on 40 Nodes, none failing. \
             Can't read ExternalSecrets, SecretStores and 5 others: forbidden"
        }
    };
    for (locale, said) in [
        (
            Locale::Fr,
            "1\u{a0}426 Pods sur 40 Nodes, aucun en échec. \
             Impossible de lire les ExternalSecrets, les SecretStores et 5 autres\u{a0}: accès refusé",
        ),
        (
            Locale::De,
            "1.426 Pods auf 40 Nodes, keiner fehlerhaft. \
             Nicht lesbar (Zugriff verweigert): ExternalSecrets, SecretStores und 5 weitere",
        ),
        (
            Locale::Es,
            "1426 Pods en 40 Nodes, ninguno con errores. \
             No se puede leer los ExternalSecrets, los SecretStores y 5 más: acceso denegado",
        ),
        (
            Locale::Pt,
            "1.426 Pods em 40 Nodes, nenhum com falha. \
             Não é possível ler os ExternalSecrets, os SecretStores e mais 5: acesso negado",
        ),
        (Locale::En, small_and_old(Locale::En)),
    ] {
        for (window, old) in [("usual", false), ("small", false), ("small", true)] {
            let mut fixture = page_of(fleet::calm(40), Vec::new(), OverviewRange::Day);
            let list = fixture.data.issues.as_mut().expect("the issues");
            list.unreadable = sources.to_vec();
            if old {
                let summary = fixture.data.overview_summary.as_mut();
                summary.expect("a summary").pods.freshness = Freshness::PossiblyStale {
                    last_proof: fixture::NOW,
                };
            }
            let mut ui = overview_ui();
            if window == "small" {
                ui.window = SMALL;
            }
            let catalog = Catalog::french_utc().with_locale(locale);
            let name = format!("seven-{}-{window}-{old}", locale.code());
            let html = render_in(&name, fixture, ui, catalog);
            let line = between(&html, "class=\"hero-cause", "</p>");
            let said = if old { small_and_old(locale) } else { said };
            let drawn = text_of(line);
            // What is left of the tag comes before it.
            assert_eq!(drawn.rsplit('"').next(), Some(said), "{name}");
            assert!(line.contains("SecretStores"), "the tooltip has them all");
            assert!(line.contains("40 Nodes"), "and the count");
        }
    }
}

/// A source that was refused, or that failed, may hold problems: the headline says what was not
/// read, in the words of "Problèmes", and not that all is well.
#[test]
fn all_is_not_well_when_a_source_could_not_be_read() {
    type Change = fn(&mut IssueList, &mut OverviewSummary);
    let page = |name: &str, change: Change, ui: UiState| {
        let mut fixture = page_of(fleet::calm(40), Vec::new(), OverviewRange::Day);
        let list = fixture.data.issues.as_mut().expect("the issues");
        let summary = fixture.data.overview_summary.as_mut().expect("a summary");
        change(list, summary);
        render(name, fixture, ui)
    };
    let failed: Change = |list, _| list.failed = vec![IssueSource::Nodes];
    let refused: Change = |list, _| {
        list.unreadable = vec![IssueSource::Applications, IssueSource::Deployments];
        list.failed = vec![IssueSource::Nodes];
    };
    let summary: Change = |list, own| {
        list.failed = vec![IssueSource::Deployments];
        own.kinds.deployments = Reading::Failed {
            code: Code::WatchError,
            at: fixture::NOW,
        };
        own.warnings.freshness = Freshness::Forbidden { at: fixture::NOW };
    };
    let events: Change = |_, own| {
        own.warnings.freshness = Freshness::Untracked;
        own.warnings.failed = true;
    };
    let apps = "les Applications Argo CD, les Deployments";
    let cases = [
        ("failed", failed, "Impossible de lire les Nodes".to_string()),
        (
            "events-failed",
            events,
            "Impossible de lire les Events".to_string(),
        ),
        (
            "refused",
            refused,
            format!("Impossible de lire {apps}{NBSP}: accès refusé · et 1 autre"),
        ),
        (
            "events",
            summary,
            format!(
                "Impossible de lire les Events{NBSP}: accès refusé · \
                 Impossible de lire les Deployments"
            ),
        ),
    ];
    for (name, change, missing) in cases {
        for small in [false, true] {
            let mut ui = overview_ui();
            if small {
                ui.window = SMALL;
            }
            let html = page(name, change, ui);
            let text = text_of(&html);
            for wrong in [
                "Tout va bien",
                "Vérifié à",
                "0 problème",
                "Lecture du cluster",
            ] {
                assert!(!text.contains(wrong), "{name}, {wrong}: {text}");
            }
            assert!(!html.contains("class=\"hero calm"), "{name}: not in green");
            let title = between(&html, "<h2 ", ">");
            let said = "Rien ne requiert votre attention dans ce qui a pu être lu";
            assert!(title.contains(&format!("title=\"{said}\"")), "{title}");
            // What was read comes first.
            let cause = text_of(between(&html, "class=\"hero-cause", "</p>"));
            let both = format!("sur 40 Nodes, aucun en échec. {missing}");
            assert!(cause.ends_with(&both), "{name}: {cause}");
            if name == "refused" {
                let whole = format!(
                    "sur 40 Nodes, aucun en échec. Impossible de lire {apps}{NBSP}: accès refusé · \
                     Impossible de lire les Nodes\""
                );
                assert!(html.contains(&whole), "the tooltip has them all");
            }
            assert!(text.contains("Voir les Pods"), "{name}: {text}");
        }
    }
}

/// An account that reads the Pods of one namespace has their number, then what it may not read,
/// in every language. Where a list of Pods is missing too, their number would be a wrong one.
#[test]
fn an_account_that_reads_a_part_has_the_count_of_its_pods() {
    let page = |failed: Vec<IssueSource>| {
        let mut fleet = emptied(fleet::calm(1), 1);
        fleet.coverage = PodCoverage::Namespaces(1);
        fleet.counts = PodCounts {
            running: 1,
            ..PodCounts::default()
        };
        let mut fixture = page_of(fleet, Vec::new(), OverviewRange::Day);
        let list = fixture.data.issues.as_mut().expect("the issues");
        list.unreadable = vec![
            IssueSource::ExternalSecrets,
            IssueSource::SecretStores,
            IssueSource::Deployments,
            IssueSource::Nodes,
        ];
        list.failed = failed;
        fixture
    };
    let french = Catalog::french_utc();
    let cause = |name: &str, fixture: Fixture, locale: kd_catalog::Locale| {
        let catalog = french.clone().with_locale(locale);
        let html = render_in(name, fixture, overview_ui(), catalog);
        let cause = text_of(between(&html, "class=\"hero-cause", "</p>"));
        // What is left of the tag comes before it.
        cause.rsplit('"').next().unwrap_or_default().to_string()
    };
    use kd_catalog::Locale;
    for (locale, seen, missing) in [
        (
            Locale::Fr,
            "1 Pod dans 1 namespace visible, aucun en échec.",
            "Impossible de lire les ExternalSecrets, les SecretStores et 2 autres",
        ),
        (
            Locale::En,
            "1 Pod in 1 visible namespace, none failing.",
            "Can't read ExternalSecrets, SecretStores and 2 others",
        ),
        (
            Locale::Es,
            "1 Pod en 1 namespace visible, ninguno con errores.",
            "No se puede leer los ExternalSecrets, los SecretStores y 2 más",
        ),
        (
            Locale::De,
            "1 Pod in 1 sichtbaren Namespace, keiner fehlerhaft.",
            "Nicht lesbar (Zugriff verweigert): ExternalSecrets, SecretStores und 2 weitere",
        ),
        (
            Locale::Pt,
            "1 Pod em 1 namespace visível, nenhum com falha.",
            "Não é possível ler os ExternalSecrets, os SecretStores e mais 2",
        ),
    ] {
        let said = cause(&format!("part-{locale}"), page(Vec::new()), locale);
        assert!(said.starts_with(&format!("{seen} {missing}")), "{said}");
        let failed = vec![IssueSource::Pods];
        let said = cause(&format!("part-pods-{locale}"), page(failed), locale);
        assert!(!said.contains("1 Pod"), "{said}");
        let begin = missing.split(',').next().unwrap_or_default();
        assert!(said.starts_with(begin), "{said}");
    }
}

/// The problems are read from the Applications and the Certificates too, where the cluster
/// serves them. Elsewhere, or in a version that the app does not read, they never answer.
#[test]
fn all_is_well_once_the_add_ons_of_the_cluster_have_answered() {
    type Change = fn(&mut OverviewSummary);
    let page = |name: &str, change: Change, serve: &[(ResourceId, &str)]| {
        let mut fixture = page_of(fleet::calm(40), Vec::new(), OverviewRange::Day);
        change(fixture.data.overview_summary.as_mut().expect("a summary"));
        fixture::serve_add_ons(&mut fixture);
        let kinds = Arc::make_mut(&mut fixture.kinds);
        kinds.kinds.retain_mut(|kind| {
            let served = serve.iter().find(|(id, _)| *id == kind.id);
            if let Some((_, version)) = served {
                kind.version = version.to_string();
            }
            served.is_some() || !["argoproj.io", "cert-manager.io"].contains(&kind.group.as_str())
        });
        text_of(&render(name, fixture, overview_ui()))
    };
    let applications: Change = |own| own.kinds.applications = Reading::Pending;
    let certificates: Change = |own| own.kinds.certificates = Reading::Pending;
    let calm = ["Tout va bien", "Vérifié à", "0 problème"];
    for (name, change, id, read) in [
        (
            "applications",
            applications,
            argo::applications(),
            "v1alpha1",
        ),
        (
            "certificates",
            certificates,
            cert_manager::certificates(),
            "v1",
        ),
    ] {
        let text = page(&format!("waits-{name}"), change, &[(id, read)]);
        for words in calm {
            assert!(!text.contains(words), "{name}, {words}: {text}");
        }
        assert!(text.contains("Lecture du cluster…"), "{name}: {text}");
        for serve in [&[][..], &[(id, "v1beta1")]] {
            let text = page(&format!("without-{name}"), change, serve);
            for words in calm {
                assert!(text.contains(words), "{name}, {words}: {text}");
            }
        }
    }
}

#[test]
fn a_refused_reading_quotes_the_context_of_its_check() {
    let mut fixture = broken(40);
    fixture.status.connection.context = Some("it's prod".to_string());
    if let Some(summary) = fixture.data.overview_summary.as_mut() {
        summary.kinds.services = Reading::Forbidden {
            at: fixture::NOW - MINUTE,
        };
    }
    let html = render("services-refused", fixture, overview_ui());
    assert!(html.contains(&format!("Vue limitée{NBSP}: list refusé sur services")));
    assert!(
        html.contains(
            ">kubectl auth can-i list services --all-namespaces --context=&#39;it&#39;\\&#39;&#39;s prod&#39;<"
        ),
        "the context is quoted for the shell"
    );
}

#[test]
fn a_failed_reading_names_what_was_not_read() {
    let mut fixture = broken(40);
    if let Some(summary) = fixture.data.overview_summary.as_mut() {
        summary.kinds.services = Reading::Failed {
            code: Code::WatchError,
            at: fixture::NOW - MINUTE,
        };
    }
    let html = render("services-failed", fixture, overview_ui());
    let line = between(&html, "id=\"stop-last\"", "</section>");
    assert_eq!(
        count(line, ">Lecture impossible (Services), nouvel essai…<"),
        1,
        "{line}"
    );
    // The reason is one hover away.
    let why = "Lecture impossible (La surveillance des objets services a échoué), nouvel essai…";
    assert!(line.contains(&format!("title=\"{why}\"")), "{line}");

    // The Nodes have their own sentence, over the ones seen by their Pods.
    let mut seen = fleet::calm(40);
    seen.source = NodeSource::SeenByPods {
        why: NodesUnread::Failed(Code::WatchError),
    };
    let page = page_of(seen, Vec::new(), OverviewRange::Day);
    let text = text_of(&render("nodes-failed", page, overview_ui()));
    let said = "Nodes non lus (La surveillance des objets nodes a échoué).";
    assert!(text.contains(said), "{text}");
}

/// An account that may not list the Events: no count of them, which would be a zero nobody
/// read. What was counted before the refusal stays.
#[test]
fn refused_events_are_not_counted() {
    let page = |warnings: u32| {
        let mut fixture = broken(40);
        let at = fixture::NOW - MINUTE;
        let summary = fixture.data.overview_summary.as_mut().expect("a summary");
        summary.warnings.freshness = Freshness::Forbidden { at };
        summary.warnings.latest.clear();
        let series = fixture.data.overview_series.as_mut().expect("a history");
        for bucket in &mut series.buckets {
            bucket.warnings = 0;
        }
        series.buckets.last_mut().expect("a period").warnings = warnings;
        fixture
    };
    let text = text_of(&render("events-refused", page(0), overview_ui()));
    assert!(!text.contains("Warning Event"), "{text}");
    assert!(text.contains("redémarrage"), "the other lines stay: {text}");
    let text = text_of(&render("events-partly", page(3), overview_ui()));
    assert!(text.contains("3 Warning Events"), "{text}");
}

#[test]
fn an_offline_start_shows_the_cache_and_old_readings() {
    let offline = page_of(fleet::offline(40), Vec::new(), OverviewRange::Day);
    let html = render("offline", offline, overview_ui());
    assert!(html.contains("class=\"hero-kept\">cache 07:12<"));
    assert_eq!(
        count(&text_of(&html), "relevé à 07:12"),
        2,
        "the volumes, the Services"
    );

    // Nothing was checked now: the time of the cache stands alone.
    let mut calm = fleet::calm(40);
    calm.source = NodeSource::SeenByPods {
        why: NodesUnread::Offline,
    };
    // Nothing is being read: what was not read before does not come.
    for (name, unread) in [("offline-calm", false), ("offline-unread", true)] {
        let mut fixture = page_of(calm.clone(), Vec::new(), OverviewRange::Day);
        if unread {
            let summary = fixture.data.overview_summary.as_mut().expect("a summary");
            summary.kinds.deployments = Reading::Pending;
        }
        let html = render(name, fixture, overview_ui());
        assert!(html.contains(">Tout va bien<"), "{name}");
        assert!(html.contains("class=\"hero-kept\">cache 07:12<"));
        assert!(!html.contains("Vérifié à"), "{}", text_of(&html));
    }
}

#[test]
fn a_cluster_without_a_node_says_so() {
    let empty = page_of(fleet::empty(), Vec::new(), OverviewRange::Day);
    let html = render("no-node", empty, overview_ui());
    assert!(!html.contains("id=\"stop-cabinets\"") && !html.contains("id=\"stop-free\""));
    // Nothing is wrong: the headline says it, and the deck does not say it again.
    assert_eq!(count(&text_of(&html), "Ce cluster n'a aucun Node."), 1);
    assert!(!html.contains("0 Nodes, aucun en échec"));
}

/// The sheets are one: a short name of this page must not reach the lists and the Why, which
/// have a `.k` of their own (the label of a filter, the kind of an object).
#[test]
fn the_square_of_the_legend_is_of_this_page_only() {
    let sheet = include_str!("../../assets/overview.css");
    let bare = sheet.lines().find(|line| {
        let line = line.trim_start();
        line.starts_with(".k ") || line.starts_with(".k.") || line.starts_with(".k:")
    });
    assert_eq!(bare, None);
}

#[test]
fn the_page_waits_for_its_first_summary() {
    let html = render("waiting", fixture::screen_two(), overview_ui());
    assert!(text_of(between(&html, "<h2 ", "</h2>")).contains("Lecture"));
    for gone in [
        "id=\"stop-cabinets\"",
        "class=\"hero-acts\"",
        "class=\"lead-svg",
    ] {
        assert!(!html.contains(gone), "{gone}");
    }
}

#[test]
fn each_range_has_its_curves() {
    for (name, range) in [("hour", OverviewRange::Hour), ("week", OverviewRange::Week)] {
        let (fleet, issues) = fleet::with_issues(500);
        let mut ui = overview_ui();
        ui.overview.range = range;
        let html = render(name, page_of(fleet, issues, range), ui);
        assert!(html.contains("class=\"threads"), "{name}");
        assert!(html.contains("aria-checked=\"true\""), "{name}");
    }
}

/// Two sentences have the width of the headline and not the one of a cause alone. The one of
/// 123 Pods, in Portuguese, has one line of it and would lose its last letters in the other.
/// Only a long one moves the title up, for its second line.
#[test]
fn what_was_read_then_what_was_not_has_the_whole_width() {
    let catalog = Catalog::french_utc().with_locale(kd_catalog::Locale::Pt);
    for (running, long) in [(1, false), (123, false), (123_456, true)] {
        let mut fleet = emptied(fleet::calm(1), 1);
        fleet.counts = PodCounts {
            running,
            ..PodCounts::default()
        };
        let mut fixture = page_of(fleet, Vec::new(), OverviewRange::Day);
        let list = fixture.data.issues.as_mut().expect("the issues");
        list.failed = vec![IssueSource::PersistentVolumeClaims];
        let name = format!("part-{running}");
        let html = render_in(&name, fixture, overview_ui(), catalog.clone());
        let hero = between(&html, "class=\"hero ", "\"");
        let words: Vec<&str> = hero.split(' ').collect();
        assert!(words.contains(&"partly"), "{running}: {hero}");
        assert_eq!(words.contains(&"long"), long, "{running}: {hero}");
    }
}
