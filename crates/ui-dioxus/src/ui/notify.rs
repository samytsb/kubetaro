//! The switch of the notifications in the "⋯" menu of the sidebar foot, and the window that
//! says whether it is in front ([`crate::notify`]).

use dioxus::desktop::DesktopContext;
use dioxus::desktop::tao::event::{Event as WindowLoopEvent, WindowEvent};
use dioxus::prelude::*;
use kd_catalog::notify::keys;

use super::{View, icons};

/// The place of the switch in the "⋯" menu: after the three items that open something.
pub const MORE_INDEX: usize = 3;

/// Follows whether the window is in front, for as long as it lives. The events of the
/// window come even while it draws nothing.
pub fn watch_focus() {
    let Some(desktop) = try_consume_context::<DesktopContext>() else {
        return;
    };
    crate::notify::set_in_front(desktop.window.is_focused());
    // Kept for the whole life of the window.
    let _handler = desktop.create_wry_event_handler(move |event, _target| {
        if let WindowLoopEvent::WindowEvent {
            event: WindowEvent::Focused(focused),
            ..
        } = event
        {
            crate::notify::set_in_front(*focused);
        }
    });
}

/// The switch: a click turns the notifications on or off, and the menu stays open to show
/// it.
pub fn menu_item(view: &View, on: bool) -> Element {
    let label = view.catalog().text(keys::SWITCH);
    let mut items = view.handles.more_items;
    let mut index = view.handles.more_index;
    let click_view = view.clone();
    rsx! {
        li { role: "none",
            button {
                class: "option notify-switch",
                r#type: "button",
                role: "menuitemcheckbox",
                "aria-checked": if on { "true" } else { "false" },
                onmounted: move |event| {
                    items.write().insert(MORE_INDEX, event.data());
                },
                onfocus: move |_| index.set(MORE_INDEX),
                onclick: move |_| click_view.update(crate::notify::toggle),
                "{label}"
                span { class: if on { "box on" } else { "box" }, "aria-hidden": "true",
                    if on {
                        {icons::check(12)}
                    }
                }
            }
        }
    }
}
