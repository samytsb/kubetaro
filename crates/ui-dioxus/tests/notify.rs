//! The switch of the notifications in the "⋯" menu of the sidebar foot, rendered headless
//! with dioxus-ssr (I8 of `docs/behaviour.md`). What a notification says is tested in
//! `src/notify.rs`, the rule in kd-shell (`issue_news`).
//!
//! With `KD_DIOXUS_DUMP_DIR` the pages are written, in both lights.

use dioxus::prelude::*;

use kd_catalog::notify::keys;
use kd_catalog::{Catalog, Locale};
use kd_shell::settings::SidebarPref;
use kd_tokens::room::Light;
use kd_ui_dioxus::fixture::fleet::dump_page_at;
use kd_ui_dioxus::fixture::issues_view;
use kd_ui_dioxus::frame::SidebarFold;
use kd_ui_dioxus::source::Source;
use kd_ui_dioxus::state::{Screen, UiState, WindowSize};
use kd_ui_dioxus::ui::{App, AppContext};

const WINDOW: WindowSize = WindowSize {
    width: 1100.0,
    height: 700.0,
};

/// The page with the "⋯" menu open; `notifications` as [`UiState::notifications`].
fn render(name: &str, notifications: Option<bool>, locale: Locale, fold: SidebarFold) -> String {
    render_in(name, notifications, locale, fold, None)
}

fn render_in(
    name: &str,
    notifications: Option<bool>,
    locale: Locale,
    fold: SidebarFold,
    light: Option<Light>,
) -> String {
    let catalog = Catalog::french_utc().with_locale(locale);
    let mut ui = UiState {
        screen: Screen::Issues,
        window: WINDOW,
        language: locale,
        more_menu: true,
        notifications,
        fold,
        ..UiState::default()
    };
    ui.light.chosen = light;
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
    assert!(!html.contains("notify."), "{name} shows the key of a text");
    dump_page_at(name, &html, &catalog, WINDOW);
    html
}

/// The menu of `html`.
fn menu(html: &str) -> &str {
    let start = html.find("class=\"chooser more-menu").expect("the menu");
    let end = html[start..].find("</ul>").expect("its end");
    &html[start..start + end]
}

#[test]
fn the_switch_is_the_last_item_and_says_whether_it_is_on() {
    let open = SidebarFold::Open;
    let off = render("notify-off", Some(false), Locale::Fr, open);
    let off = menu(&off);
    assert_eq!(off.matches("<button").count(), 4);
    let at = |needle: &str| off.find(needle).expect("an item");
    assert!(at("Créer depuis un YAML…") < at("Rapport de diagnostic…"));
    assert!(at("Rapport de diagnostic…") < at("Notifier les nouveaux problèmes"));
    assert!(
        off.contains("role=\"menuitemcheckbox\" aria-checked=\"false\""),
        "{off}"
    );
    assert!(!off.contains("box on"));

    let on = render("notify-on", Some(true), Locale::Fr, open);
    let on = menu(&on);
    assert!(
        on.contains("role=\"menuitemcheckbox\" aria-checked=\"true\""),
        "{on}"
    );
    assert!(on.contains("class=\"box on\""));
    let night = Some(Light::Night);
    let night = render_in("notify-on-night", Some(true), Locale::Fr, open, night);
    assert!(menu(&night).contains("class=\"box on\""));
}

/// A system without notifications has the three items that open something, and nothing about
/// them.
#[test]
fn there_is_no_switch_where_the_system_shows_no_notification() {
    let html = render("notify-none", None, Locale::Fr, SidebarFold::Open);
    assert_eq!(menu(&html).matches("<button").count(), 3);
    assert!(!html.contains("menuitemcheckbox"));
}

#[test]
fn the_switch_has_its_words_in_every_language_and_in_the_rail() {
    for locale in Locale::ALL {
        let label = Catalog::english_utc()
            .with_locale(locale)
            .text(keys::SWITCH);
        let name = format!("notify-{}", locale.code());
        let html = render(&name, Some(true), locale, SidebarFold::Open);
        assert!(menu(&html).contains(&label), "{label}");
    }
    let rail = SidebarFold::of(Some(SidebarPref::Folded));
    let html = render("notify-rail", Some(true), Locale::Fr, rail);
    assert!(menu(&html).contains("Notifier les nouveaux problèmes"));
}
