//! The editor of the YAML tab ([`crate::edit`]), and its dialog "Abandonner les
//! modifications ?".
//!
//! - Read only, the bar of the tab has "Éditer" next to "Copier": the gate of the action
//!   bar (disabled with its reason), and disabled for the metadata of a Secret the
//!   account may not read in full (nothing to edit).
//! - In edit mode the bar says "Édition", then "Annuler" and "Vérifier…" (primary; the
//!   same gate, disabled with its reason; "Vérification…" while the host checks). Over
//!   the text field, why the last check or edit failed: the message, what to do, the
//!   causes of the server (field and reason), the `kubectl auth can-i patch` command of
//!   a 403 with "Copier la commande", and "Recharger" where a new read helps. The text
//!   field is mono 12.5 px on the well of the YAML, its line numbers in a gutter on the
//!   left (one text node, never copied), no wrap, no spell check, as tall as its lines
//!   (the drawer scrolls, not the field).
//! - The dialog: its title, which object loses its draft, then "Abandonner" and
//!   "Continuer l'édition" (focused).

use dioxus::prelude::*;
use kd_api::codes::param;
use kd_api::edit::EditCause;
use kd_api::{Code, ObjectKey, Params, YamlText};
use kd_catalog::keys;

use super::{View, icons};
use crate::edit::{EditProblem, EditUi};
use crate::keys::Effect;
use crate::state::{DetailUi, Region};
use crate::text::display_safe;

/// The id of the text field of the editor.
pub const EDITOR_ID: &str = "detail-yaml-edit";

/// The id of the problem over the text field (its accessible description).
pub const PROBLEM_ID: &str = "detail-yaml-problem";

/// The id of the `kubectl auth can-i patch` command of a refused edit.
pub const EDIT_COMMAND_ID: &str = "kd-edit-command";

/// The id of the hidden reason of "Éditer" and "Vérifier…" in the YAML tab.
pub const EDIT_REASON_ID: &str = "detail-yaml-edit-reason";

/// Why "Éditer" or "Vérifier…" of `key` is disabled: the gate of the action bar
/// ([`crate::protected::edit_block`]), as text.
fn block_text(view: &View, key: &ObjectKey) -> Option<String> {
    crate::protected::edit_block(&view.frame, &view.data.protected, key)
        .map(|(code, params)| super::protected::reason_text(view, code, &params))
}

/// "Éditer" in the bar of the read-only YAML tab: the editor of the object, from the
/// YAML shown. Disabled with the reason of the action bar, or for the metadata of a
/// Secret (the note next to it says why).
pub fn edit_button(view: &View, key: &ObjectKey, metadata_only: bool) -> Element {
    let catalog = view.catalog();
    let label = catalog.text(keys::EDIT_ACTION);
    let reason = block_text(view, key)
        .or_else(|| metadata_only.then(|| catalog.text(keys::YAML_VALUES_FORBIDDEN)));
    let disabled = reason.is_some();
    let described = reason.as_ref().map(|_| EDIT_REASON_ID);
    let title = reason.clone();
    let click_view = view.clone();
    let target = key.clone();
    rsx! {
        span { class: "dact edit", title: title,
            button {
                class: "btn small",
                r#type: "button",
                disabled: disabled,
                "aria-describedby": described,
                onclick: move |_| {
                    let key = target.clone();
                    click_view
                        .update(move |ui| {
                            let table = ui.active_table();
                            crate::edit::start(ui, table, key)
                        })
                },
                {icons::pencil(14)}
                "{label}"
            }
            if let Some(reason) = reason {
                span { id: EDIT_REASON_ID, class: "protected-reason vh", "{reason}" }
            }
        }
    }
}

/// The YAML tab in edit mode: its bar ("Édition", "Annuler", "Vérifier…"), why the
/// last check failed, then the text field with its line numbers. `text`: the YAML read
/// (the editor shows it until its draft starts from it).
pub fn editor(view: &View, state: &DetailUi, edit: &EditUi, text: &YamlText) -> Element {
    let catalog = view.catalog();
    let tag = catalog.text(keys::EDIT_TAG);
    let cancel = catalog.text(keys::ACTION_CANCEL);
    let checking = edit.checking.is_some();
    let check = if checking {
        catalog.text(keys::EDIT_CHECKING)
    } else {
        catalog.text(keys::EDIT_CHECK)
    };
    let reason = block_text(view, &state.key);
    let disabled = reason.is_some();
    let described = reason.as_ref().map(|_| EDIT_REASON_ID);
    let title = reason.clone();
    let shown = if edit.base.is_some() {
        edit.draft.as_str()
    } else {
        text.as_str()
    };
    let draft = shown.to_string();
    let count = draft.split('\n').count();
    let numbers = (1..=count)
        .map(|line| line.to_string())
        .collect::<Vec<_>>()
        .join("\n");
    let label = catalog
        .detail_tab(kd_api::detail::DetailTab::Yaml)
        .to_string();
    let problem = edit
        .problem
        .as_ref()
        .map(|problem| problem_block(view, problem));
    let problem_id = edit.problem.as_ref().map(|_| PROBLEM_ID);
    let cancel_view = view.clone();
    let check_view = view.clone();
    let input_view = view.clone();
    let focus_view = view.clone();
    let blur_view = view.clone();
    let handles = view.handles;
    let mut editor_handle = handles.editor;
    let state_signal = view.state;
    rsx! {
        div { class: "yaml-bar",
            span { class: "tag start edit", "{tag}" }
            div { class: "edit-actions",
                button {
                    class: "btn small",
                    r#type: "button",
                    onclick: move |_| cancel_view.update(crate::edit::cancel),
                    "{cancel}"
                }
                span { class: "dact", title: title,
                    button {
                        class: "btn small primary",
                        r#type: "button",
                        disabled: disabled,
                        // Dimmed while it runs, and it keeps the focus.
                        "aria-disabled": if checking { "true" },
                        "aria-describedby": described,
                        onclick: move |_| {
                            let answers = check_view.host_data.peek().protected.answers;
                            check_view.update(move |ui| crate::edit::check(ui, answers))
                        },
                        "{check}"
                    }
                    if let Some(reason) = reason {
                        span { id: EDIT_REASON_ID, class: "protected-reason vh", "{reason}" }
                    }
                }
            }
        }
        {problem}
        div { class: "yaml yaml-edit",
            pre { class: "yaml-gutter", "aria-hidden": "true", "{numbers}" }
            textarea {
                id: EDITOR_ID,
                class: "yaml-input",
                "aria-label": "{label}",
                "aria-describedby": problem_id,
                rows: "{count}",
                wrap: "off",
                spellcheck: "false",
                autocomplete: "off",
                "autocapitalize": "off",
                "autocorrect": "off",
                readonly: checking,
                value: "{draft}",
                onmounted: move |event| {
                    let element = event.data();
                    editor_handle.set(Some(element.clone()));
                    // The field takes the focus when it shows, unless the user went
                    // elsewhere while the YAML was read.
                    if state_signal.peek().focus == Region::Detail {
                        super::take_focus(handles, element);
                    }
                },
                onfocus: move |_| {
                    focus_view
                        .update(|ui| {
                            crate::edit::focused(ui, true);
                            ui.focus = Region::Detail;
                            Vec::new()
                        })
                },
                onblur: move |_| {
                    blur_view
                        .update(|ui| {
                            crate::edit::focused(ui, false);
                            Vec::new()
                        })
                },
                oninput: move |event: FormEvent| {
                    let value = event.value();
                    input_view
                        .update(move |ui| {
                            crate::edit::input(ui, value);
                            Vec::new()
                        })
                },
            }
        }
    }
}

/// Why the last check or edit failed, over the text field: the message, what to do, the
/// causes of the server, the command of a 403 to copy, "Recharger" where a new read
/// helps, and the code. A draft that changes nothing is a plain note.
fn problem_block(view: &View, problem: &EditProblem) -> Element {
    let catalog = view.catalog();
    let now = view.frame.now;
    let EditProblem {
        code,
        params,
        causes,
    } = problem;
    let message = super::protected::reason_text(view, *code, params);
    // The command of a 403 shows once, in its own line with "Copier la commande": the
    // action line takes its variant without it.
    let command = params
        .get(param::COMMAND)
        .map(|command| display_safe(command).into_owned());
    let mut action_params: Params = params.clone();
    action_params.remove(param::COMMAND);
    let action = catalog
        .action(*code, &action_params, now)
        .map(|action| display_safe(&action).into_owned());
    let causes: Vec<(usize, Option<String>, String)> = causes
        .iter()
        .enumerate()
        .map(|(index, cause)| cause_line(index, cause))
        .collect();
    let reload = crate::edit::offers_reload(*code).then(|| catalog.text(keys::EDIT_RELOAD));
    let copy_label = catalog.text(keys::ACTION_COPY_COMMAND);
    let copied = command
        .as_deref()
        .and_then(|command| super::banner::copied_text(view, EDIT_COMMAND_ID, command));
    let copy_text = command.clone().unwrap_or_default();
    let code_text = code.as_str();
    let note = *code == Code::EditNoChange;
    let (class, role) = if note {
        ("edit-problem note", "status")
    } else {
        ("edit-problem", "alert")
    };
    let reload_view = view.clone();
    let copy_view = view.clone();
    rsx! {
        div { class: class, role: role,
            // The id is on the sentence: WebKitGTK reads nothing of an element with that role.
            p { id: PROBLEM_ID, class: "fail-title", "{message}" }
            if let Some(action) = action {
                p { "{action}" }
            }
            if !causes.is_empty() {
                ul { class: "edit-causes",
                    for (index , field , text) in causes {
                        li { key: "{index}",
                            if let Some(field) = field {
                                code { "{field}" }
                            }
                            span { "{text}" }
                        }
                    }
                }
            }
            if let Some(command) = command {
                p { class: "edit-command",
                    code { id: EDIT_COMMAND_ID, class: "selectable", "{command}" }
                }
            }
            div { class: "edit-problem-actions",
                if params.contains_key(param::COMMAND) {
                    button {
                        class: "btn small",
                        r#type: "button",
                        onclick: move |_| super::banner::copy_command(&copy_view, EDIT_COMMAND_ID, &copy_text),
                        "{copy_label}"
                    }
                }
                if let Some(reload) = reload {
                    button {
                        class: "btn small",
                        r#type: "button",
                        onclick: move |_| reload_view.update(crate::edit::reload),
                        "{reload}"
                    }
                }
                if let Some(copied) = copied {
                    span { class: "copied", role: "status", "{copied}" }
                }
                if !note {
                    span { class: "fail-code mono", "{code_text}" }
                }
            }
        }
    }
}

/// One cause of the server: its field, and its message (its reason when the message
/// was dropped: a Secret).
pub(super) fn cause_line(index: usize, cause: &EditCause) -> (usize, Option<String>, String) {
    let field = cause
        .field
        .as_deref()
        .filter(|field| !field.is_empty())
        .map(|field| display_safe(field).into_owned());
    let text = cause
        .message
        .as_deref()
        .or(cause.reason.as_deref())
        .map(|text| display_safe(text).into_owned())
        .unwrap_or_default();
    (index, field, text)
}

/// "Abandonner les modifications ?": the draft of `object` would be lost by the change
/// held ([`crate::edit::hold_leave`]); "Continuer l'édition" (focused) keeps it,
/// "Abandonner" drops it and runs the change.
pub fn leave_dialog(view: &View, object: &ObjectKey) -> Element {
    let catalog = view.catalog();
    let title = catalog.text(keys::EDIT_LEAVE_TITLE);
    let kind = super::kinds::kind_name(view, object.kind);
    let name = display_safe(&object.name).into_owned();
    let body = catalog.text_with(keys::EDIT_LEAVE_BODY, &[("kind", &kind), ("name", &name)]);
    let discard_label = catalog.text(keys::EDIT_LEAVE_DISCARD);
    let keep_label = catalog.text(keys::EDIT_LEAVE_KEEP);
    let discard_view = view.clone();
    let keep_view = view.clone();
    rsx! {
        div { class: "modal-scrim", "aria-hidden": "true" }
        div {
            class: "dialog leave-edit on-slab",
            role: "alertdialog",
            "aria-modal": "true",
            "aria-label": "{title}",
            h2 { "{title}" }
            p { "{body}" }
            div { class: "dialog-actions",
                button {
                    class: "btn",
                    r#type: "button",
                    onclick: move |_| discard(&discard_view),
                    "{discard_label}"
                }
                button {
                    class: "btn primary",
                    r#type: "button",
                    onmounted: move |event| {
                        let element = event.data();
                        spawn(async move {
                            let _ = element.set_focus(true).await;
                        });
                    },
                    onclick: move |_| keep_view.update(crate::edit::keep_editing),
                    "{keep_label}"
                }
            }
        }
    }
}

/// "Abandonner": the editor goes (a check under way is cancelled), then the change that
/// was held runs as it would have.
pub fn discard(view: &View) {
    let mut state = view.state;
    let mut held = None;
    state.with_mut(|ui| held = crate::edit::discard(ui));
    let Some((leave, cancel)) = held else {
        return;
    };
    super::run_effects(cancel, view);
    let crate::edit::Leave { next, mut effects } = leave;
    view.update(move |ui| {
        *ui = next;
        // The dialog held the focus: it goes where the change sends it, else to the
        // region of the state.
        if !effects
            .iter()
            .any(|effect| matches!(effect, Effect::Focus(_)))
        {
            effects.push(Effect::Focus(crate::keys::FocusTarget::of_region(ui.focus)));
        }
        effects
    });
}
