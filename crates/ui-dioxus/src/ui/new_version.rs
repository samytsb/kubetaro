//! The newer versions of Kubetaro in the sidebar foot: the switch of the "⋯" menu, and the
//! notice over the connection ([`crate::new_version`]).
//!
//! The notice is one line, "Kubetaro 0.5.0 est sorti", with one button under it that opens
//! the page of the release in the browser of the system, and a cross that silences that
//! version for good. In the rail (O9) the button is an icon, its words in the tooltip.
//!
//! The button is a link whose address is built from the three numbers of the version
//! ([`Version::page`]): Dioxus gives every link to the system, and the page never leaves the
//! app.

use dioxus::prelude::*;
use kd_catalog::new_version::keys;
use kd_shell::new_version::Version;

use super::icons::frame::FrameIcon;
use super::{View, icons};
use crate::keys::{KeyInput, KeyName};
use crate::state::UiState;

/// Shows what the watch learns, for as long as the window lives.
pub fn follow(mut state: Signal<UiState>) {
    let Some(news) = crate::new_version::news() else {
        return;
    };
    spawn(async move {
        loop {
            news.changed().await;
            let now = news.state();
            if state.peek().new_version != now {
                state.write().new_version = now;
            }
        }
    });
}

/// Lets the watch ask once a context is open: before the first pick nothing leaves the app
/// (P2). Called at each render, it does something once.
pub fn begin(view: &View) {
    if view.ui.new_version.on == Some(true)
        && !view.frame.no_context()
        && let Some(news) = crate::new_version::news()
    {
        news.begin();
    }
}

/// The place of the switch in the "⋯" menu: after the one of the notifications.
pub fn more_index(ui: &UiState) -> usize {
    super::notify::MORE_INDEX + usize::from(ui.notifications.is_some())
}

/// The switch, with what it does under its name: a click turns it on or off, and the menu
/// stays open to show it.
pub fn menu_item(view: &View, on: bool) -> Element {
    let label = view.catalog().text(keys::SWITCH);
    let hint = view.catalog().text(keys::SWITCH_HINT);
    let place = more_index(&view.ui);
    let mut items = view.handles.more_items;
    let mut index = view.handles.more_index;
    let click_view = view.clone();
    rsx! {
        li { role: "none",
            button {
                class: "option notify-switch version-switch",
                r#type: "button",
                role: "menuitemcheckbox",
                "aria-checked": if on { "true" } else { "false" },
                onmounted: move |event| {
                    items.write().insert(place, event.data());
                },
                onfocus: move |_| index.set(place),
                onclick: move |_| click_view.update(crate::new_version::toggle),
                span { class: "switch-lines",
                    span { "{label}" }
                    span { class: "switch-hint", "{hint}" }
                }
                span { class: if on { "box on" } else { "box" }, "aria-hidden": "true",
                    if on {
                        {icons::check(12)}
                    }
                }
            }
        }
    }
}

/// The notice, when there is a newer version to speak of.
pub fn notice(view: &View, inert: Option<&'static str>) -> Element {
    let Some(version) = view.ui.new_version.shown else {
        return rsx! {};
    };
    let catalog = view.catalog();
    let number = version.to_string();
    let out = catalog.text_with(keys::OUT, &[("version", &number)]);
    let page = catalog.text(keys::PAGE);
    let dismiss = catalog.text_with(keys::DISMISS, &[("version", &number)]);
    if crate::frame::folded(&view.ui) {
        return rsx! {
            div { class: "version", role: "status", "inert": inert,
                a {
                    class: "notice version-page",
                    href: "{version.page()}",
                    rel: "noreferrer",
                    onkeydown: keep_press,
                    {FrameIcon::NewVersion.draw(15)}
                    span { class: "said", "{out} · {page}" }
                }
                {cross(view, version, &dismiss)}
            }
        };
    }
    rsx! {
        div { class: "version", role: "status", "inert": inert,
            {FrameIcon::NewVersion.draw(15)}
            div { class: "version-lines",
                span { class: "version-out", "{out}" }
                a {
                    class: "link-btn version-page",
                    href: "{version.page()}",
                    rel: "noreferrer",
                    onkeydown: keep_press,
                    "{page}"
                    {icons::external(11)}
                }
            }
            {cross(view, version, &dismiss)}
        }
    }
}

/// The cross of the notice.
fn cross(view: &View, version: Version, label: &str) -> Element {
    let click_view = view.clone();
    rsx! {
        button {
            class: "conn-cancel version-dismiss",
            r#type: "button",
            title: "{label}",
            "aria-label": "{label}",
            onkeydown: keep_press,
            onclick: move |_| {
                click_view.update(move |ui| crate::new_version::dismiss(ui, version));
            },
            {FrameIcon::Cancel.draw(14)}
        }
    }
}

/// Enter and Space press what has the focus: the window keys do not see them (Enter would
/// open the selected row).
fn keep_press(event: KeyboardEvent) {
    let input = KeyInput::from_dioxus(&event.key(), event.code(), event.modifiers());
    if input.is(&KeyName::Enter) || input.is_char(" ") {
        event.stop_propagation();
    }
}
