//! The dialog of "Prometheus history…" ([`crate::prometheus_setting`]): the context, the
//! Services that look like a Prometheus, a field for another, what the app asks it, then
//! "Turn off", "Cancel" and "Use".
//!
//! Escape cancels, Enter in the field is "Use"; the dialog keeps every other key.

use dioxus::prelude::*;
use kd_api::usage_history::{PrometheusSearch, PrometheusTarget};
use kd_catalog::keys as words;
use kd_catalog::usage_history::keys;

use super::protected::focus_on_mount;
use super::usage_history::refusal;
use super::{View, icons};
use crate::keys::{KeyInput, KeyName};
use crate::prometheus_setting as model;
use crate::state::UiState;
use crate::text::display_safe;

/// The id of the field.
const FIELD_ID: &str = "kd-prom-service";

/// The id of the command of a refused list.
const SEARCH_COMMAND_ID: &str = "kd-prom-search-command";

/// The item of the "⋯" menu, `place` items after the first.
pub fn menu_item(view: &View, place: usize) -> Element {
    let label = view.catalog().text(keys::SETTING);
    let mut items = view.handles.more_items;
    let mut index = view.handles.more_index;
    let click_view = view.clone();
    rsx! {
        li { role: "none",
            button {
                class: "option prom-open",
                r#type: "button",
                role: "menuitem",
                onmounted: move |event| {
                    items.write().insert(place, event.data());
                },
                onfocus: move |_| index.set(place),
                onclick: move |_| click_view.update(model::open),
                "{label}"
            }
        }
    }
}

/// Whether the dialog shows: it is open, and neither the context picker nor a dialog of live
/// mode or of a protected action is.
pub fn shown(view: &View) -> bool {
    on_top(view, &view.ui) && !super::protected::dialog_open(view)
}

fn on_top(view: &View, ui: &UiState) -> bool {
    ui.prometheus_setting.is_some()
        && !ui.picker.open
        && crate::live::modal(ui, &view.frame).is_none()
}

/// The keys while the dialog shows; returns whether it does.
pub fn on_modal_key(view: &View, event: &KeyboardEvent, input: &KeyInput) -> bool {
    if !on_top(view, &view.state.peek()) {
        return false;
    }
    if input.key == KeyName::Escape {
        event.prevent_default();
        view.update(model::close);
    }
    true
}

/// "Use".
fn save(view: &View) {
    let search = view.host_data.peek().prometheus_search.clone();
    view.update(move |ui| model::save(ui, search.as_ref()));
}

/// The dialog, while it shows.
pub fn dialog(view: &View) -> Element {
    if !shown(view) {
        return rsx! {};
    }
    let catalog = view.catalog();
    let search = view.data.prometheus_search.as_ref();
    let text = model::text(&view.ui, search);
    let invalid = view
        .ui
        .prometheus_setting
        .as_ref()
        .is_some_and(|draft| draft.invalid);
    let title = catalog.text(keys::SETTING_TITLE);
    let intro = catalog.text(keys::SETTING_INTRO);
    let context_label = catalog.text(words::CONFIRM_CONTEXT);
    let context = view
        .frame
        .context_name()
        .map(|context| display_safe(context).into_owned());
    let has_context = !view.frame.no_context();
    let found_label = catalog.text(keys::SETTING_FOUND);
    let service_label = catalog.text(keys::SETTING_SERVICE);
    let help = catalog.text(if !has_context {
        keys::SETTING_NEEDS_CONTEXT
    } else if invalid {
        keys::SETTING_INVALID
    } else {
        keys::SETTING_HINT
    });
    let asks = catalog.text(keys::SETTING_ASKS);
    let off_label = catalog.text(keys::SETTING_TURN_OFF);
    let cancel_label = catalog.text(words::ACTION_CANCEL);
    let use_label = catalog.text(keys::SETTING_USE);
    let used = view.ui.prometheus.is_some();
    let ready = has_context && !text.trim().is_empty();
    let input_view = view.clone();
    let enter_view = view.clone();
    let off_view = view.clone();
    let cancel_view = view.clone();
    let use_view = view.clone();
    let handles = view.handles;
    rsx! {
        div { class: "modal-scrim", "aria-hidden": "true" }
        div {
            class: "dialog prom-setting on-slab",
            role: "dialog",
            "aria-modal": "true",
            "aria-label": "{title}",
            h2 { "{title}" }
            p { class: "note", "{intro}" }
            div { class: "as-fields",
                if let Some(context) = context {
                    div { class: "as-field",
                        span { class: "as-label", "{context_label}" }
                        div { class: "as-field-input prom-context", "{context}" }
                    }
                }
                if has_context {
                    div { class: "as-field",
                        span { class: "as-label", "{found_label}" }
                        {found(view, search, &text, &found_label)}
                    }
                }
                div { class: "as-field",
                    label { r#for: FIELD_ID, "{service_label}" }
                    div { class: "as-field-input",
                        input {
                            id: FIELD_ID,
                            r#type: "text",
                            spellcheck: "false",
                            autocomplete: "off",
                            "autocapitalize": "off",
                            "autocorrect": "off",
                            placeholder: "namespace/service:port",
                            value: "{text}",
                            onmounted: move |event| focus_on_mount(handles, &event),
                            oninput: move |event| {
                                let text = event.value();
                                input_view
                                    .update(move |ui| {
                                        model::write(ui, text);
                                        Vec::new()
                                    });
                            },
                            onkeydown: move |event: KeyboardEvent| {
                                let input = KeyInput::from_dioxus(
                                    &event.key(),
                                    event.code(),
                                    event.modifiers(),
                                );
                                if input.is(&KeyName::Enter) {
                                    event.prevent_default();
                                    event.stop_propagation();
                                    if ready {
                                        save(&enter_view);
                                    }
                                }
                            },
                        }
                        span {
                            class: if invalid { "as-help bad" } else { "as-help" },
                            role: "status",
                            "{help}"
                        }
                    }
                }
            }
            div { class: "as-info",
                p { "{asks}" }
            }
            div { class: "dialog-actions",
                if used {
                    button {
                        class: "btn prom-off",
                        r#type: "button",
                        onclick: move |_| off_view.update(model::turn_off),
                        "{off_label}"
                    }
                }
                button {
                    class: "btn",
                    r#type: "button",
                    onclick: move |_| cancel_view.update(model::close),
                    "{cancel_label}"
                }
                button {
                    class: "btn primary",
                    r#type: "button",
                    disabled: !ready,
                    onclick: move |_| save(&use_view),
                    "{use_label}"
                }
            }
        }
    }
}

/// The Services that look like a Prometheus: a click writes one in the field. While they are
/// listed, when there is none, or when they cannot be listed, a sentence.
fn found(view: &View, search: Option<&PrometheusSearch>, text: &str, label: &str) -> Element {
    let catalog = view.catalog();
    let sentence = |key: &str| {
        let text = catalog.text(key);
        rsx! {
            p { class: "prom-said", role: "status", "{text}" }
        }
    };
    let targets = match search {
        None | Some(PrometheusSearch::Searching) => return sentence(keys::SETTING_SEARCHING),
        Some(PrometheusSearch::Failed { code, params }) => {
            return rsx! {
                div { class: "prom-said", {refusal(view, *code, params, SEARCH_COMMAND_ID)} }
            };
        }
        Some(PrometheusSearch::Found { targets }) if targets.is_empty() => {
            return sentence(keys::SETTING_NONE);
        }
        Some(PrometheusSearch::Found { targets }) => targets,
    };
    let picked = PrometheusTarget::parse(text);
    let rows = targets.iter().map(|target| {
        let on = picked.as_ref() == Some(target);
        let name = target.to_string();
        let click_view = view.clone();
        let written = name.clone();
        rsx! {
            button {
                key: "{name}",
                class: if on { "option sel" } else { "option" },
                r#type: "button",
                role: "radio",
                "aria-checked": if on { "true" } else { "false" },
                title: "{name}",
                onclick: move |_| {
                    let text = written.clone();
                    click_view
                        .update(move |ui| {
                            model::write(ui, text);
                            Vec::new()
                        });
                },
                span { class: "mono", "{name}" }
                if on {
                    {icons::check(14)}
                }
            }
        }
    });
    rsx! {
        div { class: "chooser prom-found", role: "radiogroup", "aria-label": "{label}", {rows} }
    }
}
