//! The bar of the checked rows, and the popup of a group action (V10, L8).
//!
//! The rules are in [`crate::group`] and [`crate::protected`]; this module draws them. The
//! bar lies over the rows of the list, which keeps room for it. The popup is one dialog
//! that never moves while it works: it asks with every object it will touch, then counts
//! the answers on the line of its buttons; what was not accepted stays, reason by reason.

use std::rc::Rc;
use std::sync::Arc;

use dioxus::prelude::*;
use kd_api::codes::param;
use kd_api::group::{
    GroupAction, GroupConfirmation, GroupEnd, GroupNote, GroupReason, GroupReport,
};
use kd_api::helm::is_release;
use kd_api::protected::MAX_REPLICAS;
use kd_api::view::TableId;
use kd_api::{Kind, ObjectKey};
use kd_catalog::group::{effect_key, end_key, keys, title_key, unanswered_key};
use kd_catalog::operate::keys as operated;
use kd_catalog::{Catalog, PluralForm, keys as words};

use super::protected::{
    DIMMED_REASON_ID, cancel, dimmed_action, dimmed_reason, focus_on_mount, leave, popup_blurred,
    popup_focused, press, reason_text, remember_popup_button, replicas_field, submit_scale,
};
use super::row_menu::nav_table;
use super::{View, icons};
use crate::actions::ObjectAction;
use crate::clipboard;
use crate::group::{GroupScale, GroupStep, can_stop, kind_of, kind_word, progress, stopping};
use crate::keys::{Effect, FocusTarget};
use crate::protected::{ConfirmButton, action_guarded};
use crate::shortcuts::Stroke;
use crate::text::display_safe;

/// The id of the hidden text "Copier les noms" copies where the webview copies.
pub const NAMES_ELEMENT_ID: &str = "kd-check-names";

/// Most namespaces, and most names of objects left out, written in the popup: the tooltip
/// has them all.
const LISTED: usize = 5;

/// How many characters of a uid the popup shows: the tooltip has it whole.
const UID_CHARS: usize = 8;

/// A count for the plural forms of the catalog.
fn plural(count: usize) -> u64 {
    u64::try_from(count).unwrap_or(u64::MAX)
}

/// The Kubernetes word for `count` objects of `kind`.
fn word(view: &View, kind: Kind, count: usize) -> String {
    let catalog = view.catalog();
    let one = catalog.locale().plural_form(plural(count)) == PluralForm::One;
    if is_release(kind) && !one {
        return catalog.text(kd_catalog::compare::keys::RELEASES);
    }
    let name = super::kinds::kind_name(view, kind);
    kind_word(catalog, &view.frame.kinds, &name, count)
}

/// "5 Pods sélectionnés".
pub(super) fn count_text(view: &View, kind: Kind, count: usize) -> String {
    let word = word(view, kind, count);
    view.catalog()
        .text_count(keys::BAR_COUNT, plural(count), &[("kind", &word)])
}

/// "Copier les noms": the names, one per line (never a value), then how many.
pub(super) fn copy_names(view: &View, names: &str) {
    let count = names.lines().count();
    super::banner::copy_text(view, NAMES_ELEMENT_ID, names, move |view| {
        let mut data = view.host_data;
        data.with_mut(|data| data.protected.names_copied(count));
    });
}

/// The words of an action on the checked rows: the ones of one object, but "Copier les
/// noms".
pub(super) fn label(view: &View, action: ObjectAction) -> String {
    match action {
        ObjectAction::CopyName => view.catalog().text(keys::BAR_COPY_NAMES),
        _ => super::actions::label(view, action),
    }
}

// ------------------------------------------------------------------ the bar

/// The bar of the checked rows of `table`, at the bottom of the list, while one row is
/// checked: how many, how many of them the filter hides, their actions
/// ([`crate::group::offered`]) and a cross that clears. A press in it leaves the focus
/// in the list.
pub(super) fn selection_bar(view: &View, table: TableId) -> Element {
    let list = nav_table(&view.frame, table);
    let checks = view.ui.table(table).checks(list.checks());
    let count = checks.count();
    let Some(kind) = kind_of(list).filter(|_| count > 0) else {
        return rsx! {};
    };
    let catalog = view.catalog();
    let word = word(view, kind, count);
    let text = count_text(view, kind, count);
    // "12", "Pods", then the word a narrow list drops.
    let (number, said) = text
        .split_once(word.as_str())
        .map(|(number, said)| (number.trim_end().to_string(), said.to_string()))
        .unwrap_or((text.clone(), String::new()));
    let hidden = checks.hidden();
    let hidden = (hidden > 0).then(|| {
        [keys::BAR_HIDDEN, keys::BAR_HIDDEN_SHORT]
            .map(|key| catalog.text_count(key, plural(hidden), &[]))
    });
    let offered = crate::group::offered(&view.frame, &view.data.protected, list, &checks);
    // The words a narrow list has room for depend on how many actions there are, and on
    // whether the bar says how many rows are hidden.
    let size = match offered.len() {
        0..=2 => "",
        3 | 4 => " many",
        _ => " many most",
    };
    let hides = if hidden.is_some() { " hides" } else { "" };
    let class = format!("selbar on-slab{size}{hides}");
    let buttons: Vec<Element> = offered
        .into_iter()
        .enumerate()
        .map(|(index, (action, block))| {
            let reason = block.map(|(code, params)| reason_text(view, code, &params));
            bar_button(view, table, index, action, reason)
        })
        .collect();
    let names = clipboard::COPIES_IN_WEBVIEW.then(|| crate::group::names(&checks, list));
    let name = catalog.text(keys::BAR_NAME);
    let clear = catalog.text(keys::BAR_CLEAR);
    let clear_view = view.clone();
    rsx! {
        div { class: "selbar-slot",
            div {
                class: "{class}",
                role: "toolbar",
                "aria-label": "{name}",
                onmousedown: move |event: MouseEvent| event.prevent_default(),
                span { class: "count", role: "status",
                    b { "{number}" }
                    span { class: "word", " {word}" }
                    span { class: "long", "{said}" }
                    if let Some([whole, short]) = hidden {
                        span { class: "hid",
                            span { class: "whole", " · {whole}" }
                            span { class: "short", " · {short}" }
                        }
                    }
                }
                span { class: "sep", "aria-hidden": "true" }
                {buttons.into_iter()}
                span { class: "sep", "aria-hidden": "true" }
                button {
                    class: "act clear",
                    r#type: "button",
                    title: "{clear}",
                    "aria-label": "{clear}",
                    onclick: move |_| {
                        clear_view
                            .update(|ui| {
                                let mut effects = crate::checks::clear(ui, nav_table(&clear_view.frame, table))
                                    .unwrap_or_default();
                                effects.push(Effect::Focus(FocusTarget::Table));
                                effects
                            });
                    },
                    {icons::close(14)}
                    span { class: "kbd", "esc" }
                }
                if let Some(names) = names {
                    pre { id: NAMES_ELEMENT_ID, class: "copy-source selectable", "aria-hidden": "true", "{names}" }
                }
            }
        }
    }
}

/// A button of the bar. Dimmed, it says why in its tooltip and its description, and does
/// nothing.
fn bar_button(
    view: &View,
    table: TableId,
    index: usize,
    action: ObjectAction,
    reason: Option<String>,
) -> Element {
    let text = label(view, action);
    let icon = super::actions::icon_of(action).map_or_else(|| icons::copy(14), |icon| icon(14));
    let class = match action {
        ObjectAction::Delete => "act danger",
        ObjectAction::CopyName => "act copy",
        _ => "act",
    };
    let disabled = reason.is_some();
    let reason_id = format!("kd-selbar-reason-{index}");
    let title = reason.clone().unwrap_or_else(|| text.clone());
    let click_view = view.clone();
    rsx! {
        button {
            key: "{index}",
            class: "{class}",
            r#type: "button",
            title: "{title}",
            "aria-label": "{text}",
            "aria-disabled": if disabled { "true" } else { "false" },
            "aria-describedby": if disabled { Some(reason_id.clone()) } else { None },
            onclick: move |_| {
                if disabled {
                    return;
                }
                click_view
                    .update(|ui| {
                        crate::group::run(ui, nav_table(&click_view.frame, table), action)
                    });
            },
            {icon}
            span { class: "t", "{text}" }
            if action == ObjectAction::Delete {
                span { class: "kbd", {view.cap(Stroke::CommandBackspace)} }
            }
            if let Some(reason) = reason {
                span { id: "{reason_id}", class: "vh", "{reason}" }
            }
        }
    }
}

// ------------------------------------------------------------------ the replicas

/// "Mettre à l'échelle…" of the checked workloads: one count for all, then "Continuer…",
/// which only asks the host for the popup. The field starts empty: they may have
/// different counts.
pub(super) fn scale_dialog(view: &View, dialog: &GroupScale) -> Element {
    let catalog = view.catalog();
    let list = nav_table(&view.frame, dialog.table);
    let count = view.ui.table(dialog.table).checks(list.checks()).count();
    let word = kind_of(list)
        .map(|kind| word(view, kind, count))
        .unwrap_or_default();
    let title = title(catalog, GroupAction::Scale { replicas: 0 }, count, &word);
    let context_label = catalog.text(words::CONFIRM_CONTEXT);
    let context = view
        .frame
        .context_name()
        .map(|context| display_safe(context).into_owned())
        .unwrap_or_default();
    let bounds = catalog.text_with(words::SCALE_BOUNDS, &[("max", &MAX_REPLICAS.to_string())]);
    let cancel_label = catalog.text(words::ACTION_CANCEL);
    let continue_label = catalog.text(words::SCALE_CONTINUE);
    let ready = dialog.replicas().is_some();
    let field = replicas_field(view, &dialog.value, bounds, |ui, text| {
        if let Some(dialog) = ui.protected.group.scale.as_mut() {
            dialog.value = text;
        }
    });
    let cancel_view = view.clone();
    let submit_view = view.clone();
    rsx! {
        div { class: "modal-scrim", "aria-hidden": "true" }
        div {
            class: "dialog protected-confirm port-forward scale on-slab",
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
            {field}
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
                    disabled: !ready,
                    onclick: move |_| submit_scale(&submit_view),
                    "{continue_label}"
                }
            }
        }
    }
}

// ------------------------------------------------------------------ the popup

/// "Supprimer 5 Pods".
fn title(catalog: &Catalog, action: GroupAction, count: usize, word: &str) -> String {
    catalog.text_with(
        title_key(action),
        &[("count", &catalog.count(plural(count))), ("kind", word)],
    )
}

/// The popup of the group at `step`.
pub(super) fn dialog(view: &View, step: GroupStep) -> Element {
    let group = &view.data.protected.group;
    let Some(confirmation) = group.confirmation.clone() else {
        return rsx! {};
    };
    match (step, group.report.clone()) {
        (GroupStep::Result, Some(report)) => result_dialog(view, &confirmation, &report),
        _ => ask_dialog(view, &confirmation, step),
    }
}

/// The popup before and while the requests go: what the button does, on what, every
/// object with its uid, the consequences, what is left out. It stays the same while it
/// sends: only the line of the buttons changes.
fn ask_dialog(view: &View, confirmation: &Arc<GroupConfirmation>, step: GroupStep) -> Element {
    let catalog = view.catalog();
    let action = confirmation.action;
    let count = confirmation.objects.len();
    let word = kind_word(catalog, &view.frame.kinds, &confirmation.kind_name, count);
    let title = title(catalog, action, count, &word);
    let recap = recap(view, confirmation, true);
    let notes = notes(view, confirmation);
    let option = option(view, action);
    let skipped = skipped(view, &confirmation.skipped);
    let head = ObjectsHead {
        objects: catalog.text(keys::OBJECTS),
        change: match action {
            GroupAction::Scale { .. } => Some(catalog.text(words::SCALE_REPLICAS)),
            GroupAction::Trigger => Some(catalog.text(words::CONFIRM_JOB)),
            _ => None,
        },
        uid: catalog.text(words::CONFIRM_UID),
        empty: catalog.text(words::TABLE_CELL_EMPTY),
    };
    // The box ticked: another request, the same popup.
    let request = view
        .ui
        .protected
        .popup
        .first
        .map_or(confirmation.request, |(first, _)| first);
    let handles = view.handles;
    let state = view.state;
    rsx! {
        div { class: "modal-scrim", "aria-hidden": "true" }
        div {
            class: "dialog protected-confirm group on-slab",
            role: "alertdialog",
            "aria-modal": "true",
            "aria-label": "{title}",
            h2 { "{title}" }
            {recap}
            for id in std::iter::once(request) {
                GroupObjects {
                    key: "{id}",
                    confirmation: confirmation.clone(),
                    head: head.clone(),
                    onmounted: move |element| {
                        remember_popup_button(handles, ConfirmButton::Names, element)
                    },
                    onfocus: move |()| popup_focused(state, ConfirmButton::Names),
                    onblur: move |()| popup_blurred(state, ConfirmButton::Names),
                }
            }
            {skipped}
            {notes}
            {option}
            for (id , step) in std::iter::once((request, step)) {
                {ask_buttons(view, confirmation, id, step)}
            }
        }
    }
}

/// The line of the buttons: "Annuler" (focused) and the action, then where the group is
/// and "Arrêter" (focused) in place of "Annuler".
fn ask_buttons(
    view: &View,
    confirmation: &GroupConfirmation,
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
    let submit = submit_label(catalog, confirmation);
    let style = if matches!(
        confirmation.action,
        GroupAction::Delete | GroupAction::Sync { prune: true }
    ) {
        "danger"
    } else {
        "primary"
    };
    let action_class = format!("btn {style}{}", if sending { "" } else { guarded });
    let safe_class = format!("btn{}", if sending { guarded } else { "" });
    let safe = catalog.text(if sending {
        keys::STOP
    } else {
        words::ACTION_CANCEL
    });
    // "Arrêter" keeps the focus when there is nothing left to stop: it is dimmed, never
    // `disabled`.
    let dimmed = sending && !can_stop(&view.ui.protected, data);
    let off = if sending { None } else { dimmed_action(view) };
    let note = sending.then(|| catalog.text(keys::STOP_NOTE));
    let running = sending.then(|| running(view));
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

/// The id of the hidden description of "Arrêter".
const STOP_NOTE_ID: &str = "kd-group-stop-note";

/// "3 sur 5" and its thin bar; under them, how many were not accepted so far and how many
/// answers a stopped group still waits for.
fn running(view: &View) -> Element {
    let catalog = view.catalog();
    let group = &view.data.protected.group;
    let Some(progress) = progress(group) else {
        return rsx! {};
    };
    let done = progress.accepted.saturating_add(progress.refused);
    let total = progress.total.max(1);
    let text = catalog.text_with(
        keys::PROGRESS,
        &[
            ("done", &catalog.count(u64::from(done))),
            ("total", &catalog.count(u64::from(progress.total))),
        ],
    );
    let filled = 100.0 * f64::from(done) / f64::from(total);
    let refused = (progress.refused > 0)
        .then(|| catalog.text_count(keys::NOT_ACCEPTED, u64::from(progress.refused), &[]));
    let stopping = stopping(&view.ui.protected, group)
        .then(|| catalog.text_count(keys::STOPPING, u64::from(progress.in_flight), &[]));
    rsx! {
        div { class: "group-progress",
            div { class: "line",
                span { class: "n", "{text}" }
                div {
                    class: "track",
                    role: "progressbar",
                    "aria-valuemin": "0",
                    "aria-valuemax": "{progress.total}",
                    "aria-valuenow": "{done}",
                    "aria-valuetext": "{text}",
                    div { class: "fill", width: "{filled:.1}%" }
                }
            }
            div { class: "line said", role: "status",
                if let Some(refused) = refused {
                    span { class: "no", "{refused}" }
                }
                if let Some(stopping) = stopping {
                    span { "{stopping}" }
                }
            }
        }
    }
}

/// The verb on the action button: the one of a single action, "Créer 3 Jobs" for a
/// trigger.
fn submit_label(catalog: &Catalog, confirmation: &GroupConfirmation) -> String {
    let key = match confirmation.action {
        GroupAction::Delete => words::CONFIRM_DELETE_SUBMIT,
        GroupAction::Scale { .. } => words::CONFIRM_SCALE_SUBMIT,
        GroupAction::Restart => words::CONFIRM_RESTART_SUBMIT,
        GroupAction::Cordon {
            unschedulable: true,
        } => words::CONFIRM_CORDON_SUBMIT,
        GroupAction::Cordon {
            unschedulable: false,
        } => words::CONFIRM_UNCORDON_SUBMIT,
        GroupAction::Suspend { suspend: true } => words::CONFIRM_SUSPEND_SUBMIT,
        GroupAction::Suspend { suspend: false } => words::CONFIRM_RESUME_SUBMIT,
        GroupAction::Trigger => {
            let count = plural(confirmation.objects.len());
            return catalog.text_count(keys::SUBMIT_TRIGGER, count, &[]);
        }
        GroupAction::Refresh { .. } => operated::REFRESH_SUBMIT,
        GroupAction::Sync { prune: false } => operated::SYNC_SUBMIT,
        GroupAction::Sync { prune: true } => operated::SYNC_SUBMIT_PRUNE,
        GroupAction::Resync => operated::RESYNC_SUBMIT,
    };
    catalog.text(key)
}

/// The box to tick of a refresh or a sync, and under it what a prune does.
fn option(view: &View, action: GroupAction) -> Element {
    let (label, on, prunes) = match action {
        GroupAction::Refresh { hard } => (operated::REFRESH_HARD, hard, false),
        GroupAction::Sync { prune } => (operated::SYNC_PRUNE, prune, prune),
        _ => return rsx! {},
    };
    let tick_box = super::operate::option_box(view, label, on);
    let prunes = prunes.then(|| {
        [keys::EFFECT_SYNC_PRUNE, words::DELETE_CONSEQUENCE_FINAL]
            .map(|key| view.catalog().text(key))
    });
    rsx! {
        {tick_box}
        if let Some([line, last]) = prunes {
            div { class: "delete-consequences", role: "note",
                p { "{line}" }
                p { class: "final", "{last}" }
            }
        }
    }
}

/// The context and the identity; with `places`, the namespaces with their counts and the
/// new count of a scale.
fn recap(view: &View, confirmation: &GroupConfirmation, places: bool) -> Element {
    let catalog = view.catalog();
    let labels = [
        catalog.text(words::CONFIRM_CONTEXT),
        catalog.text(words::CONFIRM_IDENTITY),
        catalog.text(words::SCALE_REPLICAS),
    ];
    let context = display_safe(&confirmation.context).into_owned();
    let identity = display_safe(&confirmation.identity).into_owned();
    let namespaces = &confirmation.namespaces;
    let one = namespaces.len() == 1;
    let namespaces_label = catalog.text(if one {
        words::CONFIRM_NAMESPACE
    } else {
        keys::NAMESPACES
    });
    let listed: Vec<(usize, String, Option<String>)> = namespaces
        .iter()
        .take(LISTED)
        .enumerate()
        .map(|(index, namespace)| {
            let count = (!one).then(|| catalog.count(u64::from(namespace.count)));
            (index, display_safe(&namespace.name).into_owned(), count)
        })
        .collect();
    let more = more(catalog, namespaces.len().saturating_sub(LISTED));
    let every: Vec<String> = namespaces
        .iter()
        .map(|namespace| counted_name(catalog, &namespace.name, namespace.count))
        .collect();
    let every = every.join(", ");
    let replicas = match confirmation.action {
        GroupAction::Scale { replicas } if places => Some(replicas.to_string()),
        _ => None,
    };
    rsx! {
        dl { class: "recap",
            div { class: "recap-row",
                dt { "{labels[0]}" }
                dd { code { "{context}" } }
            }
            div { class: "recap-row",
                dt { "{labels[1]}" }
                dd { code { "{identity}" } }
            }
            if places && !listed.is_empty() {
                div { class: "recap-row",
                    dt { "{namespaces_label}" }
                    dd { class: "group-ns", title: "{every}",
                        for (index , name , count) in listed {
                            span { key: "{index}",
                                code { "{name}" }
                                if let Some(count) = count {
                                    " "
                                    span { class: "n", "{count}" }
                                }
                            }
                        }
                        if let Some(more) = more {
                            span { class: "n", "{more}" }
                        }
                    }
                }
            }
            if let Some(replicas) = replicas {
                div { class: "recap-row",
                    dt { "{labels[2]}" }
                    dd { code { "{replicas}" } }
                }
            }
        }
    }
}

/// "et 3 de plus", past what is listed.
fn more(catalog: &Catalog, count: usize) -> Option<String> {
    (count > 0).then(|| {
        let count = catalog.count(plural(count));
        catalog.text_with(keys::MORE, &[("count", &count)])
    })
}

/// "api (7)".
fn counted_name(catalog: &Catalog, name: &str, count: u32) -> String {
    let count = catalog.count(u64::from(count));
    catalog.text_with(
        keys::NAMESPACE_COUNT,
        &[("name", display_safe(name).as_ref()), ("count", &count)],
    )
}

/// "api, web et 3 de plus".
fn listed(catalog: &Catalog, names: &[String], rest: usize) -> String {
    let names: Vec<_> = names.iter().map(|name| display_safe(name)).collect();
    let names = names.join(", ");
    match more(catalog, rest) {
        Some(more) => format!("{names} {more}"),
        None => names,
    }
}

/// A line about `count` objects that names what acts on them; without the parentheses
/// when the app holds no name.
fn note_line(catalog: &Catalog, key: &str, count: u32, name: &str, names: &str) -> String {
    let line = catalog.text_count(key, u64::from(count), &[(name, names)]);
    if names.is_empty() {
        line.replace(" ()", "")
    } else {
        line
    }
}

/// What the action does beyond the objects: the consequences of a delete, "Une
/// suppression ne s'annule pas" last; for a write what it does in a plain line, then what
/// may set it back, in the amber well.
fn notes(view: &View, confirmation: &GroupConfirmation) -> Element {
    let catalog = view.catalog();
    let lines: Vec<(usize, String)> = confirmation
        .notes
        .iter()
        .map(|note| match note {
            GroupNote::Namespaces { count, names, more } => note_line(
                catalog,
                keys::NOTE_NAMESPACES,
                *count,
                "names",
                &listed(catalog, names, *more as usize),
            ),
            GroupNote::Definitions { kinds, more, .. } => catalog.text_with(
                keys::NOTE_DEFINITIONS,
                &[("names", &listed(catalog, kinds, *more as usize))],
            ),
            GroupNote::Recreated {
                objects,
                owners,
                more,
            } => {
                let owners: Vec<String> = owners
                    .iter()
                    .map(|owner| {
                        let name = format!("{} {}", owner.kind, owner.name);
                        counted_name(catalog, &name, owner.count)
                    })
                    .collect();
                let owners = listed(catalog, &owners, *more as usize);
                note_line(catalog, keys::NOTE_RECREATED, *objects, "owners", &owners)
            }
            GroupNote::Dependents { known, .. } => match known {
                Some(known) => {
                    catalog.text_count(keys::NOTE_DEPENDENTS_KNOWN, u64::from(*known), &[])
                }
                None => catalog.text(keys::NOTE_DEPENDENTS),
            },
            GroupNote::Autoscalers {
                objects,
                names,
                more,
            } => note_line(
                catalog,
                keys::NOTE_AUTOSCALER,
                *objects,
                "names",
                &listed(catalog, names, *more as usize),
            ),
            GroupNote::ArgoCd {
                objects,
                applications,
                more,
            } => note_line(
                catalog,
                keys::NOTE_ARGO,
                *objects,
                "names",
                &listed(catalog, applications, *more as usize),
            ),
            GroupNote::NoPeriodicRefresh { objects } => {
                catalog.text_count(keys::NOTE_NO_PERIODIC, u64::from(*objects), &[])
            }
        })
        .enumerate()
        .collect();
    if confirmation.action == GroupAction::Delete {
        let last = catalog.text(words::DELETE_CONSEQUENCE_FINAL);
        return rsx! {
            div { class: "delete-consequences",
                for (index , line) in lines {
                    p { key: "{index}", "{line}" }
                }
                p { key: "final", class: "final", "{last}" }
            }
        };
    }
    let effect = effect_key(confirmation.action).map(|key| catalog.text(key));
    rsx! {
        if let Some(effect) = effect {
            div { class: "write-notes plain",
                p { "{effect}" }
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

/// What is left out, one line per reason with the names: the popup says it before
/// anything is sent.
fn skipped(view: &View, reasons: &[GroupReason]) -> Element {
    if reasons.is_empty() {
        return rsx! {};
    }
    let catalog = view.catalog();
    let lines: Vec<(usize, String, String, String)> = reasons
        .iter()
        .enumerate()
        .map(|(index, reason)| {
            let why = why(view, reason);
            let line = catalog.text_count(
                keys::SKIPPED,
                plural(reason.objects.len()),
                &[("reason", &why)],
            );
            let names: Vec<String> = reason
                .objects
                .iter()
                .map(super::detail::qualified)
                .collect();
            let rest = names.len().saturating_sub(LISTED);
            let shown = listed(catalog, &names[..names.len() - rest], rest);
            (index, line, shown, names.join("\n"))
        })
        .collect();
    rsx! {
        div { class: "write-notes group-skipped", role: "note",
            for (index , line , shown , every) in lines {
                // On the names: a title on the line would be its name for a screen reader.
                p { key: "{index}",
                    "{line} · "
                    code { title: "{every}", "{shown}" }
                }
            }
        }
    }
}

/// The message of a reason, without the name of the only object it is about: the names
/// are listed beside it.
fn why(view: &View, reason: &GroupReason) -> String {
    let mut params = reason.params.clone();
    params.remove(param::NAME);
    params.remove(param::NAMESPACE);
    reason_text(view, reason.code, &params)
}

/// The words at the head of the box of names.
#[derive(Debug, Clone, PartialEq)]
struct ObjectsHead {
    objects: String,
    /// "Réplicas" for a scale, "Nouveau Job" for a trigger.
    change: Option<String>,
    uid: String,
    /// "—", for a count the app does not hold.
    empty: String,
}

/// One object of the box of names, as drawn.
struct ObjectLine {
    index: usize,
    namespace: Option<String>,
    name: String,
    change: Option<String>,
    uid: String,
    /// The whole line, with the whole uid.
    title: String,
}

/// `ns/` and the name of an object.
fn place(namespace: Option<&str>, name: &str) -> (Option<String>, String) {
    (
        namespace.map(|namespace| format!("{}/", display_safe(namespace))),
        display_safe(name).into_owned(),
    )
}

/// The box of the objects: every one the button sends for, in the order of the list. A
/// component of its own, whose props do not change while the group runs: a progress
/// event never draws a thousand lines again.
#[component]
fn GroupObjects(
    confirmation: Arc<GroupConfirmation>,
    head: ObjectsHead,
    onmounted: EventHandler<Rc<MountedData>>,
    onfocus: EventHandler<()>,
    onblur: EventHandler<()>,
) -> Element {
    let lines: Vec<ObjectLine> = confirmation
        .objects
        .iter()
        .enumerate()
        .map(|(index, object)| {
            let (namespace, name) = place(object.namespace.as_deref(), &object.name);
            let uid = display_safe(&object.uid).into_owned();
            let change = match confirmation.action {
                GroupAction::Scale { replicas } => Some(format!(
                    "{} → {replicas}",
                    object
                        .replicas
                        .map_or_else(|| head.empty.clone(), |held| held.to_string())
                )),
                GroupAction::Trigger => object
                    .job
                    .as_deref()
                    .map(|job| display_safe(job).into_owned()),
                _ => None,
            };
            let mut title = format!("{}{name}", namespace.as_deref().unwrap_or_default());
            if let Some(change) = &change {
                title.push_str(&format!(" · {change}"));
            }
            title.push_str(&format!(" · {} {uid}", head.uid));
            ObjectLine {
                index,
                namespace,
                name,
                change,
                uid: uid.chars().take(UID_CHARS).collect(),
                title,
            }
        })
        .collect();
    let class = match confirmation.action {
        GroupAction::Trigger => "group-list jobs",
        _ => "group-list",
    };
    rsx! {
        ul {
            class: "{class}",
            tabindex: "0",
            "aria-label": "{head.objects}",
            onmounted: move |event: MountedEvent| onmounted.call(event.data()),
            onfocus: move |_| onfocus.call(()),
            onblur: move |_| onblur.call(()),
            li { key: "head", class: "head", "aria-hidden": "true",
                span { class: "obj", "{head.objects}" }
                if let Some(change) = &head.change {
                    span { class: "change", "{change}" }
                }
                span { class: "uid", "{head.uid}" }
            }
            for line in lines {
                li { key: "{line.index}", title: "{line.title}",
                    span { class: "obj",
                        if let Some(namespace) = line.namespace {
                            span { class: "ns", "{namespace}" }
                        }
                        "{line.name}"
                    }
                    if let Some(change) = line.change {
                        span { class: "change", "{change}" }
                    }
                    span { class: "uid", "{line.uid}" }
                }
            }
        }
    }
}

// ------------------------------------------------------------------ the result

/// The popup once the group ended with something not accepted: how many were, one well
/// per reason, what was not sent and why, then "Fermer".
fn result_dialog(view: &View, confirmation: &GroupConfirmation, report: &GroupReport) -> Element {
    let catalog = view.catalog();
    let total = catalog.count(u64::from(report.total));
    let accepted = catalog.text_count(
        keys::RESULT_ACCEPTED,
        u64::from(report.accepted),
        &[("total", &total)],
    );
    let count = report.total as usize;
    let word = kind_word(catalog, &view.frame.kinds, &report.kind_name, count);
    let asked = title(catalog, report.action, count, &word);
    let recap = recap(view, confirmation, false);
    let refused: Vec<Element> = report
        .refused
        .iter()
        .enumerate()
        .map(|(index, reason)| refusal(view, index, reason))
        .collect();
    let not_sent = not_sent(view, report.end, &report.not_sent);
    // Another identity: the host cleared every check (V10).
    let still_checked =
        (report.end != GroupEnd::IdentityChanged).then(|| catalog.text(keys::RESULT_STILL_CHECKED));
    let close = catalog.text(words::ACTION_CLOSE);
    let guarded = action_guarded(&view.ui, &view.data.protected);
    let handles = view.handles;
    let state = view.state;
    let close_view = view.clone();
    let request = report.request;
    rsx! {
        div { class: "modal-scrim", "aria-hidden": "true" }
        div {
            class: "dialog protected-confirm group result on-slab",
            role: "alertdialog",
            "aria-modal": "true",
            "aria-label": "{accepted}",
            h2 { "{accepted}" }
            p { class: "dialog-action", "{asked}" }
            {recap}
            div { class: "group-reasons",
                {refused.into_iter()}
                {not_sent}
            }
            for id in std::iter::once(request) {
                div { key: "{id}-result", class: "dialog-actions",
                    if let Some(still_checked) = &still_checked {
                        p { class: "note", "{still_checked}" }
                    }
                    button {
                        class: if guarded { "btn guarded" } else { "btn" },
                        r#type: "button",
                        onmounted: move |event| {
                            remember_popup_button(handles, ConfirmButton::Cancel, event.data());
                            focus_on_mount(handles, &event);
                        },
                        onfocus: move |_| popup_focused(state, ConfirmButton::Cancel),
                        onblur: move |_| popup_blurred(state, ConfirmButton::Cancel),
                        onclick: {
                            let close_view = close_view.clone();
                            move |_| leave(&close_view, false)
                        },
                        "{close}"
                    }
                }
            }
        }
    }
}

/// The objects refused for one reason, or left without an answer (never said "refused"):
/// their names, what the cluster said, what to do, the command of a 403.
fn refusal(view: &View, index: usize, reason: &GroupReason) -> Element {
    let catalog = view.catalog();
    let count = plural(reason.objects.len());
    let unanswered = unanswered_key(reason.code);
    let silent = unanswered.is_some();
    let line = match unanswered {
        Some(key) => catalog.text_count(key, count, &[]),
        None => {
            let why = why(view, reason);
            catalog.text_count(keys::RESULT_REFUSED, count, &[("reason", &why)])
        }
    };
    let command = reason
        .params
        .get(param::COMMAND)
        .map(|command| display_safe(command).into_owned());
    // The command has its own line.
    let next = if command.is_some() {
        None
    } else {
        catalog
            .action(reason.code, &reason.params, view.frame.now)
            .map(|next| display_safe(&next).into_owned())
    };
    let said = reason.params.get(param::MESSAGE).map(|message| {
        let message = display_safe(message).into_owned();
        catalog
            .text_parts(words::DELETE_SERVER_MESSAGE, "message", &message)
            .joined()
    });
    let causes: Vec<(usize, Option<String>, String)> = reason
        .causes
        .iter()
        .enumerate()
        .map(|(index, cause)| super::edit::cause_line(index, cause))
        .collect();
    let names = names_list(&reason.objects);
    let command_id = format!("kd-group-command-{index}");
    let copied = command
        .as_deref()
        .and_then(|command| super::banner::copied_text(view, &command_id, command));
    let copy_text = command.clone().unwrap_or_default();
    let copy_label = catalog.text(words::ACTION_COPY_COMMAND);
    let copy_view = view.clone();
    let copy_id = command_id.clone();
    rsx! {
        section { key: "{index}", class: if silent { "group-refusal silent" } else { "group-refusal" },
            div { class: "head",
                p { class: "why", "{line}" }
                if let Some(copied) = copied {
                    span { class: "copied", role: "status", "{copied}" }
                }
                if command.is_some() {
                    button {
                        class: "btn small",
                        r#type: "button",
                        onclick: move |_| super::banner::copy_command(&copy_view, &copy_id, &copy_text),
                        "{copy_label}"
                    }
                }
            }
            {names}
            if let Some(said) = said {
                p { class: "said", "{said}" }
            }
            if !causes.is_empty() {
                ul { class: "causes",
                    for (index , field , text) in causes {
                        li { key: "{index}",
                            if let Some(field) = field {
                                code { "{field}" }
                                " "
                            }
                            span { "{text}" }
                        }
                    }
                }
            }
            if let Some(next) = next {
                p { class: "said", "{next}" }
            }
            if let Some(command) = command {
                p { class: "group-command",
                    code { id: "{command_id}", class: "selectable", "{command}" }
                }
            }
        }
    }
}

/// The objects no request was sent for, and why the group ended.
fn not_sent(view: &View, end: GroupEnd, objects: &[ObjectKey]) -> Element {
    if objects.is_empty() {
        return rsx! {};
    }
    let catalog = view.catalog();
    let reason = end_key(end)
        .map(|key| catalog.text(key))
        .unwrap_or_default();
    let line = catalog.text_count(
        keys::RESULT_NOT_SENT,
        plural(objects.len()),
        &[("reason", &reason)],
    );
    let names = names_list(objects);
    rsx! {
        section { class: "group-refusal unsent",
            p { class: "why", "{line}" }
            {names}
        }
    }
}

/// The names of the objects of one reason, in a box that scrolls.
fn names_list(objects: &[ObjectKey]) -> Element {
    let names: Vec<(usize, Option<String>, String)> = objects
        .iter()
        .enumerate()
        .map(|(index, key)| {
            let (namespace, name) = place(key.namespace.as_deref(), &key.name);
            (index, namespace, name)
        })
        .collect();
    rsx! {
        ul { class: "names",
            for (index , namespace , name) in names {
                li { key: "{index}",
                    code {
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
