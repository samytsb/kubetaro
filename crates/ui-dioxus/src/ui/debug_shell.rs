//! A debug container on screen ([`crate::debug_shell`]): what its popup has besides the common
//! recap ([`super::protected`]), the button beside a container of the list `s` opens, and the
//! command that checks a right, in the popup and under a shell that failed
//! ([`super::shell_panel`]).

use dioxus::prelude::*;
use kd_api::debug_shell::{DEFAULT_IMAGE, DebugFacts, DebugRead, is_image_name};
use kd_api::protected::{ConfirmationRequest, ProtectedAction};
use kd_catalog::debug_shell::keys;
use kd_catalog::keys as text;

use super::View;
use super::protected::{
    choose_debug, focus_popup_button, popup_blurred, popup_focused, remember_popup_button,
};
use crate::debug_shell::{Said, Stage, choice, end_said, entered, facts, image, stage};
use crate::protected::ConfirmButton;
use crate::text::display_safe;

/// The id of the command that checks a right in the popup (the webview copies it).
const POPUP_COMMAND_ID: &str = "debug-popup-command";

/// The id of what the field of the image takes (its description).
const NOT_AN_IMAGE_ID: &str = "debug-image-help";

/// A value the popup waits for.
const WAITED: &str = "…";

/// What the popup of a debug container has of its own.
pub(super) struct Popup {
    /// What it asks: the line under the title and the row "Action".
    pub(super) title: String,
    /// The rows of the recap.
    pub(super) rows: Element,
    /// What is under the recap.
    pub(super) notes: Element,
    /// The action button. `None`: the popup can only be closed.
    pub(super) submit: Option<String>,
    /// Its action button can be pressed.
    pub(super) ready: bool,
    /// "Add another one".
    pub(super) another: Option<String>,
}

/// The parts of the popup of `request`. `None` when it is not one of a debug container.
pub(super) fn popup(view: &View, request: &ConfirmationRequest) -> Option<Popup> {
    let catalog = view.catalog();
    let stage = stage(request, &view.ui.protected.popup)?;
    let facts = facts(request)?;
    let ProtectedAction::Exec { container, .. } = &request.action else {
        return None;
    };
    let target = display_safe(container).into_owned();
    let running = entered(request).filter(|_| stage == Stage::Enter);
    let title = match running {
        Some(running) => {
            catalog.text_with(keys::ENTER, &[("container", &display_safe(&running.name))])
        }
        None => catalog.text_with(keys::ADD, &[("container", &target)]),
    };
    let row_image = catalog.text(keys::ROW_IMAGE);
    let rows = match (stage, running) {
        (_, Some(running)) => {
            let image = display_safe(&running.image).into_owned();
            rsx! {
                div { class: "recap-row",
                    dt { "{row_image}" }
                    dd { code { "{image}" } }
                }
            }
        }
        (Stage::Refused, _) => rsx! {},
        _ => {
            let rights = rights(view, facts);
            let labels = [keys::ROW_TARGET, keys::ROW_RIGHTS].map(|key| catalog.text(key));
            rsx! {
                div { class: "recap-row",
                    dt { "{labels[0]}" }
                    dd { code { "{target}" } }
                }
                div { class: "recap-row",
                    dt { "{row_image}" }
                    dd { {image_field(view, stage, &row_image)} }
                }
                div { class: "recap-row",
                    dt { "{labels[1]}" }
                    dd { "{rights}" }
                }
            }
        }
    };
    let submit = match stage {
        Stage::Refused => None,
        Stage::Enter => Some(catalog.text(text::CONFIRM_EXEC_SUBMIT)),
        Stage::Reading | Stage::Add => Some(catalog.text(keys::ADD_SUBMIT)),
    };
    Some(Popup {
        title,
        rows,
        notes: notes(
            view,
            stage,
            facts,
            running.map(|c| c.name.as_str()),
            &target,
        ),
        submit,
        ready: choice(&view.ui, request).is_some(),
        another: (stage == Stage::Enter).then(|| catalog.text(keys::ANOTHER)),
    })
}

/// What the new container may do.
fn rights(view: &View, facts: &DebugFacts) -> String {
    let catalog = view.catalog();
    if !facts.restricted {
        return catalog.text(keys::RIGHTS);
    }
    let user = facts
        .ready()
        .map_or_else(|| WAITED.to_string(), |pod| pod.user.to_string());
    catalog.text_with(keys::RIGHTS_RESTRICTED, &[("user", &user)])
}

/// The field of the image, and what it takes when it holds something else.
fn image_field(view: &View, stage: Stage, label: &str) -> Element {
    let typed = image(&view.ui).to_string();
    let invalid = !is_image_name(typed.trim());
    let wrong = invalid.then(|| {
        view.catalog()
            .text_with(keys::NOT_AN_IMAGE, &[("example", DEFAULT_IMAGE)])
    });
    let off = stage != Stage::Add || view.ui.protected.popup.sent;
    let (handles, state, view) = (view.handles, view.state, view.clone());
    rsx! {
        input {
            class: "dbg-image",
            r#type: "text",
            spellcheck: "false",
            autocomplete: "off",
            value: "{typed}",
            disabled: off,
            "aria-label": "{label}",
            "aria-invalid": if invalid { "true" } else { "false" },
            "aria-describedby": invalid.then_some(NOT_AN_IMAGE_ID),
            onmounted: move |event| {
                remember_popup_button(handles, ConfirmButton::Image, event.data());
            },
            onfocus: move |_| popup_focused(state, ConfirmButton::Image),
            onblur: move |_| popup_blurred(state, ConfirmButton::Image),
            oninput: move |event| {
                let text = event.value();
                view.update(move |ui| {
                    ui.protected.popup.debug.image = Some(text);
                    Vec::new()
                });
            },
        }
        if let Some(wrong) = wrong {
            // The id is on the words: WebKitGTK reads nothing of an element with a role.
            p { class: "verdict", role: "status",
                span { id: NOT_AN_IMAGE_ID, "{wrong}" }
            }
        }
    }
}

/// What the action does and what stays of it, or why it cannot.
fn notes(
    view: &View,
    stage: Stage,
    facts: &DebugFacts,
    running: Option<&str>,
    target: &str,
) -> Element {
    let catalog = view.catalog();
    if let DebugRead::Refused(end) = &facts.pod {
        return refused(view, end_said(catalog, end));
    }
    let named = |key: &str, name: &str| catalog.text_with(key, &[("container", name)]);
    let lines = match running {
        Some(running) => vec![named(keys::ENTER_NOTE, &display_safe(running))],
        None => {
            let apart = facts.ready().is_some_and(|pod| !pod.joins);
            apart
                .then(|| named(keys::NOTE_APART, target))
                .into_iter()
                .chain([
                    catalog.text(keys::NOTE_IMAGE),
                    catalog.text(keys::NOTE_STAYS),
                ])
                .collect()
        }
    };
    let reading = (stage == Stage::Reading).then(|| catalog.text(keys::READING));
    rsx! {
        div { class: "write-notes plain", role: "note",
            for (index , line) in lines.into_iter().enumerate() {
                p { key: "{index}", "{line}" }
            }
        }
        if let Some(reading) = reading {
            p { class: "note", role: "status", "{reading}" }
        }
    }
}

/// Why the Pod cannot take a debug container.
fn refused(view: &View, said: Said) -> Element {
    let Said {
        text,
        detail,
        command,
    } = said;
    rsx! {
        div { class: "dbg-refused", role: "alert",
            p { "{text}" }
            if let Some(detail) = detail {
                p { class: "dbg-said selectable", "{detail}" }
            }
            if let Some(command) = command {
                {check_command(view, POPUP_COMMAND_ID, &command)}
            }
        }
    }
}

/// `kubectl auth can-i …`, and the button that copies it. `id` is the one of its element.
pub(super) fn check_command(view: &View, id: &'static str, command: &str) -> Element {
    let label = view.catalog().text(text::ACTION_COPY_COMMAND);
    let copied = super::banner::copied_text(view, id, command);
    let view = view.clone();
    let text = command.to_string();
    rsx! {
        div { class: "dbg-check",
            code { id: id, class: "selectable", "{command}" }
            button {
                class: "btn small",
                r#type: "button",
                onclick: move |_| super::banner::copy_command(&view, id, &text),
                "{label}"
            }
            if let Some(copied) = copied {
                span { class: "copied", role: "status", "{copied}" }
            }
        }
    }
}

/// "Add another one" pressed: the popup asks for a new container ([`crate::debug_shell::add_another`]).
/// Its button is gone: "Cancel" takes the focus.
pub(super) fn add_another(view: &View) {
    let data = view.host_data.peek().protected.clone();
    view.update(move |ui| {
        crate::debug_shell::add_another(ui, &data);
        Vec::new()
    });
    if view.state.peek().protected.popup.debug.another {
        focus_popup_button(view.handles, ConfirmButton::Cancel);
    }
}

/// "Debug container…", at the end of the row `index` of the list of the containers. Out of the
/// round of Tab: Enter is the shell of the row there, and `d` does this.
pub(super) fn chooser_button(view: &View, index: usize, current: bool) -> Element {
    let label = view.catalog().text(keys::BESIDE);
    let view = view.clone();
    rsx! {
        button {
            class: "btn small dbg-open",
            r#type: "button",
            tabindex: "-1",
            onclick: move |_| choose_debug(&view, index),
            "{label}"
            if current {
                span { class: "kbd", "aria-hidden": "true", "d" }
            }
        }
    }
}
