//! The shortcuts sheet (`?`, Triage frame A5), drawn from the one table of
//! [`crate::shortcuts::COLUMNS`]: about 860 px wide, centred on the window, on `--pop`
//! over the scrim. The header (keyboard icon, "Raccourcis clavier", "fermer esc" on
//! the right), three columns of titled groups (a group may say where its keys work
//! under its title; each line: what it does, then its keycaps, "puis" in a sequence,
//! "ou" between two sets), and the note on the protected actions under them, with the
//! lock.

use dioxus::prelude::*;
use kd_catalog::keys;
use kd_catalog::overview::keys as ov_keys;

use super::{View, icons};
use crate::shortcuts::{COLUMNS, Group, Keys, Label, Shortcut, Stroke, close_sheet};
use crate::state::Screen;

/// The text of a label.
fn label_text(view: &View, label: Label) -> String {
    let catalog = view.catalog();
    match label {
        Label::Text(key) => catalog.text(key),
        Label::GoTo(screen) => {
            let name = match screen {
                Screen::Overview => catalog.text(ov_keys::NAV),
                screen => super::mainbar::screen_title(view, screen),
            };
            catalog.text_with(keys::SHORTCUTS_GO_TO, &[("screen", &name)])
        }
        Label::Tab(tab) => catalog.detail_tab(tab),
    }
}

/// The keycaps of some strokes, keyed from `start`.
fn caps(view: &View, strokes: &[Stroke], start: usize, upper: bool) -> Vec<Element> {
    let mut items = Vec::new();
    let mut position = start;
    for stroke in strokes {
        for cap in view.caps(*stroke) {
            let cap = if upper { cap.to_uppercase() } else { cap };
            items.push(rsx! {
                span { key: "{position}", class: "kbd", "{cap}" }
            });
            position += 1;
        }
    }
    items
}

/// The keys of a line: keycaps, with "puis" or "ou" between them.
fn keys_element(view: &View, keys: Keys) -> Element {
    let catalog = view.catalog();
    let items: Vec<Element> = match keys {
        Keys::One(stroke) => caps(view, &[stroke], 0, false),
        Keys::Each(strokes) => caps(view, strokes, 0, false),
        Keys::Then(first, second) => {
            let then = catalog.text(keys::SHORTCUTS_THEN);
            let mut items = caps(view, &[first], 0, true);
            let sep = "sep";
            items.push(rsx! {
                span { key: "{sep}", class: "sep", "{then}" }
            });
            items.extend(caps(view, &[second], 10, true));
            items
        }
        // "1 … 4": the first and the last key of the run.
        Keys::Span(strokes) => {
            let mut items = caps(view, &strokes[..strokes.len().min(1)], 0, false);
            if let Some(last) = strokes.get(1..).and_then(<[_]>::last) {
                let sep = "sep";
                items.push(rsx! {
                    span { key: "{sep}", class: "sep", "…" }
                });
                items.extend(caps(view, &[*last], 10, false));
            }
            items
        }
        Keys::Or(first, second) => {
            let or = catalog.text(keys::SHORTCUTS_OR);
            let mut items = caps(view, first, 0, false);
            let sep = "sep";
            items.push(rsx! {
                span { key: "{sep}", class: "sep", "{or}" }
            });
            items.extend(caps(view, second, 10, false));
            items
        }
    };
    rsx! {
        span { class: "keys", {items.into_iter()} }
    }
}

/// One line.
fn line(view: &View, shortcut: &Shortcut, position: usize) -> Element {
    let label = label_text(view, shortcut.label);
    // "protégé", or where the keys work when narrower than the group.
    let tag = if shortcut.protected {
        Some(view.catalog().text(keys::SHORTCUTS_PROTECTED))
    } else {
        shortcut.tag.map(|key| view.catalog().text(key))
    };
    rsx! {
        div { key: "{position}", class: "sk", role: "listitem",
            span { class: "label",
                "{label}"
                if let Some(tag) = tag {
                    span { class: "ptag", "{tag}" }
                }
            }
            {keys_element(view, shortcut.keys)}
        }
    }
}

/// One titled group.
fn group(view: &View, group: &Group, position: usize) -> Element {
    let title = label_text(view, group.title);
    let hint = group.hint.map(|key| view.catalog().text(key));
    let lines: Vec<Element> = group
        .shortcuts
        .iter()
        .enumerate()
        .map(|(index, shortcut)| line(view, shortcut, index))
        .collect();
    rsx! {
        div { key: "{position}", class: "sheet-group",
            h3 { class: "sheet-gt", "{title}" }
            if let Some(hint) = hint {
                p { class: "sheet-hint", "{hint}" }
            }
            div { role: "list", {lines.into_iter()} }
        }
    }
}

/// The sheet, when open: its scrim and its panel.
pub fn render(view: &View) -> Element {
    let catalog = view.catalog();
    let title = catalog.text(keys::SHORTCUTS_TITLE);
    let close = catalog.text(keys::SHORTCUTS_CLOSE);
    let escape = view.cap(Stroke::Escape);
    let note = catalog.text(keys::SHORTCUTS_NOTE);
    let columns: Vec<Element> = COLUMNS
        .iter()
        .enumerate()
        .map(|(index, groups)| {
            let groups: Vec<Element> = groups
                .iter()
                .enumerate()
                .map(|(position, item)| group(view, item, position))
                .collect();
            rsx! {
                div { key: "{index}", class: "sheet-col", {groups.into_iter()} }
            }
        })
        .collect();
    let scrim_view = view.clone();
    let mut handle = view.handles.sheet;
    rsx! {
        div {
            class: "modal-scrim",
            "aria-hidden": "true",
            onclick: move |_| scrim_view.update(close_sheet),
        }
        div {
            class: "sheet on-slab",
            role: "dialog",
            "aria-modal": "true",
            "aria-label": "{title}",
            tabindex: "-1",
            onmounted: move |event| {
                let element = event.data();
                handle.set(Some(element.clone()));
                spawn(async move {
                    let _ = element.set_focus(true).await;
                });
            },
            div { class: "sheet-h",
                {icons::keyboard(18)}
                h2 { "{title}" }
                span { class: "close",
                    "{close}"
                    span { class: "kbd", "{escape}" }
                }
            }
            div { class: "sheet-cols", {columns.into_iter()} }
            p { class: "sheet-note",
                {icons::lock(14)}
                "{note}"
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use kd_catalog::Catalog;

    use super::*;
    use crate::source::Source;
    use crate::state::UiState;
    use crate::ui::{App, AppContext};

    /// The app with the sheet open, in French.
    fn sheet() -> String {
        let mut dom = VirtualDom::new(App).with_root_context(AppContext {
            source: Source::fixture(crate::fixture::screen_two()),
            catalog: Catalog::french_utc(),
            preferences: None,
            initial: UiState {
                shortcuts_open: true,
                ..UiState::default()
            },
            downloads: None,
        });
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    /// One item of a list for a screen reader: what the line does, then its keys. A plain
    /// line of a flex box would give it the keys alone.
    #[test]
    fn each_line_says_what_it_does_with_its_keys() {
        let html = sheet();
        let columns = &html[html.find("sheet-cols").expect("the columns")..];
        let columns = &columns[..columns.find("sheet-note").expect("the note")];
        let lines: Vec<&str> = columns
            .split("<div class=\"sk\" role=\"listitem\">")
            .skip(1)
            .collect();
        let groups: Vec<&Group> = COLUMNS.iter().flat_map(|groups| groups.iter()).collect();
        let count: usize = groups.iter().map(|group| group.shortcuts.len()).sum();
        assert_eq!(lines.len(), count);
        for line in lines {
            assert!(line.starts_with("<span class=\"label\">"), "{line}");
            assert!(line.contains("class=\"kbd\""), "{line}");
        }
        assert_eq!(columns.matches("role=\"list\"").count(), groups.len());
    }

    /// The header and the lines write Escape the same way.
    #[test]
    fn one_key_has_one_cap_in_the_whole_sheet() {
        let html = sheet();
        assert!(html.contains("fermer<span class=\"kbd\">esc</span>"));
        assert!(!html.contains("Échap"));
    }

    /// Two sequences that go to two pages do not say the same one.
    #[test]
    fn each_sequence_that_goes_to_a_page_names_it() {
        let html = sheet();
        let names: Vec<&str> = html
            .split(">Aller à ")
            .skip(1)
            .map(|line| &line[..line.find('<').expect("the end of the label")])
            .collect();
        let mut screens: Vec<Screen> = Vec::new();
        for group in COLUMNS.iter().flat_map(|groups| groups.iter()) {
            for shortcut in group.shortcuts {
                if let Label::GoTo(screen) = shortcut.label
                    && !screens.contains(&screen)
                {
                    screens.push(screen);
                }
            }
        }
        let pages: BTreeSet<&str> = names.iter().copied().collect();
        assert_eq!(pages.len(), screens.len(), "{names:?}");
        assert!(pages.contains("Tous mes clusters"), "{names:?}");
    }
}
