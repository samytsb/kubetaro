//! "Utilisées récemment", under the rows of the page of the port-forwards: those used
//! before in this context ([`crate::saved_forwards`], rule L8).
//!
//! A line: its pin, its local address, its object and remote port, whether that object is
//! gone, then "Démarrer…" (the dialog of any port-forward) and the cross that removes it.

use dioxus::prelude::*;
use kd_api::Command;
use kd_api::port_forward::{MAX_PINNED_FORWARDS, SavedForward};
use kd_catalog::keys;

use super::{View, icons};
use crate::port_forward::PortForwardUi;
use crate::saved_forwards::{act, block, can_pin, kinds_awaited, start};
use crate::text::display_safe;

/// The section, or nothing without a line. `page` has the lines and the cursor of this
/// frame.
pub(super) fn section(view: &View, page: &PortForwardUi, has_focus: bool) -> Element {
    let lines = &page.saved.lines;
    if lines.is_empty() {
        return rsx! {};
    }
    let catalog = view.catalog();
    let title = catalog.text(keys::PORT_FORWARD_RECENT);
    let reason =
        block(&view.frame).map(|(code, params)| super::protected::reason_text(view, code, &params));
    let dimmed = reason.is_some() || kinds_awaited(&view.frame);
    let can_pin = can_pin(&view.frame.status.saved_forwards);
    let cursor = page.cursor_line().filter(|_| has_focus);
    let rows: Vec<Element> = lines
        .iter()
        .map(|line| {
            let current = cursor.is_some_and(|cursor| cursor.target == line.target);
            row(view, line, current, can_pin, reason.as_deref(), dimmed)
        })
        .collect();
    rsx! {
        section { class: "pf-saved",
            h2 { "{title}" }
            div { class: "pf-list", role: "list", "aria-label": "{title}", {rows.into_iter()} }
        }
    }
}

/// One line. `reason` and `dimmed` are those of "Démarrer…".
fn row(
    view: &View,
    line: &SavedForward,
    current: bool,
    can_pin: bool,
    reason: Option<&str>,
    dimmed: bool,
) -> Element {
    let catalog = view.catalog();
    let object = display_safe(&super::detail::qualified(&line.target.object)).into_owned();
    let kind = line.kind.name();
    let port = line.target.remote_port;
    let target = format!("{kind} {object} → {port}");
    let address = format!("127.0.0.1:{}", line.local_port);
    let gone = line.gone.then(|| catalog.text(keys::PORT_FORWARD_GONE));
    let start_label = catalog.text(keys::PORT_FORWARD_START_SAVED);
    let remove_label = catalog.text(keys::PORT_FORWARD_REMOVE);
    let pinned = line.pinned;
    let pin_label = catalog.text(if pinned {
        keys::PORT_FORWARD_UNPIN
    } else {
        keys::PORT_FORWARD_PIN
    });
    let full = !pinned && !can_pin;
    let pin_title = if full {
        let max = MAX_PINNED_FORWARDS.to_string();
        catalog.text_with(keys::PORT_FORWARD_PIN_LIMIT, &[("max", &max)])
    } else {
        pin_label.clone()
    };
    // A click: what it sends, from the line it is on.
    let press = |command: Command| {
        let view = view.clone();
        let target = line.target.clone();
        move |_| {
            let (target, command) = (target.clone(), command.clone());
            view.update(move |ui| act(ui, &target, command));
        }
    };
    let pin = press(Command::PinSavedForward {
        target: line.target.clone(),
        pinned: !pinned,
    });
    let begin = press(start(line));
    let forget = press(Command::ForgetSavedForward {
        target: line.target.clone(),
    });
    rsx! {
        div {
            key: "{target}",
            class: if current { "pf-row cursor" } else { "pf-row" },
            role: "listitem",
            div { class: "pf-line-row",
                span { class: "dact", title: "{pin_title}",
                    button {
                        class: if pinned { "icon-btn pf-pin on" } else { "icon-btn pf-pin" },
                        r#type: "button",
                        disabled: full,
                        "aria-label": "{pin_label}, {target}",
                        onclick: pin,
                        {icons::pin(14)}
                    }
                }
                span { class: "pf-url", "{address}" }
                span { class: "pf-target", title: "{target}", "{target}" }
                if let Some(gone) = gone {
                    span { class: "pf-state", "{gone}" }
                }
                span { class: "dact", title: reason,
                    button {
                        class: "btn small",
                        r#type: "button",
                        "aria-disabled": if dimmed { "true" },
                        "aria-label": "{start_label} {target}",
                        onclick: move |event| {
                            if !dimmed {
                                begin(event);
                            }
                        },
                        {icons::forward(14)}
                        "{start_label}"
                    }
                }
                button {
                    class: "icon-btn pf-act",
                    r#type: "button",
                    title: "{remove_label}",
                    "aria-label": "{remove_label}, {target}",
                    onclick: forget,
                    {icons::close(14)}
                }
            }
        }
    }
}
