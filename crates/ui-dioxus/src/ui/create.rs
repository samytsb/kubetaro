//! "Créer depuis un YAML…" on screen: the editor of the text, what cannot be created over
//! it, and the popup that lists the objects.
//!
//! The rules are in [`crate::create`]; this module draws them. The text field is the one of
//! the YAML tab ([`super::edit`]) in a dialog that scrolls it, and the popup is the one of a
//! group ([`super::group`]).

use std::sync::Arc;

use dioxus::prelude::*;
use kd_api::Code;
use kd_api::codes::param;
use kd_api::create::{CreateConfirmation, CreateObject, CreateProblem, CreateReport};
use kd_catalog::create::keys;
use kd_catalog::group::keys as group_keys;
use kd_catalog::{Catalog, keys as words};

use super::View;
use super::protected::{
    DIMMED_REASON_ID, dimmed_action, dimmed_reason, focus_on_mount, leave, popup_blurred,
    popup_focused, press, reason_text, remember_popup_button, send,
};
use crate::create::{
    CreateStage, CreateUi, EditorLeave, can_stop, holds_text, leave_editor, leave_popup, shown_name,
};
use crate::group::GroupStep;
use crate::keys::{Effect, FocusTarget};
use crate::protected::{
    ActionKind, ConfirmButton, ConfirmPopup, GroupLeave, ProtectedModal, action_guarded,
    block_reason, modal,
};
use crate::text::display_safe;

/// The id of the text field.
pub const TEXT_ID: &str = "create-yaml";

/// The id of what is over the text field (its accessible description).
const PROBLEMS_ID: &str = "create-problems";

/// The id of the hidden reason of "Vérifier…".
const REASON_ID: &str = "create-check-reason";

/// The id of the hidden description of "Arrêter".
const STOP_NOTE_ID: &str = "create-stop-note";

/// Lines the text field shows before it grows.
const LINES: usize = 16;

/// Most names written after "Créés :" and "Pas envoyés :".
const LISTED: usize = 12;

fn plural(count: usize) -> u64 {
    u64::try_from(count).unwrap_or(u64::MAX)
}

/// What is on screen, when it is about a text to create.
fn stage(view: &View) -> Option<CreateStage> {
    match modal(&view.state.peek(), &view.host_data.peek().protected)? {
        ProtectedModal::Create(stage) => Some(stage),
        _ => None,
    }
}

// ------------------------------------------------------------------ what the buttons do

/// "Annuler" of the editor, "Continuer l'édition", or Escape anywhere; returns whether it
/// was about a text to create.
pub(super) fn cancel(view: &View) -> bool {
    match stage(view) {
        None => return false,
        Some(CreateStage::Popup(_)) => {
            leave_button(view, true);
        }
        Some(CreateStage::Editing | CreateStage::Leaving) => {
            let mut next = view.state.peek().clone();
            match leave_editor(&mut next) {
                EditorLeave::Close => close(view),
                EditorLeave::Stay => view.update(move |ui| {
                    ui.protected.create = next.protected.create;
                    Vec::new()
                }),
                EditorLeave::StopCheck(command) => {
                    send(&view.app.source, &view.frame, command);
                    let mut data = view.host_data;
                    data.with_mut(|data| data.protected.create.forget());
                    view.update(move |ui| {
                        ui.protected.create = next.protected.create;
                        Vec::new()
                    });
                }
            }
        }
    }
    true
}

/// "Annuler" or "Arrêter" of the popup, or Escape (`escape`); returns whether it was about a
/// text to create. "Annuler" goes back to the text.
pub(super) fn leave_button(view: &View, escape: bool) -> bool {
    if !matches!(stage(view), Some(CreateStage::Popup(_))) {
        return false;
    }
    let protected = view.host_data.peek().protected.clone();
    let mut next = view.state.peek().clone();
    match leave_popup(&mut next, &protected, escape) {
        GroupLeave::Cancel(command) => {
            send(&view.app.source, &view.frame, command);
            let mut data = view.host_data;
            data.with_mut(|data| data.protected.create.forget());
            view.update(|ui| {
                ui.protected.popup = ConfirmPopup::default();
                Vec::new()
            });
        }
        GroupLeave::Stop(command) => {
            send(&view.app.source, &view.frame, command);
            view.update(move |ui| {
                ui.protected.popup = next.protected.popup;
                Vec::new()
            });
        }
        GroupLeave::Stay | GroupLeave::Close => {}
    }
    true
}

/// The editor closes and its text is dropped; the focus goes back to its region.
fn close(view: &View) {
    let mut data = view.host_data;
    data.with_mut(|data| data.protected.create.forget());
    view.update(|ui| {
        ui.protected.create = None;
        vec![Effect::Focus(FocusTarget::of_region(ui.focus))]
    });
}

/// "Vérifier…".
fn check(view: &View) {
    if block_reason(&view.frame, ActionKind::Edit).is_some() {
        return;
    }
    let mut next = view.state.peek().clone();
    let mut create = view.host_data.peek().protected.create.clone();
    let Some(command) = crate::create::check(&mut next, &mut create) else {
        return;
    };
    let mut data = view.host_data;
    data.with_mut(|data| data.protected.create = create);
    view.update(move |ui| {
        ui.protected.create = next.protected.create;
        Vec::new()
    });
    send(&view.app.source, &view.frame, command);
}

// ------------------------------------------------------------------ drawing

/// The dialog of `stage`.
pub(super) fn dialog(view: &View, stage: CreateStage) -> Element {
    match (stage, &view.ui.protected.create) {
        (CreateStage::Popup(step), _) => match view.data.protected.create.confirmation.clone() {
            Some(confirmation) => popup(view, &confirmation, step),
            None => rsx! {},
        },
        (CreateStage::Leaving, _) => leave_dialog(view),
        (CreateStage::Editing, Some(create)) => editor(view, create),
        (CreateStage::Editing, None) => rsx! {},
    }
}

/// What the switch of context loses: the text, or the objects not sent yet.
pub(super) fn switch_note(view: &View) -> Option<String> {
    let step = crate::create::step(&view.ui.protected, &view.data.protected);
    if step == Some(GroupStep::Sending) {
        return Some(view.catalog().text(group_keys::SWITCH_NOTE));
    }
    holds_text(&view.ui.protected).then(|| view.catalog().text(keys::LEAVE_BODY))
}

/// The editor: the context, what cannot be created, the text, then "Annuler" and
/// "Vérifier…" (dimmed with its reason when the cluster cannot be asked).
fn editor(view: &View, create: &CreateUi) -> Element {
    let catalog = view.catalog();
    let data = &view.data.protected.create;
    let title = catalog.text(keys::TITLE);
    let context_label = catalog.text(words::CONFIRM_CONTEXT);
    let context = display_safe(view.frame.context_name().unwrap_or_default()).into_owned();
    let label = catalog.text(keys::TEXT);
    let placeholder = catalog.text(keys::PLACEHOLDER);
    let cancel_label = catalog.text(words::ACTION_CANCEL);
    let checking = create.checking.is_some();
    let check_label = catalog.text(if checking {
        words::EDIT_CHECKING
    } else {
        words::EDIT_CHECK
    });
    let reason = block_reason(&view.frame, ActionKind::Edit)
        .map(|(code, params)| reason_text(view, code, &params));
    let blank = create.is_blank();
    let dimmed = checking || reason.is_some();
    let described = reason.as_ref().map(|_| REASON_ID);
    let tooltip = reason.clone();
    let progress = data
        .checked()
        .filter(|progress| checking && progress.total > 1)
        .map(|progress| {
            catalog.text_with(
                keys::CHECKED,
                &[
                    ("done", &catalog.count(u64::from(progress.done))),
                    ("total", &catalog.count(u64::from(progress.total))),
                ],
            )
        });
    let draft = create.draft.as_str().to_string();
    let count = draft.split('\n').count();
    let numbers = (1..=count)
        .map(|line| line.to_string())
        .collect::<Vec<_>>()
        .join("\n");
    let rows = count.max(LINES);
    let over = match &data.report {
        Some(report) => Some(report_block(view, report)),
        None if !data.problems.is_empty() => Some(problems_block(view, &data.problems)),
        None => None,
    };
    let text_described = over.as_ref().map(|_| PROBLEMS_ID);
    let input_view = view.clone();
    let cancel_view = view.clone();
    let check_view = view.clone();
    let handles = view.handles;
    rsx! {
        div { class: "modal-scrim", "aria-hidden": "true" }
        div {
            class: "dialog create on-slab",
            role: "dialog",
            "aria-modal": "true",
            "aria-label": "{title}",
            h2 { "{title}" }
            dl { class: "recap",
                div { class: "recap-row",
                    dt { "{context_label}" }
                    dd { code { "{context}" } }
                }
            }
            {over}
            div { class: "create-text",
                div { class: "yaml yaml-edit",
                    pre { class: "yaml-gutter", "aria-hidden": "true", "{numbers}" }
                    textarea {
                        id: TEXT_ID,
                        class: "yaml-input",
                        "aria-label": "{label}",
                        "aria-describedby": text_described,
                        placeholder: "{placeholder}",
                        rows: "{rows}",
                        wrap: "off",
                        spellcheck: "false",
                        autocomplete: "off",
                        "autocapitalize": "off",
                        "autocorrect": "off",
                        readonly: checking,
                        value: "{draft}",
                        onmounted: move |event| focus_on_mount(handles, &event),
                        oninput: move |event: FormEvent| {
                            let value = event.value();
                            input_view
                                .update(move |ui| {
                                    crate::create::input(ui, value);
                                    Vec::new()
                                })
                        },
                    }
                }
            }
            div { class: "dialog-actions",
                span { class: "note", role: "status",
                    if let Some(progress) = progress {
                        "{progress}"
                    }
                }
                button {
                    class: "btn",
                    r#type: "button",
                    onclick: move |_| {
                        cancel(&cancel_view);
                    },
                    "{cancel_label}"
                }
                span { class: "dact", title: tooltip,
                    button {
                        class: "btn primary",
                        r#type: "button",
                        disabled: blank,
                        // While it runs and offline, it keeps the focus.
                        "aria-disabled": if dimmed { "true" },
                        "aria-describedby": described,
                        onclick: move |_| {
                            if !dimmed {
                                check(&check_view);
                            }
                        },
                        "{check_label}"
                    }
                    if let Some(reason) = reason {
                        span { id: REASON_ID, class: "protected-reason vh", "{reason}" }
                    }
                }
            }
        }
    }
}

/// Why the text cannot be created: how many reasons, then each one with its line.
fn problems_block(view: &View, problems: &[CreateProblem]) -> Element {
    let head = view
        .catalog()
        .text_count(keys::REJECTED, plural(problems.len()), &[]);
    rsx! {
        div { class: "edit-problem create-problems", role: "alert",
            // The id is on the sentence: WebKitGTK reads nothing of an element with that role.
            p { id: PROBLEMS_ID, class: "fail-title", "{head}" }
            for (index , problem) in problems.iter().enumerate() {
                {problem_item(view, index, problem)}
            }
        }
    }
}

/// A creation that did not reach its end: what stopped it, what was created, what was not
/// sent.
fn report_block(view: &View, report: &CreateReport) -> Element {
    let catalog = view.catalog();
    let head = catalog.text(keys::STOPPED);
    let named = |key: &str, objects: &[CreateObject]| {
        (!objects.is_empty())
            .then(|| catalog.text_with(key, &[("objects", &listed(catalog, objects))]))
    };
    let created = named(keys::CREATED, &report.created);
    let not_sent = named(keys::NOT_SENT, &report.not_sent);
    let stopped = report
        .stopped
        .as_ref()
        .map(|problem| problem_item(view, 0, problem));
    rsx! {
        div { class: "edit-problem create-problems", role: "alert",
            // The id is on the sentence: WebKitGTK reads nothing of an element with that role.
            p { id: PROBLEMS_ID, class: "fail-title", "{head}" }
            {stopped}
            if let Some(created) = created {
                p { "{created}" }
            }
            if let Some(not_sent) = not_sent {
                p { "{not_sent}" }
            }
        }
    }
}

/// One reason: its line in the text and its message, what to do, what the cluster
/// answered, and the command of a 403 to copy.
fn problem_item(view: &View, index: usize, problem: &CreateProblem) -> Element {
    let catalog = view.catalog();
    let CreateProblem {
        line,
        code,
        params,
        causes,
        ..
    } = problem;
    let message = reason_text(view, *code, params);
    // The message of a YAML that cannot be read says its line already.
    let line = line
        .filter(|_| *code != Code::EditInvalidYaml)
        .map(|line| catalog.text_with(keys::LINE, &[("line", &line.to_string())]));
    let command = params
        .get(param::COMMAND)
        .map(|command| display_safe(command).into_owned());
    // The command has its own line, and is what to do.
    let action = if command.is_some() {
        None
    } else {
        catalog
            .action_once(*code, params, view.frame.now)
            .map(|action| display_safe(&action).into_owned())
    };
    let answer = params
        .get(param::MESSAGE)
        .filter(|message| causes.is_empty() && !message.is_empty())
        .map(|message| {
            let message = display_safe(message).into_owned();
            catalog.text_with(words::DELETE_SERVER_MESSAGE, &[("message", &message)])
        });
    let causes: Vec<(usize, Option<String>, String)> = causes
        .iter()
        .enumerate()
        .map(|(index, cause)| super::edit::cause_line(index, cause))
        .collect();
    let command_id = format!("create-command-{index}");
    let copy_label = catalog.text(words::ACTION_COPY_COMMAND);
    let copied = command
        .as_deref()
        .and_then(|command| super::banner::copied_text(view, &command_id, command));
    let copy_text = command.clone().unwrap_or_default();
    let copy_view = view.clone();
    let copy_id = command_id.clone();
    rsx! {
        div { key: "{index}", class: "create-problem",
            p { class: "why",
                if let Some(line) = line {
                    span { class: "line", "{line}" }
                    " "
                }
                "{message}"
            }
            if let Some(answer) = answer {
                p { "{answer}" }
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
            if let Some(action) = action {
                p { "{action}" }
            }
            if let Some(command) = command {
                p { class: "edit-command",
                    code { id: "{command_id}", class: "selectable", "{command}" }
                }
                div { class: "edit-problem-actions",
                    button {
                        class: "btn small",
                        r#type: "button",
                        onclick: move |_| super::banner::copy_command(&copy_view, &copy_id, &copy_text),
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

/// "Deployment api, Service api et 3 de plus".
fn listed(catalog: &Catalog, objects: &[CreateObject]) -> String {
    let names = objects
        .iter()
        .take(LISTED)
        .map(|object| {
            display_safe(&format!("{} {}", object.kind_name, shown_name(object))).into_owned()
        })
        .collect::<Vec<_>>()
        .join(", ");
    let more = objects.len().saturating_sub(LISTED);
    if more == 0 {
        return names;
    }
    let more = catalog.text_with(group_keys::MORE, &[("count", &catalog.count(plural(more)))]);
    format!("{names} {more}")
}

/// "Abandonner ce texte ?": "Continuer l'édition" has the focus.
fn leave_dialog(view: &View) -> Element {
    let catalog = view.catalog();
    let title = catalog.text(keys::LEAVE_TITLE);
    let body = catalog.text(keys::LEAVE_BODY);
    let discard = catalog.text(words::EDIT_LEAVE_DISCARD);
    let keep = catalog.text(words::EDIT_LEAVE_KEEP);
    let discard_view = view.clone();
    let keep_view = view.clone();
    let handles = view.handles;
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
                    onclick: move |_| close(&discard_view),
                    "{discard}"
                }
                button {
                    class: "btn primary",
                    r#type: "button",
                    onmounted: move |event| focus_on_mount(handles, &event),
                    onclick: move |_| {
                        cancel(&keep_view);
                    },
                    "{keep}"
                }
            }
        }
    }
}

/// The popup: the context and the identity, every object in the order of its creation, what
/// to know, then "Annuler" (focused) and "Créer".
fn popup(view: &View, confirmation: &Arc<CreateConfirmation>, step: GroupStep) -> Element {
    let catalog = view.catalog();
    let objects = &confirmation.objects;
    let title = match objects.as_slice() {
        [only] => {
            let kind = display_safe(&only.kind_name).into_owned();
            let name = display_safe(&shown_name(only)).into_owned();
            catalog.text_with(keys::ASK_ONE, &[("kind", &kind), ("name", &name)])
        }
        _ => catalog.text_count(keys::ASK, plural(objects.len()), &[]),
    };
    let labels = [
        catalog.text(words::CONFIRM_CONTEXT),
        catalog.text(words::CONFIRM_IDENTITY),
    ];
    let context = display_safe(&confirmation.context).into_owned();
    let identity = display_safe(&confirmation.identity).into_owned();
    let request = confirmation.request;
    rsx! {
        div { class: "modal-scrim", "aria-hidden": "true" }
        div {
            class: "dialog protected-confirm group on-slab",
            role: "alertdialog",
            "aria-modal": "true",
            "aria-label": "{title}",
            h2 { "{title}" }
            dl { class: "recap",
                div { class: "recap-row",
                    dt { "{labels[0]}" }
                    dd { code { "{context}" } }
                }
                div { class: "recap-row",
                    dt { "{labels[1]}" }
                    dd { code { "{identity}" } }
                }
            }
            for id in std::iter::once(request) {
                {object_list(view, id, objects)}
            }
            {notes(catalog, confirmation)}
            for (id , step) in std::iter::once((request, step)) {
                {buttons(view, confirmation, id, step)}
            }
        }
    }
}

/// Every object: its kind, then `ns/name`.
fn object_list(view: &View, request: u64, objects: &[CreateObject]) -> Element {
    let catalog = view.catalog();
    let label = catalog.text(group_keys::OBJECTS);
    let kind_label = catalog.text(keys::KIND);
    let lines: Vec<(usize, String, Option<String>, String, String)> = objects
        .iter()
        .enumerate()
        .map(|(index, object)| {
            let kind = display_safe(&object.kind_name).into_owned();
            let name = display_safe(&shown_name(object)).into_owned();
            let namespace = object
                .namespace
                .as_deref()
                .map(|namespace| format!("{}/", display_safe(namespace)));
            let title = format!(
                "{} {} {}{name}",
                display_safe(&object.api_version),
                kind,
                namespace.as_deref().unwrap_or_default()
            );
            (index, kind, namespace, name, title)
        })
        .collect();
    let handles = view.handles;
    let state = view.state;
    rsx! {
        ul {
            key: "{request}",
            class: "group-list create-list",
            tabindex: "0",
            "aria-label": "{label}",
            onmounted: move |event| {
                remember_popup_button(handles, ConfirmButton::Names, event.data());
            },
            onfocus: move |_| popup_focused(state, ConfirmButton::Names),
            onblur: move |_| popup_blurred(state, ConfirmButton::Names),
            li { key: "head", class: "head", "aria-hidden": "true",
                span { class: "kind", "{kind_label}" }
                span { class: "obj", "{label}" }
            }
            for (index , kind , namespace , name , title) in lines {
                li { key: "{index}", title: "{title}",
                    span { class: "kind", "{kind}" }
                    span { class: "obj",
                        if let Some(namespace) = namespace {
                            span { class: "ns", "{namespace}" }
                        }
                        "{name}"
                    }
                }
            }
        }
    }
}

/// The order and what a refusal leaves, in a plain line; then, in the amber well, the
/// namespace the text does not name and the objects no dry run could check.
fn notes(catalog: &Catalog, confirmation: &CreateConfirmation) -> Element {
    let objects = &confirmation.objects;
    let order = (objects.len() > 1).then(|| catalog.text(keys::IN_ORDER));
    let defaulted = confirmation.defaulted.as_ref().map(|defaulted| {
        let namespace = display_safe(&defaulted.namespace).into_owned();
        catalog.text_count(
            keys::DEFAULTED,
            u64::from(defaulted.objects),
            &[("namespace", &namespace)],
        )
    });
    let unchecked = objects.iter().filter(|object| object.unchecked).count();
    let unchecked =
        (unchecked > 0).then(|| catalog.text_count(keys::UNCHECKED, plural(unchecked), &[]));
    let lines: Vec<(usize, String)> = [defaulted, unchecked]
        .into_iter()
        .flatten()
        .enumerate()
        .collect();
    rsx! {
        if let Some(order) = order {
            div { class: "write-notes plain",
                p { "{order}" }
            }
        }
        if !lines.is_empty() {
            div { class: "write-notes", role: "note",
                for (index , line) in lines {
                    p { key: "{index}", "{line}" }
                }
            }
        }
    }
}

/// "Annuler" (focused) and "Créer"; then where the creation is, and "Arrêter" (focused) in
/// place of "Annuler".
fn buttons(
    view: &View,
    confirmation: &CreateConfirmation,
    request: u64,
    step: GroupStep,
) -> Element {
    let catalog = view.catalog();
    let data = &view.data.protected;
    let sending = step == GroupStep::Sending;
    let guarded = if action_guarded(&view.ui, data) {
        " guarded"
    } else {
        ""
    };
    let submit = catalog.text(keys::SUBMIT);
    let action_class = format!("btn primary{}", if sending { "" } else { guarded });
    let safe_class = format!("btn{}", if sending { guarded } else { "" });
    let safe = catalog.text(if sending {
        group_keys::STOP
    } else {
        words::ACTION_CANCEL
    });
    // "Arrêter" keeps the focus when there is nothing left to stop: it is dimmed, never
    // `disabled`.
    let dimmed = sending && !can_stop(&view.ui.protected, data);
    let off = if sending { None } else { dimmed_action(view) };
    let note = sending.then(|| catalog.text(group_keys::STOP_NOTE));
    let running = sending.then(|| running(view, confirmation.objects.len()));
    let step_name = if sending { "sending" } else { "asking" };
    let handles = view.handles;
    let state = view.state;
    let safe_view = view.clone();
    let press_view = view.clone();
    rsx! {
        div { key: "{request}-{step_name}", class: "dialog-actions",
            {running}
            button {
                class: "{safe_class}",
                r#type: "button",
                title: note.clone(),
                "aria-disabled": if dimmed { Some("true") } else { None },
                "aria-describedby": if sending { Some(STOP_NOTE_ID) } else { None },
                onmounted: move |event| {
                    remember_popup_button(handles, ConfirmButton::Cancel, event.data());
                    focus_on_mount(handles, &event);
                },
                onfocus: move |_| popup_focused(state, ConfirmButton::Cancel),
                onblur: move |_| popup_blurred(state, ConfirmButton::Cancel),
                onclick: move |_| leave(&safe_view, false),
                "{safe}"
                if let Some(note) = &note {
                    span { id: STOP_NOTE_ID, class: "vh", "{note}" }
                }
            }
            button {
                class: "{action_class}",
                r#type: "button",
                disabled: sending,
                title: off.clone(),
                "aria-disabled": off.is_some().then_some("true"),
                "aria-describedby": off.is_some().then_some(DIMMED_REASON_ID),
                onmounted: move |event| {
                    remember_popup_button(handles, ConfirmButton::Action, event.data());
                },
                onfocus: move |_| popup_focused(state, ConfirmButton::Action),
                onblur: move |_| popup_blurred(state, ConfirmButton::Action),
                onclick: move |_| press(&press_view),
                "{submit}"
            }
            {dimmed_reason(off.as_deref())}
        }
    }
}

/// "2 sur 5" and its thin bar.
fn running(view: &View, total: usize) -> Element {
    let catalog = view.catalog();
    let done = view
        .data
        .protected
        .create
        .created()
        .map_or(0, |progress| progress.done);
    let text = catalog.text_with(
        group_keys::PROGRESS,
        &[
            ("done", &catalog.count(u64::from(done))),
            ("total", &catalog.count(plural(total))),
        ],
    );
    let filled =
        100.0 * f64::from(done) / f64::from(u32::try_from(total.max(1)).unwrap_or(u32::MAX));
    rsx! {
        div { class: "group-progress",
            div { class: "line",
                span { class: "n", "{text}" }
                div {
                    class: "track",
                    role: "progressbar",
                    "aria-valuemin": "0",
                    "aria-valuemax": "{total}",
                    "aria-valuenow": "{done}",
                    "aria-valuetext": "{text}",
                    div { class: "fill", width: "{filled:.1}%" }
                }
            }
        }
    }
}
