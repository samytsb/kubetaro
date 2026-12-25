//! The newer versions of the app in the sidebar foot, rendered headless with dioxus-ssr (N1
//! of `docs/behaviour.md`): the switch of the "⋯" menu, the notice and what they do. When a
//! request leaves, and what is kept of the answer, is tested in kd-shell (`new_version`).
//!
//! With `KD_DIOXUS_DUMP_DIR` the pages are written, in both lights.

use dioxus::prelude::*;

use kd_catalog::new_version::keys;
use kd_catalog::{Catalog, Locale};
use kd_shell::new_version::Version;
use kd_shell::settings::SidebarPref;
use kd_tokens::room::Light;
use kd_ui_dioxus::fixture::fleet::dump_page_at;
use kd_ui_dioxus::fixture::issues_view;
use kd_ui_dioxus::frame::SidebarFold;
use kd_ui_dioxus::new_version::NewVersionUi;
use kd_ui_dioxus::source::Source;
use kd_ui_dioxus::state::{Screen, UiState, WindowSize};
use kd_ui_dioxus::ui::{App, AppContext};

const WINDOW: WindowSize = WindowSize {
    width: 1100.0,
    height: 700.0,
};

const PAGE: &str = "https://github.com/samytsb/kubetaro/releases/tag/v0.5.0";

/// The state of a window with the open sidebar, where 0.5.0 shows.
fn with_notice(locale: Locale) -> UiState {
    UiState {
        screen: Screen::Issues,
        window: WINDOW,
        language: locale,
        fold: SidebarFold::Open,
        new_version: NewVersionUi {
            on: Some(true),
            shown: Version::parse("0.5.0"),
        },
        ..UiState::default()
    }
}

/// The same with the "⋯" menu open and no notice; the switches as given.
fn with_menu(notifications: Option<bool>, on: Option<bool>, locale: Locale) -> UiState {
    UiState {
        more_menu: true,
        notifications,
        new_version: NewVersionUi { on, shown: None },
        ..with_notice(locale)
    }
}

fn render(name: &str, ui: UiState) -> String {
    let catalog = Catalog::french_utc().with_locale(ui.language);
    let context = AppContext {
        source: Source::fixture(issues_view()),
        catalog: catalog.clone(),
        preferences: None,
        initial: ui,
        downloads: None,
    };
    let mut dom = VirtualDom::new(App).with_root_context(context);
    dom.rebuild_in_place();
    let html = dioxus_ssr::render(&dom);
    assert!(
        !html.contains("new_version."),
        "{name} shows the key of a text"
    );
    dump_page_at(name, &html, &catalog, WINDOW);
    html
}

/// Text as dioxus-ssr writes it in the page.
fn esc(text: &str) -> String {
    text.replace('&', "&#38;")
        .replace('\'', "&#39;")
        .replace('"', "&#34;")
}

/// The part of `html` from `start` to the first `end` after it.
fn part<'a>(html: &'a str, start: &str, end: &str) -> &'a str {
    let from = html.find(start).expect("the part");
    let to = html[from..].find(end).expect("its end");
    &html[from..from + to]
}

fn menu(html: &str) -> &str {
    part(html, "class=\"chooser more-menu", "</ul>")
}

/// The notice, up to the connection.
fn notice(html: &str) -> &str {
    part(html, "class=\"version\"", "class=\"foot-row\"")
}

#[test]
fn the_switch_says_what_it_does_and_follows_the_one_of_the_notifications() {
    let off = render(
        "new-version-off",
        with_menu(Some(true), Some(false), Locale::Fr),
    );
    let off = menu(&off);
    assert_eq!(off.matches("<button").count(), 6);
    let at = |needle: &str| off.find(needle).expect("an item");
    assert!(at("Notifier les nouveaux problèmes") < at("Signaler les nouvelles versions"));
    assert!(off.contains("Demande la dernière à GitHub, une fois par jour au plus"));
    let switch = part(off, "version-switch", "</button>");
    assert!(switch.contains("role=\"menuitemcheckbox\" aria-checked=\"false\""));
    assert!(!switch.contains("box on"));

    let on = with_menu(Some(false), Some(true), Locale::Fr);
    let html = render("new-version-on", on.clone());
    let switch = part(menu(&html), "version-switch", "</button>");
    assert!(switch.contains("aria-checked=\"true\""), "{switch}");
    assert!(switch.contains("class=\"box on\""));
    let mut night = on;
    night.light.chosen = Some(Light::Night);
    render("new-version-on-night", night);
}

/// Linux and Windows have no notification: the switch is there all the same. Without
/// preferences there is none: no request may leave without its date kept.
#[test]
fn the_switch_does_not_need_the_notifications_but_a_file_to_write() {
    let html = render(
        "new-version-alone",
        with_menu(None, Some(false), Locale::En),
    );
    assert_eq!(menu(&html).matches("<button").count(), 5);
    assert!(menu(&html).contains("Tell me about new versions"));
    let html = render("new-version-none", with_menu(None, None, Locale::En));
    assert_eq!(menu(&html).matches("<button").count(), 4);
}

/// One line, one button to the page of that version, one cross.
#[test]
fn a_newer_version_shows_with_one_button_and_one_cross() {
    let html = render("new-version-notice", with_notice(Locale::Fr));
    let shown = notice(&html);
    assert!(shown.contains("Kubetaro 0.5.0 est sorti"), "{shown}");
    assert_eq!(shown.matches("<a ").count(), 1);
    assert!(shown.contains(&format!("href=\"{PAGE}\"")), "{shown}");
    assert!(shown.contains("Voir les nouveautés"));
    assert_eq!(shown.matches("<button").count(), 1);
    assert!(shown.contains("aria-label=\"Ne plus afficher la 0.5.0\""));
    let mut night = with_notice(Locale::Fr);
    night.light.chosen = Some(Light::Night);
    render("new-version-notice-night", night);
}

/// The rail keeps the button and the cross; the words are in the tooltip.
#[test]
fn the_rail_shows_an_icon_and_the_cross() {
    let mut ui = with_notice(Locale::Fr);
    ui.fold = SidebarFold::of(Some(SidebarPref::Folded));
    let html = render("new-version-rail", ui);
    let shown = notice(&html);
    assert!(shown.contains(&format!("href=\"{PAGE}\"")), "{shown}");
    assert!(
        shown
            .contains("<span class=\"said\">Kubetaro 0.5.0 est sorti · Voir les nouveautés</span>"),
        "{shown}"
    );
    assert_eq!(shown.matches("<button").count(), 1);
}

#[test]
fn nothing_shows_without_a_newer_version() {
    let mut ui = with_notice(Locale::Fr);
    ui.new_version.shown = None;
    let html = render("new-version-quiet", ui);
    assert!(!html.contains("class=\"version\""));
    assert!(!html.contains("github.com"));
}

#[test]
fn the_words_exist_in_every_language() {
    for locale in Locale::ALL {
        let catalog = Catalog::english_utc().with_locale(locale);
        let code = locale.code();
        let html = render(
            &format!("new-version-menu-{code}"),
            with_menu(Some(true), Some(true), locale),
        );
        for key in [keys::SWITCH, keys::SWITCH_HINT] {
            let text = catalog.text(key);
            assert!(menu(&html).contains(&esc(&text)), "{code}: {text}");
        }
        let html = render(&format!("new-version-notice-{code}"), with_notice(locale));
        let version = [("version", "0.5.0")];
        for text in [
            catalog.text_with(keys::OUT, &version),
            catalog.text(keys::PAGE),
            catalog.text_with(keys::DISMISS, &version),
        ] {
            assert!(notice(&html).contains(&esc(&text)), "{code}: {text}");
        }
    }
}
