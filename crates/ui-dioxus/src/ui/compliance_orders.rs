//! What changes a rule, as the user sees it (X15 to X19 of `docs/behaviour.md`): the menu
//! "Change the mode", the form of an exception, the form of a new rule, and what the popup of
//! an order adds to the one of a single object ([`super::protected`]). What they say and what
//! they ask is in [`crate::compliance::order`].

use dioxus::prelude::*;
use kd_api::compliance::{ExceptionFor, MAX_REASON_CHARS, PolicyFamily, PolicyMode, PolicyOrder};
use kd_api::protected::{ConfirmationRequest, ProtectedAction};
use kd_api::view::SortColumn;
use kd_api::{Command, ObjectKey};
use kd_catalog::compliance::keys;
use kd_catalog::keys as text;

use super::compliance::{report, rule};
use super::protected::{
    cancel, focus_on_mount, guarded_class, popup_blurred, popup_focused, remember_popup_button,
    send,
};
use super::{View, icons};
use crate::actions::ObjectAction;
use crate::compliance::order::{
    Breaking, ExceptDialog, MODELS, NewRule, OrderText, PolicyDialog, WORKLOADS, ask,
    change_except, change_new, family_name, listed_in, mode_items, new_families, open_except,
    open_new, open_yaml, order_text, submit_except,
};
use crate::compliance::rule::Removal;
use crate::keys::{Effect, FocusTarget};
use crate::protected::{ConfirmButton, delete_request};
use crate::scans::safe;
use crate::state::UiState;

/// The id of the field of the reason.
const REASON_ID: &str = "rul-reason";

/// The id of the fields of a workload picked by hand.
const FIELD_IDS: [&str; 3] = ["rul-namespace", "rul-kind", "rul-name"];

/// The longest name of an object.
const NAME_CHARS: &str = "253";

// ---------------------------------------------------------------- from the page

/// "New rule…", in the filter row.
pub(super) fn new_button(view: &View) -> Element {
    let label = view.catalog().text(keys::NEW);
    let click_view = view.clone();
    rsx! {
        button {
            class: "btn small",
            r#type: "button",
            onclick: move |_| {
                let report = click_view.host_data.peek().compliance.clone();
                let kinds = std::sync::Arc::clone(&click_view.frame.kinds);
                click_view
                    .update(move |ui| {
                        report.map(|report| open_new(ui, &report, &kinds)).unwrap_or_default()
                    })
            },
            {icons::plus(13)}
            "{label}"
        }
    }
}

/// "Exception…", at the end of a row: the form, for that object. Dimmed offline, as the
/// button of the detail.
pub(super) fn except_button(view: &View, key: &ObjectKey, target: &ExceptionFor) -> Element {
    let label = view.catalog().text(keys::ROW_EXCEPT);
    let offline = super::offline_reason(view);
    let dimmed = offline.is_some();
    let click_view = view.clone();
    let (key, target) = (key.clone(), target.clone());
    rsx! {
        button {
            class: guarded_class(view, "btn small"),
            r#type: "button",
            title: offline,
            "aria-disabled": if dimmed { "true" },
            onclick: move |event| {
                event.stop_propagation();
                if !dimmed {
                    except(&click_view, &key, Some(target.clone()));
                }
            },
            "{label}"
        }
    }
}

/// Opens the form of an exception of the rule `key`, once it was read.
pub(super) fn except(view: &View, key: &ObjectKey, target: Option<ExceptionFor>) {
    let report = view.host_data.peek().compliance.clone();
    let key = key.clone();
    view.update(move |ui| {
        report
            .as_deref()
            .and_then(|report| crate::compliance::rule_of(report, &key))
            .map(|rule| open_except(ui, rule, target))
            .unwrap_or_default()
    });
}

/// A click on "Change the mode" (its menu opens or closes) or on "Make an exception…" (its form
/// opens) of the detail of a rule. Returns whether `action` was one of them.
pub(super) fn clicked(view: &View, key: &ObjectKey, action: ObjectAction) -> bool {
    match action {
        ObjectAction::PolicyMode => view.update(|ui| {
            if ui.detail_click_guarded() {
                return Vec::new();
            }
            ui.row_menu = None;
            if let Some(detail) = ui.detail.as_mut() {
                detail.menu = false;
                detail.why_menu = false;
                detail.mode_menu = !detail.mode_menu;
            }
            Vec::new()
        }),
        ObjectAction::PolicyExcept => {
            if !view.state.peek().detail_click_guarded() {
                except(view, key, None);
            }
        }
        _ => return false,
    }
    true
}

/// "Remove…" of an exception: the popup of a delete for an object of Kyverno, the one of an
/// order for a namespace that a rule of Gatekeeper leaves out.
pub(super) fn remove(view: &View, rule: &ObjectKey, removal: &Removal) {
    if view.state.peek().detail_click_guarded() {
        return;
    }
    let command = match removal {
        Removal::Delete(object) => delete_request(object),
        Removal::Namespace(namespace) => ask(
            rule.clone(),
            PolicyOrder::Unexcept {
                namespace: namespace.clone(),
            },
        ),
    };
    send(&view.app.source, &view.frame, command);
}

// ---------------------------------------------------------------- the menu of the modes

/// The modes a rule can take, each with what it does; a click asks the host for its popup.
/// Those it can take are dimmed offline.
pub(super) fn mode_menu(view: &View, key: &ObjectKey) -> Element {
    let Some(own) = rule(view, key) else {
        return rsx! {};
    };
    let label = view.catalog().text(keys::ACTION_MODE);
    let offline = super::offline_reason(view);
    let items = mode_items(view.catalog(), own)
        .into_iter()
        .enumerate()
        .map(|(index, item)| {
            let icon = match item.mode {
                PolicyMode::Block => icons::ban(14),
                PolicyMode::Warn => icons::chat(14),
                PolicyMode::Observe => icons::eye(14),
            };
            let now = item.now.is_some();
            let offline = offline.clone().filter(|_| !now);
            let dimmed = offline.is_some();
            let click_view = view.clone();
            let key = key.clone();
            let mode = item.mode;
            rsx! {
                button {
                    key: "{index}",
                    class: guarded_class(view, "pmenu-item rul-pmode"),
                    r#type: "button",
                    role: "menuitemradio",
                    "aria-checked": if now { "true" } else { "false" },
                    title: offline,
                    "aria-disabled": if dimmed { "true" },
                    disabled: now,
                    onclick: move |event| {
                        event.stop_propagation();
                        if dimmed {
                            return;
                        }
                        let command = ask(key.clone(), PolicyOrder::SetMode { mode });
                        send(&click_view.app.source, &click_view.frame, command);
                        click_view
                            .update(|ui| {
                                if let Some(detail) = ui.detail.as_mut() {
                                    detail.mode_menu = false;
                                }
                                Vec::new()
                            });
                    },
                    {icon}
                    span {
                        b { "{item.title}" }
                        small { "{item.text}" }
                    }
                    if let Some(now) = item.now {
                        i { "{now}" }
                    }
                }
            }
        });
    rsx! {
        div { class: "pmenu rul-pmenu on-slab", role: "menu", "aria-label": "{label}", {items} }
    }
}

// ---------------------------------------------------------------- the forms

/// The form that shows.
pub(super) fn dialog(view: &View, form: &PolicyDialog) -> Element {
    match form {
        PolicyDialog::Except(form) => except_dialog(view, form),
        PolicyDialog::New(form) => new_dialog(view, form),
    }
}

/// One choice of a form: its line, and what it means.
fn pick(
    view: &View,
    index: usize,
    on: bool,
    label: String,
    note: String,
    change: impl Fn(&mut UiState) + Clone + 'static,
) -> Element {
    let view = view.clone();
    rsx! {
        button {
            key: "{index}",
            class: if on { "rul-pick on" } else { "rul-pick" },
            r#type: "button",
            role: "radio",
            "aria-checked": if on { "true" } else { "false" },
            onclick: move |_| {
                let change = change.clone();
                view.update(move |ui| {
                    change(ui);
                    Vec::new()
                });
            },
            i { "aria-hidden": "true" }
            span { "{label}" }
            small { "{note}" }
        }
    }
}

/// "Make an exception…": for what, and why. "Continue…" asks the host for its popup.
fn except_dialog(view: &View, form: &ExceptDialog) -> Element {
    let catalog = view.catalog();
    let (kind, name) = (safe(&form.kind_name), safe(&form.rule.name));
    let title = catalog.text_with(keys::TITLE_EXCEPT, &[("kind", &kind), ("name", &name)]);
    let own = rule(view, &form.rule);
    let count = |namespace: &str| {
        let count = own.map_or(0, |rule| listed_in(&rule.objects, namespace));
        (count > 0).then(|| catalog.text_count(keys::PICK_COUNT, u64::from(count), &[]))
    };
    let target = match &form.from {
        Some(from) => {
            let namespace = safe(&from.namespace);
            let own = [("namespace", &*namespace)];
            let workload = from
                .workload
                .as_ref()
                .filter(|_| !form.namespaces_only)
                .map(|(kind, name)| {
                    let label = format!("{} {}", safe(kind), safe(name));
                    let note = catalog.text_with(keys::PICK_WORKLOAD, &own);
                    pick(view, 0, !form.whole, label, note, |ui| {
                        change_except(&mut ui.protected, |form| form.whole = false);
                    })
                });
            let whole = pick(
                view,
                1,
                form.whole || workload.is_none(),
                catalog.text_with(keys::PICK_NAMESPACE, &own),
                count(&from.namespace).unwrap_or_default(),
                |ui| change_except(&mut ui.protected, |form| form.whole = true),
            );
            let label = catalog.text(keys::ROW_FOR);
            rsx! {
                div { class: "rul-for", role: "radiogroup", "aria-label": "{label}",
                    {workload}
                    {whole}
                }
            }
        }
        None => target_fields(view, form),
    };
    let only = form
        .namespaces_only
        .then(|| catalog.text(keys::GATEKEEPER_ONLY));
    let reason = catalog.text(keys::REASON);
    let cancel_label = catalog.text(text::ACTION_CANCEL);
    let continue_label = catalog.text(text::SCALE_CONTINUE);
    let ready = form.order().is_some();
    // The form opened on an object only waits for the reason.
    let focused = form.from.is_some() || !form.namespace.is_empty();
    let type_view = view.clone();
    let enter_view = view.clone();
    let cancel_view = view.clone();
    let handles = view.handles;
    rsx! {
        div { class: "modal-scrim", "aria-hidden": "true" }
        div {
            class: "dialog protected-confirm rul-pop on-slab",
            role: "dialog",
            "aria-modal": "true",
            "aria-label": "{title}",
            h2 { "{title}" }
            div { class: "rul-form",
                {target}
                if let Some(only) = only {
                    p { class: "rul-lab", "{only}" }
                }
                div {
                    label { class: "rul-lab", r#for: REASON_ID, "{reason}" }
                    textarea {
                        id: REASON_ID,
                        class: "rul-field",
                        rows: "2",
                        maxlength: "{MAX_REASON_CHARS}",
                        spellcheck: "true",
                        value: "{form.reason}",
                        onmounted: move |event| {
                            if focused {
                                focus_on_mount(handles, &event);
                            }
                        },
                        oninput: move |event| {
                            let text = event.value();
                            type_view
                                .update(move |ui| {
                                    change_except(&mut ui.protected, |form| form.reason = text);
                                    Vec::new()
                                });
                        },
                        onkeydown: move |event| {
                            if enters(&event) {
                                event.prevent_default();
                                submit(&enter_view);
                            }
                        },
                    }
                }
            }
            div { class: "dialog-actions",
                button {
                    class: "btn",
                    r#type: "button",
                    onclick: move |_| cancel(&cancel_view),
                    "{cancel_label}"
                }
                {super::next_step(view, &continue_label, ready, false, submit)}
            }
        }
    }
}

/// Enter, once: neither held down, nor the one that ends a word of an input method.
fn enters(event: &KeyboardEvent) -> bool {
    event.key() == Key::Enter
        && !event.modifiers().contains(Modifiers::SHIFT)
        && !event.is_auto_repeating()
        && !event.is_composing()
}

/// The namespace, the kind and the name, when the form was opened on no object.
fn target_fields(view: &View, form: &ExceptDialog) -> Element {
    let catalog = view.catalog();
    let namespace_label = catalog.column(SortColumn::Namespace);
    let fixed = form.rule.namespace.is_some();
    let fields = (!form.namespaces_only).then(|| {
        let kind_label = catalog.text(kd_catalog::scans::keys::OBJECT_KIND);
        let name_label = catalog.column(SortColumn::Name);
        let help = catalog.text(keys::PICK_NAME_HELP);
        let kind_view = view.clone();
        let name_view = view.clone();
        let kind = form.kind.clone();
        rsx! {
            div { class: "pf-field",
                label { r#for: FIELD_IDS[1], "{kind_label}" }
                span { class: "lsel rul-select",
                    select {
                        id: FIELD_IDS[1],
                        value: "{kind}",
                        onchange: move |event| {
                            let kind = event.value();
                            kind_view
                                .update(move |ui| {
                                    change_except(&mut ui.protected, |form| form.kind = kind);
                                    Vec::new()
                                });
                        },
                        for own in WORKLOADS {
                            option { key: "{own}", value: "{own}", selected: own == kind, "{own}" }
                        }
                    }
                    {icons::chevron(13)}
                }
            }
            div { class: "pf-field",
                label { r#for: FIELD_IDS[2], "{name_label}" }
                input {
                    id: FIELD_IDS[2],
                    r#type: "text",
                    maxlength: NAME_CHARS,
                    spellcheck: "false",
                    autocomplete: "off",
                    value: "{form.name}",
                    "aria-describedby": "rul-name-help",
                    oninput: move |event| {
                        let name = event.value();
                        name_view
                            .update(move |ui| {
                                change_except(&mut ui.protected, |form| form.name = name);
                                Vec::new()
                            });
                    },
                }
                span { class: "pf-help", id: "rul-name-help", "{help}" }
            }
        }
    });
    let type_view = view.clone();
    let handles = view.handles;
    rsx! {
        div { class: "pf-fields rul-fields",
            div { class: "pf-field",
                label { r#for: FIELD_IDS[0], "{namespace_label}" }
                input {
                    id: FIELD_IDS[0],
                    r#type: "text",
                    maxlength: NAME_CHARS,
                    spellcheck: "false",
                    autocomplete: "off",
                    disabled: fixed,
                    value: "{form.namespace}",
                    onmounted: move |event| {
                        if !fixed {
                            focus_on_mount(handles, &event);
                        }
                    },
                    oninput: move |event| {
                        let namespace = event.value();
                        type_view
                            .update(move |ui| {
                                change_except(&mut ui.protected, |form| form.namespace = namespace);
                                Vec::new()
                            });
                    },
                }
            }
            {fields}
        }
    }
}

/// "Continue…": the host is asked for the popup, and the form closes. Offline it stays
/// ([`super::next_step`]).
pub(super) fn submit(view: &View) {
    if crate::protected::offline(&view.frame).is_some() {
        return;
    }
    let mut next = view.state.peek().protected.clone();
    let Some(command) = submit_except(&mut next) else {
        return;
    };
    send_and_close(view, command);
}

fn send_and_close(view: &View, command: Command) {
    send(&view.app.source, &view.frame, command);
    view.update(|ui| {
        ui.protected.policy = None;
        vec![Effect::Focus(FocusTarget::of_region(ui.focus))]
    });
}

/// "New rule…": the family when there are several, and what to start from. The YAML opens next.
fn new_dialog(view: &View, form: &NewRule) -> Element {
    let catalog = view.catalog();
    let title = catalog.text(keys::NEW_TITLE);
    let from = catalog.text(keys::NEW_FROM);
    let families = report(view)
        .map(|report| new_families(report, &view.frame.kinds))
        .unwrap_or_default();
    let switch = (families.len() > 1).then(|| {
        let buttons = families.iter().map(|family| {
            let family = *family;
            let on = family == form.family;
            let name = family_name(family, &families);
            let click_view = view.clone();
            rsx! {
                button {
                    key: "{name}",
                    class: if on { "on" } else { "" },
                    r#type: "button",
                    role: "radio",
                    "aria-checked": if on { "true" } else { "false" },
                    onclick: move |_| {
                        click_view
                            .update(move |ui| {
                                change_new(&mut ui.protected, |form| form.family = family);
                                Vec::new()
                            })
                    },
                    "{name}"
                }
            }
        });
        let label = catalog.text(kd_catalog::scans::keys::COL_TOOL);
        rsx! {
            div { class: "segm rul-tools", role: "radiogroup", "aria-label": "{label}", {buttons} }
        }
    });
    let models = MODELS.iter().enumerate().map(|(index, (id, name, about))| {
        let on = index == form.model;
        let (name, about) = (catalog.text(name), catalog.text(about));
        let click_view = view.clone();
        rsx! {
            div {
                key: "{id}",
                class: if on { "rul-model on" } else { "rul-model" },
                role: "radio",
                "aria-checked": if on { "true" } else { "false" },
                onclick: move |_| {
                    click_view
                        .update(move |ui| {
                            change_new(&mut ui.protected, |form| form.model = index);
                            Vec::new()
                        })
                },
                b { "{name}" }
                small { "{about}" }
            }
        }
    });
    // A rule of Gatekeeper is of a kind that its template makes: the template comes first.
    let id = MODELS[form.model.min(MODELS.len() - 1)].0;
    let note = if id.is_empty() {
        None
    } else if form.family == PolicyFamily::Gatekeeper {
        let ready = kd_shell::policy_models::is_ready(id, form.family, &view.frame.kinds);
        Some(if ready {
            keys::NEW_READY
        } else {
            keys::NEW_TEMPLATE
        })
    } else {
        Some(keys::NEW_NOTE)
    }
    .map(|key| catalog.text(key));
    let cancel_label = catalog.text(text::ACTION_CANCEL);
    let open_label = catalog.text(keys::OPEN_YAML);
    let open_view = view.clone();
    let enter_view = view.clone();
    let cancel_view = view.clone();
    let handles = view.handles;
    rsx! {
        div { class: "modal-scrim", "aria-hidden": "true" }
        div {
            class: "dialog protected-confirm rul-pop on-slab",
            role: "dialog",
            "aria-modal": "true",
            "aria-label": "{title}",
            h2 { "{title}" }
            {switch}
            div {
                class: "rul-models",
                role: "radiogroup",
                "aria-label": "{from}",
                tabindex: "0",
                onmounted: move |event| focus_on_mount(handles, &event),
                onkeydown: move |event| {
                    if enters(&event) {
                        event.prevent_default();
                        yaml(&enter_view);
                    }
                },
                {models}
            }
            if let Some(note) = note {
                div { class: "write-notes plain",
                    p { "{note}" }
                }
            }
            div { class: "dialog-actions",
                button {
                    class: "btn",
                    r#type: "button",
                    onclick: move |_| cancel(&cancel_view),
                    "{cancel_label}"
                }
                button {
                    class: "btn primary",
                    r#type: "button",
                    onclick: move |_| yaml(&open_view),
                    "{open_label}"
                }
            }
        }
    }
}

/// "Open the YAML": the editor of "Create from a YAML…", on the model.
fn yaml(view: &View) {
    let kinds = std::sync::Arc::clone(&view.frame.kinds);
    view.update(move |ui| open_yaml(ui, &kinds));
}

// ---------------------------------------------------------------- the popup of an order

/// What the popup of an order on a rule adds: the rows of its recap, then what it does. `None`:
/// the popup is about something else.
pub(super) fn popup(view: &View, request: &ConfirmationRequest) -> Option<(Element, Element)> {
    let ProtectedAction::OrderPolicy { object, order } = &request.action else {
        return None;
    };
    let facts = request
        .write
        .as_ref()
        .and_then(|write| write.policy.as_deref());
    let empty = kd_api::compliance::ComplianceReport::default();
    let read = report(view);
    let own = read.and_then(|report| crate::compliance::rule_of(report, object));
    let text = order_text(view.catalog(), read.unwrap_or(&empty), order, facts, own);
    let rows = text.rows.iter().enumerate().map(|(index, row)| {
        rsx! {
            div { key: "{index}", class: "recap-row",
                dt { "{row.label}" }
                dd {
                    if let Some(before) = &row.before {
                        "{before}"
                        span { class: "rul-arrow", " → " }
                        b { "{row.value}" }
                    } else {
                        "{row.value}"
                    }
                    if let Some(name) = &row.name {
                        " "
                        code { "{name}" }
                    }
                }
            }
        }
    });
    Some((rsx! { {rows} }, notes(view, &text)))
}

fn notes(view: &View, text: &OrderText) -> Element {
    rsx! {
        {text.breaking.as_ref().map(|breaking| now(view, breaking))}
        div { class: "write-notes plain rul-effect",
            for (index , line) in text.effects.iter().enumerate() {
                p { key: "{index}", "{line}" }
            }
        }
        if !text.notes.is_empty() {
            div { class: "write-notes", role: "note",
                for (index , line) in text.notes.iter().enumerate() {
                    p { key: "{index}", "{line}" }
                }
            }
        }
    }
}

/// Who breaks the rule now. The list is a stop of the keyboard: its arrows scroll it.
fn now(view: &View, breaking: &Breaking) -> Element {
    let handles = view.handles;
    let state = view.state;
    let rows = breaking
        .objects
        .iter()
        .enumerate()
        .map(|(index, (name, kind, namespace))| {
            rsx! {
                li { key: "{index}",
                    b { title: "{name}", "{name}" }
                    span { title: "{kind}", "{kind}" }
                    span { title: "{namespace}", "{namespace}" }
                }
            }
        });
    rsx! {
        div {
            class: "rul-now",
            tabindex: "0",
            role: "group",
            "aria-label": "{breaking.title}",
            onmounted: move |event| {
                remember_popup_button(handles, ConfirmButton::Names, event.data());
            },
            onfocus: move |_| popup_focused(state, ConfirmButton::Names),
            onblur: move |_| popup_blurred(state, ConfirmButton::Names),
            p { class: "cap", "{breaking.title}" }
            if !breaking.objects.is_empty() {
                ul { {rows} }
            }
            if let Some(more) = &breaking.more {
                p { class: "rest", "{more}" }
            }
            for (index , line) in breaking.skipped.iter().enumerate() {
                p { key: "{index}", class: "rest", "{line}" }
            }
        }
    }
}
