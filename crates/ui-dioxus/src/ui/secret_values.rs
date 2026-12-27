//! The keys of a Secret and their values in the detail ("Afficher les valeurs").
//!
//! [`values_part`] is the "Clés" section of the Overview of every Secret detail (one the
//! engine holds, and the generic detail of the Secrets table); never of a list.
//! Its heading has one button: "Afficher les valeurs" (one read, no confirmation),
//! "Lecture des valeurs…" while the host reads, "Masquer" once the values show. The
//! state comes from [`crate::secret_values`].
//!
//! Each value is one text node of a `<code>` ([`crate::text::display_safe`]): never an
//! attribute, a list key or a script, and never cut. "Copier" reads the value from the
//! host data when it is clicked (no copy kept in the handler): on macOS it goes to the
//! clipboard marked concealed and is cleared after 30 s ([`crate::clipboard`]);
//! elsewhere the text of its `<code>` is copied inside the webview by its id.

use dioxus::prelude::*;
use kd_api::detail::KeyList;
use kd_api::secret_values::{RevealedEncoding, SecretValue};
use kd_api::view::TableId;
use kd_api::{Code, ObjectKey, Params};
use kd_catalog::keys;

use super::View;
use super::protected::{guarded_class, reason_text, send};
use crate::clipboard::{self, Copied};
use crate::secret_values::{
    VALUES_COMMAND_ID, ValuesState, copy_note, hide_click, show_click, shown_value, state_of,
    value_element_id,
};
use crate::source::HostData;
use crate::text::display_safe;

/// `asked` (the Secret of a [`kd_api::Command::ShowSecretValues`]) was sent to the
/// host: its values are being read ([`crate::secret_values::sent`]).
pub fn note_sent(mut data: Signal<HostData>, asked: Option<ObjectKey>) {
    if let Some(secret) = asked {
        data.with_mut(|data| crate::secret_values::sent(&mut data.secret_values, &secret));
    }
}

/// The "Clés" section of a Secret: the button in its heading, then the values shown,
/// or the key names (`keys`: what the detail knows without the values), with the
/// failure of a read or the note of values the host hid.
pub fn values_part(view: &View, secret: &ObjectKey, keys_known: &KeyList) -> Element {
    let catalog = view.catalog();
    let state = state_of(&view.data.secret_values, secret);
    let button = values_button(view, secret, state);
    let body = match state {
        Some(ValuesState::Shown { values }) => shown_rows(view, secret, values),
        Some(ValuesState::Failed { code, params }) => rsx! {
            {key_names(view, keys_known)}
            {values_failure(view, *code, params)}
        },
        Some(ValuesState::Changed) => {
            let note = catalog.text(keys::SECRET_VALUES_CHANGED);
            rsx! {
                {key_names(view, keys_known)}
                p { class: "muted secret-values-note", role: "status", "{note}" }
            }
        }
        Some(ValuesState::Reading) | None => key_names(view, keys_known),
    };
    super::detail::section(catalog.text(keys::DETAIL_KEYS), Some(button), body)
}

/// The button of the heading: "Afficher les valeurs", "Lecture des valeurs…" or
/// "Masquer".
fn values_button(view: &View, secret: &ObjectKey, state: Option<&ValuesState>) -> Element {
    let catalog = view.catalog();
    match state {
        Some(ValuesState::Shown { .. }) => {
            let label = catalog.text(keys::SECRET_VALUES_HIDE);
            let hide_view = view.clone();
            rsx! {
                button {
                    class: "btn small secret-values-action",
                    r#type: "button",
                    onclick: move |_| hide_values(&hide_view),
                    "{label}"
                }
            }
        }
        Some(ValuesState::Reading) => {
            let label = catalog.text(keys::SECRET_VALUES_LOADING);
            rsx! {
                button {
                    class: "btn small secret-values-action",
                    r#type: "button",
                    disabled: true,
                    "{label}"
                }
            }
        }
        _ => {
            let label = catalog.text(keys::SECRET_VALUES_SHOW);
            let class = guarded_class(view, "btn small secret-values-action");
            let click_view = view.clone();
            let target = secret.clone();
            rsx! {
                button {
                    class: "{class}",
                    r#type: "button",
                    onclick: move |_| show_values(&click_view, &target),
                    "{label}"
                }
            }
        }
    }
}

/// "Afficher les valeurs": one read of the Secret (ignored while the click guard of a
/// detail just opened runs). The values are then being read.
fn show_values(view: &View, secret: &ObjectKey) {
    let command = show_click(&view.state.peek(), secret);
    if let Some(command) = command {
        // The command first, then the state, and only once it is sent: a read never
        // sent (a stopped host shows in the sidebar foot) must not wait forever.
        let sent = view
            .app
            .source
            .send(view.frame.generation_for(TableId::Pods), command);
        if sent.is_ok() {
            note_sent(view.host_data, Some(secret.clone()));
        }
    }
}

/// "Masquer": the values go now, and the host is told.
fn hide_values(view: &View) {
    let mut data = view.host_data;
    let mut command = None;
    view.update(|ui| {
        command =
            Some(data.with_mut(|data| hide_click(&mut data.secret_values, &mut ui.secret_values)));
        Vec::new()
    });
    if let Some(command) = command {
        send(&view.app.source, &view.frame, command);
    }
}

/// What the detail knows of the keys without their values: their names (drawn as the
/// rows of the values are, so nothing moves when they show), "aucune clé" or "noms des
/// clés non lus".
fn key_names(view: &View, keys_known: &KeyList) -> Element {
    let catalog = view.catalog();
    let names = match keys_known {
        KeyList::Known(names) if !names.is_empty() => names,
        KeyList::Known(_) => {
            let text = catalog.text(keys::DETAIL_KEYS_NONE);
            return rsx! {
                p { class: "muted", "{text}" }
            };
        }
        KeyList::Unknown => {
            let text = catalog.text(keys::DETAIL_KEYS_UNKNOWN);
            return rsx! {
                p { class: "muted", "{text}" }
            };
        }
    };
    let rows: Vec<Element> = names
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let name = display_safe(name).into_owned();
            rsx! {
                li { key: "{index}", class: "key-row",
                    div { class: "key-line",
                        span { class: "chip-mono", "{name}" }
                    }
                }
            }
        })
        .collect();
    rsx! {
        ul { class: "key-list", {rows.into_iter()} }
    }
}

/// The values shown: one row per key, or "Ce Secret ne contient aucune valeur".
fn shown_rows(view: &View, secret: &ObjectKey, values: &[SecretValue]) -> Element {
    if values.is_empty() {
        let text = view.catalog().text(keys::SECRET_VALUES_EMPTY);
        return rsx! {
            p { class: "muted secret-values-note", "{text}" }
        };
    }
    let rows: Vec<Element> = values
        .iter()
        .enumerate()
        .map(|(index, value)| value_row(view, secret, index, value))
        .collect();
    rsx! {
        ul { class: "key-list secret-values", {rows.into_iter()} }
    }
}

/// One key: its name, the base64 label, "Copier" and its note, then its value.
fn value_row(view: &View, secret: &ObjectKey, index: usize, value: &SecretValue) -> Element {
    let catalog = view.catalog();
    let name = display_safe(&value.key).into_owned();
    let text = display_safe(value.value.expose()).into_owned();
    let base64 = (value.value.encoding() == RevealedEncoding::Base64).then(|| {
        (
            catalog.text(keys::SECRET_VALUES_BASE64),
            catalog.text(keys::SECRET_VALUES_BASE64_NOTE),
        )
    });
    let copy_label = catalog.text(keys::ACTION_COPY);
    let copied = view
        .ui
        .secret_values
        .copied
        .as_ref()
        .filter(|note| &note.secret == secret && note.key == value.key)
        .map(|note| {
            catalog.text(if note.clears {
                keys::SECRET_VALUES_COPIED
            } else {
                keys::SECRET_VALUES_COPIED_NO_CLEAR
            })
        });
    let id = value_element_id(index);
    let copy_view = view.clone();
    let copy_secret = secret.clone();
    let copy_key = value.key.clone();
    rsx! {
        li { key: "{index}", class: "key-row",
            div { class: "key-line secret-values-head",
                span { class: "chip-mono", "{name}" }
                if let Some((label, note)) = base64 {
                    span { class: "tag start", "{label}" }
                    span { class: "note", "{note}" }
                }
                button {
                    class: "btn small",
                    r#type: "button",
                    onclick: move |_| copy_value(&copy_view, &copy_secret, index, &copy_key),
                    "{copy_label}"
                }
                if let Some(copied) = copied {
                    span { class: "copied", role: "status", "{copied}" }
                }
            }
            code { id: "{id}", class: "secret-value selectable", "{text}" }
        }
    }
}

/// "Copier" of the value of row `index`: read from the host data now (it may have gone
/// since the render); on macOS to the clipboard, marked concealed and cleared after
/// 30 s if nothing else was copied; elsewhere the text of its `<code>` inside the
/// webview, and the note says to clear the clipboard by hand.
fn copy_value(view: &View, secret: &ObjectKey, index: usize, key: &str) {
    let copied = {
        let data = view.host_data.peek();
        match shown_value(&data.secret_values, secret, index, key) {
            Some(value) => clipboard::copy_secret(value.value.expose()),
            None => return,
        }
    };
    if copied == Copied::Unsupported {
        // Best effort: a webview that refuses leaves the text selectable on screen.
        super::banner::copy_element_text(&value_element_id(index));
    }
    if let Some(note) = copy_note(secret, key, copied) {
        view.update(move |ui| {
            ui.secret_values.copied = Some(note);
            Vec::new()
        });
    }
}

/// A read that failed: what failed (the 403 with the user), the `kubectl auth can-i`
/// command to copy, or the action to take, and the code.
pub(super) fn values_failure(view: &View, code: Code, params: &Params) -> Element {
    let catalog = view.catalog();
    let now = view.frame.now;
    let title = reason_text(view, code, params);
    let command = params
        .get(kd_api::codes::param::COMMAND)
        .map(|command| display_safe(command).into_owned());
    let detail = if command.is_some() {
        None
    } else {
        catalog
            .action(code, params, now)
            .map(|action| display_safe(&action).into_owned())
    };
    let copy_label = catalog.text(keys::ACTION_COPY_COMMAND);
    let copied = command
        .as_deref()
        .and_then(|command| super::banner::copied_text(view, VALUES_COMMAND_ID, command));
    let copy_text = command.clone().unwrap_or_default();
    let code_text = code.as_str();
    let has_command = command.is_some();
    let copy_view = view.clone();
    rsx! {
        div { class: "banner critical inline values-failed", role: "alert",
            div { class: "banner-body",
                p { class: "banner-title", "{title}" }
                if let Some(detail) = detail {
                    p { class: "banner-detail", "{detail}" }
                }
                if let Some(command) = command {
                    p { class: "banner-command",
                        code { id: VALUES_COMMAND_ID, class: "selectable", "{command}" }
                    }
                }
                p { class: "banner-detail",
                    code { class: "banner-code", "{code_text}" }
                }
            }
            if has_command {
                div { class: "banner-actions",
                    button {
                        class: "btn small",
                        r#type: "button",
                        onclick: move |_| super::banner::copy_command(&copy_view, VALUES_COMMAND_ID, &copy_text),
                        "{copy_label}"
                    }
                    if let Some(copied) = copied {
                        span { class: "copied", role: "status", "{copied}" }
                    }
                }
            }
        }
    }
}
