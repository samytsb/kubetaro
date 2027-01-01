//! The keycaps of the pages on a PC keyboard (K6): names, in the language of the app, and no
//! sign of an Apple keyboard anywhere.

use dioxus::prelude::*;
use kd_api::detail::DetailTab;
use kd_catalog::{Catalog, Locale};
use kd_ui_dioxus::fixture::{self, fleet::dump_page};
use kd_ui_dioxus::keycaps::Keyboard;
use kd_ui_dioxus::keys::open_picker;
use kd_ui_dioxus::palette::{PaletteMode, open_palette};
use kd_ui_dioxus::source::{Fixture, Source};
use kd_ui_dioxus::state::{Screen, UiState};
use kd_ui_dioxus::ui::{App, AppContext};

fn render(name: &str, fixture: Fixture, ui: UiState, locale: Locale) -> String {
    let catalog = Catalog::french_utc().with_locale(locale);
    let mut dom = VirtualDom::new(App).with_root_context(AppContext {
        source: Source::fixture(fixture),
        catalog: catalog.clone(),
        preferences: None,
        initial: UiState {
            keyboard: Keyboard::Pc,
            ..ui
        },
        downloads: None,
    });
    dom.rebuild_in_place();
    let html = dioxus_ssr::render(&dom);
    dump_page(&format!("pc-{name}-{}", locale.code()), &html, &catalog);
    html
}

/// The pages with a keycap that a PC keyboard writes in its own way.
fn pages() -> Vec<(&'static str, Fixture, UiState)> {
    let with = |change: fn(&mut UiState)| {
        let mut ui = UiState::default();
        change(&mut ui);
        ui
    };
    let argo = || fixture::argo::fixture(fixture::argo::depth());
    vec![
        ("list", fixture::screen_two(), UiState::default()),
        (
            "detail",
            fixture::detail_fixture(fixture::pod_detail()),
            fixture::detail_ui(fixture::detail_pod(), DetailTab::Overview),
        ),
        (
            "why",
            fixture::detail_fixture(fixture::pod_detail()),
            fixture::detail_ui(fixture::detail_pod(), DetailTab::Why),
        ),
        (
            "group",
            fixture::group::pods(&fixture::group::checked_pods(), 0),
            fixture::group::pods_ui(),
        ),
        (
            "palette",
            argo(),
            with(|ui| {
                let _ = open_palette(ui, PaletteMode::Search);
            }),
        ),
        (
            "palette-object",
            argo(),
            with(|ui| {
                let _ = open_palette(ui, PaletteMode::Search);
                kd_ui_dioxus::palette::set_query(ui, "a".to_string());
            }),
        ),
        (
            "picker",
            fixture::screen_two(),
            with(|ui| {
                let _ = open_picker(ui, None);
            }),
        ),
        (
            "sheet",
            fixture::screen_two(),
            with(|ui| ui.shortcuts_open = true),
        ),
        (
            "forwards",
            fixture::screen_two(),
            with(|ui| ui.show_screen(Screen::PortForwards)),
        ),
        (
            "clusters",
            fixture::clusters::fixture(true),
            fixture::clusters::ui_of(&[], Default::default()),
        ),
    ]
}

#[test]
fn a_pc_keyboard_has_no_sign_of_an_apple_one() {
    for locale in Locale::ALL {
        for (name, fixture, ui) in pages() {
            let html = render(name, fixture, ui, locale);
            let signs: Vec<char> = html
                .chars()
                .filter(|sign| "⌘⇧⌫↵↩⇥".contains(*sign))
                .collect();
            assert!(signs.is_empty(), "{name} in {locale:?}: {signs:?}");
        }
    }
}

/// The names, and how a press of two keys is written: in one cap on a button, with a cap for
/// each key in the palette and in the sheet.
#[test]
fn the_caps_of_a_pc_keyboard_are_names_in_the_language_of_the_app() {
    let page = |name: &str, locale: Locale| {
        let (name, fixture, ui) = pages()
            .into_iter()
            .find(|(page, _, _)| *page == name)
            .expect("a page");
        render(name, fixture, ui, locale)
    };
    let caps = |names: &[&str]| -> String {
        names
            .iter()
            .map(|name| format!("<span class=\"kbd\">{name}</span>"))
            .collect()
    };
    let french = page("detail", Locale::Fr);
    for one in ["Ctrl+K", "Ctrl+J", "Ctrl+E", "Ctrl+Suppr", "Maj+F"] {
        assert!(french.contains(&caps(&[one])), "{one}");
    }
    let list = page("list", Locale::Fr);
    assert!(list.contains("Choisir les namespaces (Ctrl+Maj+N)"));
    let german = page("detail", Locale::De);
    for one in ["Strg+K", "Strg+Entf", "Umschalt+F"] {
        assert!(german.contains(&caps(&[one])), "{one}");
    }
    let sheet = page("sheet", Locale::Fr);
    for many in [
        &["Ctrl", "Maj", "N"][..],
        &["Ctrl", "Suppr"][..],
        &["Entrée"][..],
        &["Maj", "↑"][..],
    ] {
        assert!(sheet.contains(&caps(many)), "{many:?}");
    }
    // Where a key works is a word after the name of what it does.
    assert!(sheet.contains(" <span class=\"ptag\">pas sur Problèmes<"));
    let palette = page("palette-object", Locale::En);
    assert!(palette.contains(&caps(&["Ctrl", "Enter"])));
}
