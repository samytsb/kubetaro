//! The page "What changed" on screen, rendered headless with dioxus-ssr: its rows by day,
//! the times nobody watched, its tabs, the page around a failure and the links that lead to
//! it (J1 to J7 of `docs/behaviour.md`).
//!
//! With `KD_DIOXUS_DUMP_DIR` the pages are written, in both lights.

use dioxus::prelude::*;
use kd_api::changes::{ChangeGroup, ChangeLine, ChangeList, ChangeRange};
use kd_api::detail::{DetailStatus, DetailTab};
use kd_api::issues::IssueSource;
use kd_api::rows::Severity;
use kd_catalog::{Catalog, Locale};
use kd_tokens::room::Light;
use kd_ui_dioxus::fixture::changes::{
    api_failure, around_list, at, change_list, changes_ui, changes_view,
};
use kd_ui_dioxus::fixture::fleet::dump_page_at;
use kd_ui_dioxus::fixture::{
    detail_fixture, detail_pod, detail_ui, issues_ui, issues_view, pod_detail,
};
use kd_ui_dioxus::source::{Fixture, Source};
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
    assert!(!html.contains("changes."), "{name} shows the key of a text");
    dump_page_at(name, &html, &catalog, window);
    html
}

/// The page `name` in French, in both lights, with plain spaces.
fn page(name: &str, fixture: impl Fn() -> Fixture, ui: &UiState) -> String {
    let mut night = ui.clone();
    night.light.system = Light::Night;
    render_in(
        &format!("{name}-night"),
        fixture(),
        night,
        Locale::Fr,
        WINDOW,
    );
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

#[test]
fn the_page_tells_what_happened_the_last_first() {
    let html = page(
        "changes",
        || changes_view(Some(change_list())),
        &changes_ui(),
    );
    let page = center(&html);
    in_order(
        &text(page),
        &[
            "1 h",
            "24 h",
            "7 jours",
            "Aujourd'hui 14",
            "14:06",
            "db",
            "n'est plus prêt",
            "SecretSyncedError",
            "14:04",
            "api",
            "3 Pods en échec",
            "CrashLoopBackOff",
            "Deployment",
            "checkout",
            "14:02",
            "passe à la version 12",
            "2.4.0",
            "avant",
            "2.3.9",
            "avant 13:38",
            "12:10 à 13:38",
            "rien n'a été vu",
            "24/12 19:20 à 08:52",
            "Hier, jeudi 24 décembre 4",
            "3 ConfigMaps",
            "Suivi depuis le 24 décembre à 15:10",
        ],
    );
    // One current row, one start and one end of the line of time.
    for class in ["chg-row on", " first", " last"] {
        assert_eq!(page.matches(class).count(), 1, "{class}");
    }
    assert_eq!(page.matches("class=\"chg-gap\"").count(), 2);
    // The tabs count what they hold.
    in_order(
        &text(&html),
        &[
            "Tout 18",
            "Versions 5",
            "Argo CD 2",
            "Pods 5",
            "Configuration 6",
        ],
    );
}

#[test]
fn a_tab_shows_its_changes_and_the_gaps() {
    let mut ui = changes_ui();
    ui.changes.tab = Some(ChangeGroup::ArgoCd);
    let html = page("changes-argo", || changes_view(Some(change_list())), &ui);
    let page = center(&html);
    assert_eq!(page.matches("class=\"chg-row").count(), 2);
    assert_eq!(page.matches("class=\"chg-gap\"").count(), 2);
    in_order(
        &text(page),
        &["checkout", "synchronisée", "ingest", "synchro en échec"],
    );
}

/// Around a failure: its token in place of the period and of the namespaces, no tab, its
/// row current, the time covered, and the way to the whole page.
#[test]
fn the_page_around_a_failure_shows_what_came_just_before() {
    let mut ui = changes_ui();
    ui.changes.focus = Some(api_failure());
    let html = page("changes-around", || changes_view(Some(around_list())), &ui);
    let page = center(&html);
    let words = text(page);
    in_order(
        &words,
        &[
            "Autour de",
            "api en échec à 14:04",
            "db",
            "api",
            "3 Pods en échec",
            "passe à la version 12",
            "De 13:04 à 14:06, dans checkout.",
            "Voir tout ce qui a changé",
        ],
    );
    assert!(!words.contains("7 jours"), "no period: {words}");
    assert!(!html.contains("class=\"vtabs\""), "no tab");
    let current = page.find("chg-row on").expect("a current row");
    assert!(text(&page[current..]).contains("3 Pods en échec"));
}

/// Nothing is said to be calm before the first list, nor of a time that was not watched.
#[test]
fn an_empty_page_never_says_more_than_what_was_seen() {
    let html = page("changes-wait", || changes_view(None), &changes_ui());
    let waiting = text(center(&html));
    assert!(center(&html).contains("aria-busy=\"true\""));
    assert!(!waiting.contains("Rien"), "{waiting}");

    let empty = |followed: Option<i64>| {
        let mut list = change_list();
        list.lines.clear();
        list.followed_since = followed;
        list
    };
    let html = page(
        "changes-new",
        || changes_view(Some(empty(Some(at(0, 13, 50))))),
        &changes_ui(),
    );
    let new = text(center(&html));
    in_order(
        &new,
        &["Aucun changement vu pour le moment", "Suivi depuis 13:50"],
    );
    let html = page(
        "changes-calm",
        || changes_view(Some(empty(None))),
        &changes_ui(),
    );
    assert!(text(center(&html)).contains("Rien n'a changé depuis 24 heures"));
}

/// A source the account may not read is said, and one whose reading failed: what it holds is not
/// seen.
#[test]
fn a_source_that_was_not_read_is_said() {
    let refused = || {
        let mut fixture = changes_view(Some(change_list()));
        if let Some(issues) = &mut fixture.data.issues {
            issues.unreadable = vec![IssueSource::Applications, IssueSource::Nodes];
            issues.failed = vec![IssueSource::Deployments, IssueSource::Certificates];
        }
        fixture
    };
    let html = page("changes-refused", refused, &changes_ui());
    let page = center(&html);
    let quiet = &page[page.find("iquiet").expect("the line")..];
    for line in [
        "Impossible de lire les Applications Argo CD : accès refusé",
        "Impossible de lire les Deployments",
    ] {
        assert!(quiet.contains(&format!("<span>{line}</span>")), "{quiet}");
    }
    assert_eq!(
        quiet[..quiet.find("chg-start").expect("the end")]
            .matches("<p>")
            .count(),
        2,
        "the Nodes and the Certificates are not of this page"
    );
}

/// "What changed just before" is in the pane of a problem.
#[test]
fn a_problem_leads_to_what_changed_before_it() {
    let html = page("changes-from-issue", issues_view, &issues_ui());
    assert_eq!(
        html.matches("Ce qui a changé juste avant").count(),
        1,
        "one link"
    );
}

#[test]
fn every_language_and_a_small_window_draw_the_page() {
    for locale in Locale::ALL {
        let name = format!("changes-small-{}", locale.code());
        let fixture = changes_view(Some(change_list()));
        let html = render_in(&name, fixture, changes_ui(), locale, SMALL);
        assert_eq!(center(&html).matches("class=\"chg-row").count(), 18);
    }
}

/// The longest page the host gives ([`kd_api::changes`] cuts it at 1 000 rows) is drawn
/// whole, and well under the second between two clocks. The time is checked in a release
/// build only (`cargo test --release --test app changes::`): a debug build on a shared
/// machine says nothing of it.
#[test]
fn a_full_page_is_drawn_quickly() {
    let mut list: ChangeList = change_list();
    list.query.range = ChangeRange::Week;
    list.cut = true;
    let row = list.lines[1].clone();
    list.lines = (0..1_000)
        .map(|index: u64| {
            let mut line = row.clone();
            if let ChangeLine::Change(change) = &mut line {
                change.id.record = 1_000 + index;
                change.at -= i64::try_from(index).expect("small") * 60_000;
            }
            line
        })
        .collect();
    let context = AppContext {
        source: Source::fixture(changes_view(Some(list))),
        catalog: Catalog::french_utc(),
        preferences: None,
        initial: changes_ui(),
        downloads: None,
    };
    let mut dom = VirtualDom::new(App).with_root_context(context);
    dom.rebuild_in_place();
    let start = std::time::Instant::now();
    dom.mark_all_dirty();
    dom.render_immediate_to_vec();
    let took = start.elapsed();
    println!("1000 rows drawn again in {took:?}");
    let html = dioxus_ssr::render(&dom);
    assert_eq!(html.matches("class=\"chg-row").count(), 1_000);
    if cfg!(not(debug_assertions)) {
        assert!(took.as_millis() < 1_000, "{took:?}");
    }
}

/// The Overview of an object that fails has the link too, and one that is well has not.
#[test]
fn only_an_object_that_fails_leads_to_what_changed_before_it() {
    let ui = detail_ui(detail_pod(), DetailTab::Overview);
    let html = page("changes-from-detail", || detail_fixture(pod_detail()), &ui);
    assert_eq!(html.matches("Ce qui a changé juste avant").count(), 1);

    let well = || {
        let mut detail = pod_detail();
        let DetailStatus::Pod { severity, .. } = &mut detail.header.status else {
            panic!("a Pod");
        };
        *severity = Severity::Healthy;
        detail_fixture(detail)
    };
    let html = page("changes-well", well, &ui);
    assert!(!html.contains("Ce qui a changé juste avant"));
}
