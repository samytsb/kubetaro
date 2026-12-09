//! The protected actions on screen: the container
//! chooser and the confirmation dialog, the key list of a Secret with "Révéler…" and the
//! reveal box, the exec buttons ("Terminal" on a Pod node of the chain, "Shell" in the
//! detail of a Pod), the exec banner and the toast.
//!
//! The rules come from [`crate::protected`]; this module draws them and wires the
//! buttons. Everything the host must decide goes to it as a command: the UI asks,
//! sends the text typed, and shows the verdict.
//!
//! The revealed value is drawn as one text node of the reveal box only (never in a
//! `title` attribute, a tooltip or a script): "Copier" writes the clipboard from Rust
//! on macOS ([`crate::clipboard`]), and copies the text of the box inside the webview
//! elsewhere.
//!
//! The protected buttons of a detail ("Révéler…", "Shell", "Terminal") ignore clicks,
//! and take no pointer event, for [`crate::state::CLICK_GUARD`] after the detail opened:
//! the second click of the double click that opened it lands on them.

use std::time::Instant;

use dioxus::desktop::DesktopContext;
use dioxus::desktop::tao::event::{Event as WindowLoopEvent, WindowEvent};
use dioxus::dioxus_core::{Runtime, current_scope_id};
use dioxus::prelude::*;
use kd_api::protected::{
    ConfirmationRequest, DeleteConsequence, HideReason, ProtectedAction, RevealedEncoding,
};
use kd_api::view::TableId;
use kd_api::{Code, Command, ObjectKey, Params};
use kd_catalog::keys;

use super::{View, icons};
use crate::clipboard::{self, Copied};
use crate::keys::{Effect, FocusTarget, KeyInput};
use crate::protected::{
    ActionKind, ContainerChooser, CopyNote, ExecBanner, ProtectedKey, ProtectedModal,
    ProtectedNotice, REVEAL_COMMAND_ID, REVEAL_VALUE_ID, RevealState, Toast, accepts_typed,
    block_reason, cancel_commands, exec_block, exec_click, mask_on_navigation, mask_while_blurred,
    modal, modal_key, move_chooser, open_pending_exec, reconcile_field, reveal_block, reveal_click,
    seconds_left, window_focus_changed,
};
use crate::source::{Frame, HostData, Source};
use crate::state::UiState;
use crate::text::display_safe;

// ------------------------------------------------------------------ wiring

/// Sends a protected command, tagged with the generation of the Pods view (as the
/// answers to the connection are).
fn send(source: &Source, frame: &Frame, command: Command) {
    // A stopped host shows in the sidebar foot.
    let _ = source.send(frame.generation_for(TableId::Pods), command);
}

/// After any change of the UI state or of the host data: opens the container chooser
/// of an exec once the detail of its Pod is there, keeps the confirmation field and the
/// port fields with their dialog (and the popover of the port-forwards with its row; a
/// dialog that shows closes it), and masks a revealed value the UI no longer shows
/// (any navigation), telling the host.
pub fn after_change(
    source: &Source,
    state: &mut Signal<UiState>,
    data: &mut Signal<HostData>,
    frame: &Frame,
) {
    let mut next = state.peek().clone();
    let mut protected = data.peek().protected.clone();
    let detail = data.peek().detail.clone();
    open_pending_exec(&mut next, detail.as_deref());
    reconcile_field(&mut next.protected, &protected);
    let other_dialog =
        crate::live::modal(&next, frame).is_some() || modal(&next, &protected).is_some();
    crate::port_forward::reconcile(
        &mut next.port_forward,
        &data.peek().port_forward,
        &frame.status.forwards,
        other_dialog,
    );
    let navigated = mask_on_navigation(&mut next, &mut protected);
    let blurred = mask_while_blurred(&next, &mut protected);
    let tell_host = navigated || blurred;
    if protected != data.peek().protected {
        data.with_mut(|data| data.protected = protected);
    }
    if next != *state.peek() {
        state.set(next);
    }
    if tell_host {
        send(source, frame, Command::HideRevealed);
    }
}

/// Whether a protected dialog or the port-forward dialog is on screen (the window
/// under it is inert).
pub fn dialog_open(view: &View) -> bool {
    crate::live::modal(&view.ui, &view.frame).is_none()
        && (modal(&view.ui, &view.data.protected).is_some()
            || view.data.port_forward.dialog.is_some())
}

/// The keys while a protected dialog is open; returns whether one was open (the dialog
/// then owns every key: the window shortcuts are off).
pub fn on_modal_key(view: &View, event: &KeyboardEvent, input: &KeyInput) -> bool {
    let ui = view.state.peek().clone();
    let data = view.host_data.peek().protected.clone();
    let Some(open) = modal(&ui, &data) else {
        return false;
    };
    match modal_key(&open, &input.key) {
        ProtectedKey::Cancel => {
            event.prevent_default();
            cancel(view);
        }
        ProtectedKey::Submit => {
            event.prevent_default();
            submit(view);
        }
        ProtectedKey::Choose => {
            event.prevent_default();
            if let ProtectedModal::Chooser(chooser) = open {
                choose(view, chooser.cursor);
            }
        }
        ProtectedKey::Move(step) => {
            event.prevent_default();
            view.update(|ui| {
                move_chooser(&mut ui.protected, step);
                Vec::new()
            });
        }
        ProtectedKey::Hold => event.prevent_default(),
        ProtectedKey::Pass => {}
    }
    true
}

/// "Annuler" or Escape: the chooser closes, or the confirmation is cancelled (a reveal
/// already confirmed is forgotten too). The focus goes back to the region it was in. A
/// delete already sent cannot be cancelled: nothing happens until the host answers.
pub fn cancel(view: &View) {
    let pending = view.host_data.peek().protected.confirmation.clone();
    if pending.is_some() {
        let commands = cancel_commands(
            &view.state.peek().protected,
            &view.host_data.peek().protected,
        );
        if commands.is_empty() {
            return;
        }
        for command in commands {
            send(&view.app.source, &view.frame, command);
        }
        let mut data = view.host_data;
        data.with_mut(|data| {
            data.protected.confirmation = None;
            data.protected.verdict = None;
        });
    }
    view.update(|ui| {
        ui.protected.chooser = None;
        ui.protected.field.sent = false;
        vec![Effect::Focus(FocusTarget::of_region(ui.focus))]
    });
}

/// "Confirmer" or Enter: sends the text typed. The host compares it with the expected
/// name and answers; the dialog waits for that verdict.
pub fn submit(view: &View) {
    let Some(request) = view.host_data.peek().protected.confirmation.clone() else {
        return;
    };
    let field = view.state.peek().protected.field.clone();
    if field.sent || field.typed.is_empty() || field.request != Some(request.request) {
        return;
    }
    send(
        &view.app.source,
        &view.frame,
        Command::ConfirmProtectedAction {
            request: request.request,
            typed: field.typed,
        },
    );
    let mut data = view.host_data;
    data.with_mut(|data| data.protected.verdict = None);
    view.update(|ui| {
        ui.protected.field.sent = true;
        Vec::new()
    });
}

/// Picks the container of row `index` of the chooser: the host is asked for the exec,
/// and answers with its confirmation (or why it cannot run).
pub fn choose(view: &View, index: usize) {
    let Some(mut chooser) = view.state.peek().protected.chooser.clone() else {
        return;
    };
    chooser.cursor = index.min(chooser.containers.len().saturating_sub(1));
    // The script of the exec prints its lines in the language the UI shows now.
    let language = view.state.peek().language;
    if let Some(command) = crate::protected::exec_request(&chooser, language) {
        send(&view.app.source, &view.frame, command);
    }
    view.update(|ui| {
        ui.protected.chooser = None;
        Vec::new()
    });
}

/// Starts an exec into `pod` from a button ("Terminal", "Shell"), unless the click
/// guard of a detail just opened runs ([`exec_click`]).
fn start_exec_from_button(view: &View, pod: ObjectKey) {
    view.update(move |ui| exec_click(ui, pod));
}

/// The class of a protected button of the detail: while the click guard of the detail
/// runs, `guarded` takes its pointer events away, the faded-in "Révéler…" included
/// ([`UiState::detail_click_guarded`]).
fn guarded_class(view: &View, class: &'static str) -> String {
    if view.ui.detail_click_guarded() {
        format!("{class} guarded")
    } else {
        class.to_string()
    }
}

/// The protected buttons of a detail just opened take no pointer event while its click
/// guard runs. Wakes the UI once when the guard ends, so that they are drawn again
/// without `guarded` (the clock thread wakes it only once a second). `scheduled` holds
/// the end already asked for.
pub fn wake_after_click_guard(view: &View, mut scheduled: CopyValue<Option<Instant>>) {
    let Some(end) = view.ui.detail_click_guard_end() else {
        return;
    };
    if *scheduled.peek() == Some(end) {
        return;
    }
    scheduled.set(Some(end));
    let Some(notify) = view.app.source.notifier() else {
        return;
    };
    let notify = std::sync::Arc::downgrade(&notify);
    let wait = end.saturating_duration_since(Instant::now());
    let spawned = std::thread::Builder::new()
        .name("kd-ui-click-guard".to_string())
        .spawn(move || {
            std::thread::sleep(wait);
            if let Some(notify) = notify.upgrade() {
                notify.notify_one();
            }
        });
    // Without this thread, the buttons are drawn again at the next wake of the clock.
    drop(spawned);
}

/// The window gained or lost its focus. Losing it masks a revealed value and drops a
/// reveal still on its way, and the host is told (it cancels the read).
fn window_focus(
    source: &Source,
    mut state: Signal<UiState>,
    mut data: Signal<HostData>,
    focused: bool,
) {
    let mut next = state.peek().clone();
    let tell_host =
        data.with_mut(|data| window_focus_changed(focused, &mut next, &mut data.protected));
    if next != *state.peek() {
        state.set(next);
    }
    if tell_host {
        send(source, &source.frame(), Command::HideRevealed);
    }
    after_change(source, &mut state, &mut data, &source.frame());
}

/// Watches the window (desktop only; a headless render has no window): when it loses
/// its focus a revealed value is masked and a reveal on its way dropped, and when the
/// app quits the clipboard is cleared if it still holds a copied value and every
/// port-forward is killed (the macOS window loop never returns: no destructor runs).
pub fn watch_window(source: Source, state: Signal<UiState>, data: Signal<HostData>) {
    let Some(desktop) = try_consume_context::<DesktopContext>() else {
        return;
    };
    let runtime = Runtime::current();
    let scope = current_scope_id();
    let window_id = desktop.window.id();
    // Kept for the whole life of the window.
    let _handler = desktop.create_wry_event_handler(move |event, _target| match event {
        WindowLoopEvent::WindowEvent {
            event: WindowEvent::Focused(focused),
            window_id: id,
            ..
        } if *id == window_id => {
            runtime.in_scope(scope, || window_focus(&source, state, data, *focused));
        }
        WindowLoopEvent::WindowEvent {
            event: WindowEvent::CloseRequested | WindowEvent::Destroyed,
            ..
        }
        | WindowLoopEvent::LoopDestroyed => {
            clipboard::clear_on_quit();
            kd_shell::live::stop_all_port_forwards();
        }
        _ => {}
    });
}

// ------------------------------------------------------------------ dialogs

/// The protected dialog of the frame, if any (a dialog of the connection comes first).
pub fn dialogs(view: &View) -> Element {
    if crate::live::modal(&view.ui, &view.frame).is_some() {
        return rsx! {};
    }
    match modal(&view.ui, &view.data.protected) {
        Some(ProtectedModal::Confirm(request)) => confirm_dialog(view, &request),
        Some(ProtectedModal::Chooser(chooser)) => chooser_dialog(view, &chooser),
        None => rsx! {},
    }
}

/// The reason text of `code`.
pub(crate) fn reason_text(view: &View, code: Code, params: &Params) -> String {
    display_safe(&view.catalog().message(code, params, view.frame.now)).into_owned()
}

/// The object of a dialog: its kind and `ns/name`.
fn object_text(object: &ObjectKey) -> (String, String) {
    (
        object.kind.as_str().to_string(),
        super::detail::qualified(object),
    )
}

/// The confirmation of the host: the action, the context, namespace,
/// object and identity, the name to type with the full name, the field that refuses
/// paste and drop, the verdict, then "Annuler" and "Confirmer".
///
/// A delete names its object instead: "Supprimer Pod api-0", its UID in the recap, what
/// deleting it does (fixed lines, the last one always: it cannot be undone), the object
/// name to type, and "Supprimer" in the danger style. Once sent it cannot be cancelled:
/// "Annuler" is disabled until the host answers.
fn confirm_dialog(view: &View, request: &ConfirmationRequest) -> Element {
    let catalog = view.catalog();
    let facts = request.delete.as_ref();
    let context = display_safe(&request.context).into_owned();
    let title = catalog.text_with(keys::CONFIRM_TITLE, &[("context", &context)]);
    let action = display_safe(&catalog.protected_action(&request.action)).into_owned();
    let empty = catalog.text(keys::TABLE_CELL_EMPTY);
    // A cluster-scoped object of a delete has no namespace line.
    let namespace = match (&request.namespace, facts) {
        (Some(namespace), _) => Some(display_safe(namespace).into_owned()),
        (None, Some(_)) => None,
        (None, None) => Some(empty),
    };
    let (kind, object) = match facts {
        // The recap names the real kind, never "Resource".
        Some(facts) => (
            display_safe(&facts.kind_name).into_owned(),
            super::detail::qualified(&request.object),
        ),
        None => object_text(&request.object),
    };
    let object_name = display_safe(&request.object.name).into_owned();
    let action_line = match facts {
        Some(_) => catalog.text_with(
            keys::CONFIRM_DELETE_OBJECT,
            &[("kind", &kind), ("name", &object_name)],
        ),
        None => action.clone(),
    };
    let uid = facts.map(|facts| display_safe(&facts.uid).into_owned());
    let consequences = facts.map(|facts| delete_consequences(view, &facts.consequences));
    let identity = display_safe(&request.identity).into_owned();
    let expected = display_safe(&request.expected).into_owned();
    let prompt = catalog.text_parts(keys::CONFIRM_PROMPT, "expected", &expected);
    let short_name = display_safe(&request.short_name).into_owned();
    // The note compares the name to type with the context: not for a delete.
    let name_note = if facts.is_some() {
        None
    } else if request.ambiguous {
        Some(catalog.text_with(keys::CONFIRM_AMBIGUOUS, &[("short_name", &short_name)]))
    } else if request.expected != request.context {
        Some(catalog.text_with(keys::CONFIRM_FULL_NAME, &[("context", &context)]))
    } else {
        None
    };
    let field = &view.ui.protected.field;
    let current = field.request == Some(request.request);
    let typed = if current {
        field.typed.clone()
    } else {
        String::new()
    };
    let sent = current && field.sent;
    let paste_refused =
        (current && field.paste_refused).then(|| catalog.text(keys::CONFIRM_PASTE_REFUSED));
    let verdict = view
        .data
        .protected
        .verdict
        .as_ref()
        .filter(|verdict| verdict.request == request.request && !sent)
        .map(|verdict| reason_text(view, verdict.code, &verdict.params));
    let waiting = match &request.action {
        ProtectedAction::RevealKey { key, .. } if sent => {
            let key = display_safe(key).into_owned();
            Some(catalog.text_with(keys::REVEAL_LOADING, &[("key", &key)]))
        }
        ProtectedAction::Delete { .. } if sent => {
            Some(catalog.text_with(keys::DELETE_WAITING, &[("name", &object_name)]))
        }
        _ => None,
    };
    let labels = [
        catalog.text(keys::CONFIRM_CONTEXT),
        catalog.text(keys::CONFIRM_NAMESPACE),
        catalog.text(keys::CONFIRM_OBJECT),
        catalog.text(keys::CONFIRM_ACTION),
        catalog.text(keys::CONFIRM_IDENTITY),
        catalog.text(keys::CONFIRM_UID),
    ];
    let (field_label, submit_label, submit_class) = if facts.is_some() {
        (
            catalog.text(keys::CONFIRM_FIELD_OBJECT),
            catalog.text(keys::CONFIRM_DELETE_SUBMIT),
            "btn danger",
        )
    } else {
        (
            catalog.text(keys::CONFIRM_FIELD),
            catalog.text(keys::CONFIRM_SUBMIT),
            "btn primary",
        )
    };
    let cancel_label = catalog.text(keys::ACTION_CANCEL);
    let revision = field.revision;
    let can_submit = !sent && !typed.is_empty();
    // A delete sent cannot be cancelled: the dialog waits for the host.
    let can_cancel = !(sent && facts.is_some());
    let cancel_view = view.clone();
    let submit_view = view.clone();
    rsx! {
        div { class: "modal-scrim", "aria-hidden": "true" }
        div {
            class: "dialog protected-confirm",
            role: "alertdialog",
            "aria-modal": "true",
            "aria-label": "{title}",
            h2 { "{title}" }
            p { class: "dialog-action", "{action_line}" }
            dl { class: "recap",
                div { class: "recap-row",
                    dt { "{labels[0]}" }
                    dd { code { "{context}" } }
                }
                if let Some(namespace) = namespace {
                    div { class: "recap-row",
                        dt { "{labels[1]}" }
                        dd { code { "{namespace}" } }
                    }
                }
                div { class: "recap-row",
                    dt { "{labels[2]}" }
                    dd {
                        "{kind} "
                        code { "{object}" }
                    }
                }
                if let Some(uid) = uid {
                    div { class: "recap-row",
                        dt { "{labels[5]}" }
                        dd { code { "{uid}" } }
                    }
                }
                div { class: "recap-row",
                    dt { "{labels[3]}" }
                    dd { "{action}" }
                }
                div { class: "recap-row",
                    dt { "{labels[4]}" }
                    dd { code { "{identity}" } }
                }
            }
            {consequences}
            p { class: "confirm-prompt",
                "{prompt.before}"
                code { class: "expected", "{prompt.mono}" }
                "{prompt.after}"
            }
            if let Some(note) = name_note {
                p { class: "note", "{note}" }
            }
            label { class: "confirm-field",
                span { "{field_label}" }
                // Drawn again (a new key) when a refused paste must be undone.
                for revision in std::iter::once(revision) {
                    {confirm_input(view, revision, &typed, sent, &field_label)}
                }
            }
            if let Some(refused) = paste_refused {
                p { class: "note", role: "status", "{refused}" }
            }
            if let Some(verdict) = verdict {
                p { class: "verdict", role: "alert", "{verdict}" }
            }
            if let Some(waiting) = waiting {
                p { class: "note", role: "status", "{waiting}" }
            }
            div { class: "dialog-actions",
                button {
                    class: "btn",
                    r#type: "button",
                    disabled: !can_cancel,
                    onclick: move |_| cancel(&cancel_view),
                    "{cancel_label}"
                }
                button {
                    class: "{submit_class}",
                    r#type: "button",
                    disabled: !can_submit,
                    onclick: move |_| submit(&submit_view),
                    "{submit_label}"
                }
            }
        }
    }
}

/// What deleting the object does, in a fixed order (one slot per kind of line, never a
/// list): a Namespace and what it holds, a definition and its objects, the controller
/// that recreates it, its dependents; then always that a delete cannot be undone.
fn delete_consequences(view: &View, consequences: &[DeleteConsequence]) -> Element {
    let catalog = view.catalog();
    let mut namespace = None;
    let mut definition = None;
    let mut recreated = None;
    let mut dependents = None;
    for consequence in consequences {
        match consequence {
            DeleteConsequence::Namespace { name } => {
                let name = display_safe(name).into_owned();
                namespace =
                    Some(catalog.text_with(keys::DELETE_CONSEQUENCE_NAMESPACE, &[("name", &name)]));
            }
            DeleteConsequence::Definition { kind } => {
                let kind = display_safe(kind).into_owned();
                definition = Some(
                    catalog.text_with(keys::DELETE_CONSEQUENCE_DEFINITION, &[("kind", &kind)]),
                );
            }
            DeleteConsequence::Recreated {
                owner_kind,
                owner_name,
            } => {
                let owner_kind = display_safe(owner_kind).into_owned();
                let owner_name = display_safe(owner_name).into_owned();
                recreated = Some(catalog.text_with(
                    keys::DELETE_CONSEQUENCE_RECREATED,
                    &[("owner_kind", &owner_kind), ("owner_name", &owner_name)],
                ));
            }
            DeleteConsequence::Dependents { known } => {
                dependents = Some(match known {
                    Some(count) => catalog.text_count(
                        keys::DELETE_CONSEQUENCE_DEPENDENTS_COUNT,
                        u64::from(*count),
                        &[],
                    ),
                    None => catalog.text(keys::DELETE_CONSEQUENCE_DEPENDENTS),
                });
            }
        }
    }
    let last = catalog.text(keys::DELETE_CONSEQUENCE_FINAL);
    rsx! {
        div { class: "delete-consequences",
            if let Some(line) = namespace {
                p { "{line}" }
            }
            if let Some(line) = definition {
                p { "{line}" }
            }
            if let Some(line) = recreated {
                p { "{line}" }
            }
            if let Some(line) = dependents {
                p { "{line}" }
            }
            p { class: "final", "{last}" }
        }
    }
}

/// The field of the confirmation: typed only (a paste or a drop is refused,
/// `data-paste="refused"` says so to tests and tools), no autocomplete or correction.
fn confirm_input(view: &View, revision: u32, typed: &str, sent: bool, label: &str) -> Element {
    let input_view = view.clone();
    let paste_view = view.clone();
    let drop_view = view.clone();
    rsx! {
        input {
            key: "{revision}",
            r#type: "text",
            value: "{typed}",
            autocomplete: "off",
            autocapitalize: "off",
            spellcheck: "false",
            "autocorrect": "off",
            "data-paste": "refused",
            "aria-label": "{label}",
            disabled: sent,
            onmounted: move |event| {
                let element = event.data();
                spawn(async move {
                    let _ = element.set_focus(true).await;
                });
            },
            oninput: move |event| typed_changed(&input_view, event.value()),
            onpaste: move |event| {
                event.prevent_default();
                refuse_paste(&paste_view, false);
            },
            ondrop: move |event| {
                event.prevent_default();
                refuse_paste(&drop_view, false);
            },
        }
    }
}

/// The text of the field changed: one character typed is taken, a paste (several
/// characters at once) is refused and the field drawn again from the text kept.
fn typed_changed(view: &View, value: String) {
    let old = view.state.peek().protected.field.typed.clone();
    if !accepts_typed(&old, &value) {
        refuse_paste(view, true);
        return;
    }
    view.update(move |ui| {
        ui.protected.field.typed = value;
        ui.protected.field.paste_refused = false;
        Vec::new()
    });
}

/// A paste or a drop was refused; `redraw` when the webview already took it.
fn refuse_paste(view: &View, redraw: bool) {
    view.update(move |ui| {
        let field = &mut ui.protected.field;
        field.paste_refused = true;
        if redraw {
            field.revision = field.revision.wrapping_add(1);
        }
        Vec::new()
    });
}

/// The container chooser of an exec: the containers of the Pod, the default one
/// selected; Enter or a click asks the host, Escape or "Annuler" closes.
fn chooser_dialog(view: &View, chooser: &ContainerChooser) -> Element {
    let catalog = view.catalog();
    let title = catalog.text(keys::EXEC_ACTION);
    let pod = super::detail::qualified(&chooser.pod);
    let heading = catalog.text(keys::DETAIL_CONTAINERS);
    let cancel_label = catalog.text(keys::ACTION_CANCEL);
    let rows: Vec<(usize, String, bool)> = chooser
        .containers
        .iter()
        .enumerate()
        .map(|(index, name)| {
            (
                index,
                display_safe(name).into_owned(),
                index == chooser.cursor,
            )
        })
        .collect();
    let cancel_view = view.clone();
    rsx! {
        div { class: "modal-scrim", "aria-hidden": "true" }
        div {
            class: "dialog exec-chooser",
            role: "dialog",
            "aria-modal": "true",
            "aria-label": "{title}",
            h2 {
                "{title} "
                code { "{pod}" }
            }
            p { class: "note", "{heading}" }
            ul { class: "chooser", role: "listbox", "aria-label": "{heading}",
                for (index , name , selected) in rows {
                    {chooser_row(view, index, name, selected)}
                }
            }
            div { class: "dialog-actions",
                button {
                    class: "btn",
                    r#type: "button",
                    onclick: move |_| cancel(&cancel_view),
                    "{cancel_label}"
                }
            }
        }
    }
}

/// One container of the chooser; the selected one takes the focus.
fn chooser_row(view: &View, index: usize, name: String, selected: bool) -> Element {
    let click_view = view.clone();
    rsx! {
        li { key: "{index}",
            button {
                class: if selected { "option sel" } else { "option" },
                r#type: "button",
                role: "option",
                "aria-selected": if selected { "true" } else { "false" },
                onmounted: move |event| {
                    if selected {
                        let element = event.data();
                        spawn(async move {
                            let _ = element.set_focus(true).await;
                        });
                    }
                },
                onclick: move |_| choose(&click_view, index),
                span { class: "mono", "{name}" }
            }
        }
    }
}

// ------------------------------------------------------------------ exec buttons

/// The exec button of a Pod ("Terminal" in the chain, "Shell" in the detail), with its
/// keycap `s`; disabled with the reason when exec cannot run (an identity not
/// confirmed).
pub fn exec_button(view: &View, pod: &ObjectKey, label_key: &str) -> Element {
    let label = view.catalog().text(label_key);
    let block = exec_block(&view.frame, &view.data.protected, pod)
        .map(|(code, params)| reason_text(view, code, &params));
    let click_view = view.clone();
    let target = pod.clone();
    let disabled = block.is_some();
    let class = guarded_class(view, "btn exec");
    rsx! {
        button {
            class: "{class}",
            r#type: "button",
            disabled: disabled,
            onclick: move |_| start_exec_from_button(&click_view, target.clone()),
            {icons::terminal(14)}
            "{label}"
            span { class: "kbd", "s" }
        }
        if let Some(reason) = block {
            span { class: "protected-reason", "{reason}" }
        }
    }
}

/// The id of the hidden reason of the Shell button of the detail bar (its accessible
/// description).
pub const DETAIL_EXEC_REASON_ID: &str = "detail-exec-reason";

/// "Shell s" of the detail bar (frame A3): the same button, the same flow and the same
/// disabled state as [`exec_button`]; its reason, when it is disabled, is its tooltip
/// and its accessible description (a hidden element it points to), not a line of the
/// bar.
pub fn exec_button_in_bar(view: &View, pod: &ObjectKey, label_key: &str) -> Element {
    let label = view.catalog().text(label_key);
    let block = exec_block(&view.frame, &view.data.protected, pod)
        .map(|(code, params)| reason_text(view, code, &params));
    let click_view = view.clone();
    let target = pod.clone();
    let disabled = block.is_some();
    let class = guarded_class(view, "btn exec");
    let described = block.as_ref().map(|_| DETAIL_EXEC_REASON_ID);
    let title = block.clone();
    rsx! {
        span { class: "dexec", title: title,
            button {
                class: "{class}",
                r#type: "button",
                disabled: disabled,
                "aria-describedby": described,
                onclick: move |_| start_exec_from_button(&click_view, target.clone()),
                {icons::terminal(14)}
                "{label}"
                span { class: "kbd", "s" }
            }
            if let Some(reason) = block {
                span { id: DETAIL_EXEC_REASON_ID, class: "protected-reason vh", "{reason}" }
            }
        }
    }
}

/// The id of the hidden reason of "Open a shell" in the "⋯" menu of the "Why?" (its
/// accessible description).
pub const WHY_EXEC_REASON_ID: &str = "why-exec-reason";

/// "Open a shell s" of the "⋯" menu of the "Why?" ([`super::why`]): the same flow as
/// every exec entry ([`exec_click`]: the detail of the Pod, the container chooser, the
/// plugin approval and the typed name of the host), the same disabled state and
/// reason; the reason is its tooltip and its accessible description, as on the Shell
/// button of the detail bar. A click closes the menu first.
pub fn exec_menu_item(view: &View, pod: &ObjectKey, label_key: &str) -> Element {
    let label = view.catalog().text(label_key);
    let block = exec_block(&view.frame, &view.data.protected, pod)
        .map(|(code, params)| reason_text(view, code, &params));
    let click_view = view.clone();
    let target = pod.clone();
    let disabled = block.is_some();
    let class = guarded_class(view, "pmenu-item exec");
    let described = block.as_ref().map(|_| WHY_EXEC_REASON_ID);
    let title = block.clone();
    rsx! {
        span { class: "pmenu-exec", title: title,
            button {
                class: "{class}",
                r#type: "button",
                role: "menuitem",
                disabled: disabled,
                "aria-describedby": described,
                onclick: move |_| {
                    let pod = target.clone();
                    click_view
                        .update(move |ui| {
                            ui.peek.menu = false;
                            if let Some(detail) = ui.detail.as_mut() {
                                detail.why_menu = false;
                            }
                            exec_click(ui, pod)
                        })
                },
                {icons::terminal(14)}
                "{label}"
                span { class: "kbd", "s" }
            }
            if let Some(reason) = block {
                span { id: WHY_EXEC_REASON_ID, class: "protected-reason vh", "{reason}" }
            }
        }
    }
}

// ------------------------------------------------------------------ keys of a Secret

/// The key list of a Secret: each key with "Révéler…", the reveal box of
/// the key shown, the failure of a refused read, the note of a masked value. The
/// buttons are disabled with the reason while the identity is not confirmed, and
/// offline.
pub fn secret_keys(view: &View, secret: &ObjectKey, names: &[String]) -> Element {
    let block = block_reason(&view.frame, ActionKind::Reveal)
        .map(|(code, params)| reason_text(view, code, &params));
    let rows: Vec<Element> = names
        .iter()
        .enumerate()
        .map(|(index, name)| key_row(view, secret, index, name))
        .collect();
    rsx! {
        ul { class: "key-list", {rows.into_iter()} }
        if let Some(reason) = block {
            p { class: "protected-reason", "{reason}" }
        }
    }
}

/// One key: its name, "Révéler…", and what its reveal shows.
fn key_row(view: &View, secret: &ObjectKey, index: usize, name: &str) -> Element {
    let catalog = view.catalog();
    let shown_name = display_safe(name).into_owned();
    let label = catalog.text(keys::REVEAL_ACTION);
    let blocked = reveal_block(&view.frame, &view.data.protected, secret, name);
    let static_block = block_reason(&view.frame, ActionKind::Reveal).is_some();
    // The static reason is said once under the list; a refusal of this key here.
    let row_reason = blocked
        .as_ref()
        .filter(|_| !static_block)
        .map(|(code, params)| reason_text(view, *code, params));
    let reveal = view
        .data
        .protected
        .reveal
        .as_ref()
        .filter(|reveal| &reveal.secret == secret && reveal.key == name);
    let body = reveal.map(|reveal| match &reveal.state {
        RevealState::Shown { value, expires_at } => reveal_box(
            view,
            secret,
            name,
            value.encoding(),
            value.expose(),
            *expires_at,
        ),
        RevealState::Failed { code, params } => reveal_failure(view, *code, params),
        RevealState::Hidden { reason } => {
            let text = catalog.text(kd_api::catalog::hide_reason_key(*reason));
            rsx! {
                p { class: "muted reveal-hidden", role: "status", "{text}" }
            }
        }
    });
    let click_view = view.clone();
    let target = secret.clone();
    let key = name.to_string();
    let class = guarded_class(view, "btn small reveal");
    let mut first_handle = view.handles.first_reveal;
    let mut focus_state = view.state;
    let focus_secret = secret.clone();
    rsx! {
        li { key: "{index}", class: "key-row",
            div { class: "key-line",
                span { class: "chip-mono", "{shown_name}" }
                button {
                    class: "{class}",
                    r#type: "button",
                    disabled: blocked.is_some(),
                    onmounted: move |event| {
                        if index != 0 {
                            return;
                        }
                        // "Révéler une clé…" of the palette: the first "Révéler…" takes
                        // the focus once drawn. Nothing is revealed: Enter or a click
                        // asks the host, which asks for the cluster name.
                        let element = event.data();
                        first_handle.set(Some(element.clone()));
                        let wanted = focus_state
                            .peek()
                            .detail
                            .as_ref()
                            .is_some_and(|detail| detail.focus_reveal && detail.key == focus_secret);
                        if wanted {
                            focus_state
                                .with_mut(|ui| {
                                    if let Some(detail) = ui.detail.as_mut() {
                                        detail.focus_reveal = false;
                                    }
                                });
                            spawn(async move {
                                let _ = element.set_focus(true).await;
                            });
                        }
                    },
                    onclick: move |_| request_reveal(&click_view, &target, &key),
                    "{label}"
                }
                if let Some(reason) = row_reason {
                    span { class: "protected-reason", "{reason}" }
                }
            }
            {body}
        }
    }
}

/// "Révéler…": asks the host, which answers with its confirmation. Ignored while the
/// click guard of a detail just opened runs ([`reveal_click`]).
fn request_reveal(view: &View, secret: &ObjectKey, key: &str) {
    let command = reveal_click(&view.state.peek(), secret, key);
    if let Some(command) = command {
        send(&view.app.source, &view.frame, command);
    }
}

/// The reveal box: the value in mono, its encoding when it is base64, the
/// countdown, "Copier" and "Masquer". No attribute holds the value.
fn reveal_box(
    view: &View,
    secret: &ObjectKey,
    key: &str,
    encoding: RevealedEncoding,
    value: &str,
    expires_at: kd_api::UnixMillis,
) -> Element {
    let catalog = view.catalog();
    let shown = display_safe(value).into_owned();
    let left = seconds_left(expires_at, view.frame.now);
    let countdown = catalog.text_count(keys::REVEAL_COUNTDOWN, left, &[]);
    let base64 = (encoding == RevealedEncoding::Base64).then(|| {
        (
            catalog.text(kd_api::catalog::revealed_encoding_key(encoding)),
            catalog.text(keys::REVEAL_BASE64_NOTE),
        )
    });
    let copy_label = catalog.text(keys::ACTION_COPY);
    let hide_label = catalog.text(keys::REVEAL_HIDE);
    let copied = view
        .ui
        .protected
        .copied
        .as_ref()
        .filter(|note| &note.secret == secret && note.key == key)
        .map(|note| {
            catalog.text(if note.clears {
                keys::REVEAL_COPIED
            } else {
                keys::REVEAL_COPIED_NO_CLEAR
            })
        });
    let copy_view = view.clone();
    let hide_view = view.clone();
    let copy_secret = secret.clone();
    let copy_key = key.to_string();
    rsx! {
        div { class: "reveal-box",
            div { class: "reveal-head",
                if let Some((label, note)) = base64 {
                    span { class: "tag start", "{label}" }
                    span { class: "note", "{note}" }
                }
                span { class: "countdown", role: "timer", "{countdown}" }
                button {
                    class: "btn small",
                    r#type: "button",
                    onclick: move |_| copy_revealed(&copy_view, &copy_secret, &copy_key),
                    "{copy_label}"
                }
                button {
                    class: "btn small",
                    r#type: "button",
                    onclick: move |_| hide_revealed(&hide_view),
                    "{hide_label}"
                }
                if let Some(copied) = copied {
                    span { class: "copied", role: "status", "{copied}" }
                }
            }
            code { id: REVEAL_VALUE_ID, class: "reveal-value selectable", "{shown}" }
        }
    }
}

/// "Masquer": the value is dropped now and the host told.
fn hide_revealed(view: &View) {
    let mut data = view.host_data;
    data.with_mut(|data| data.protected.hide(HideReason::Asked));
    send(&view.app.source, &view.frame, Command::HideRevealed);
}

/// "Copier": on macOS the value goes to the clipboard marked concealed and is cleared
/// after 30 s if nothing else was copied; elsewhere the text of the box is copied
/// inside the webview and the note says to clear the clipboard by hand.
fn copy_revealed(view: &View, secret: &ObjectKey, key: &str) {
    let copied = {
        let data = view.host_data.peek();
        match data.protected.shown() {
            Some((shown_secret, shown_key, value, _))
                if shown_secret == secret && shown_key == key =>
            {
                clipboard::copy_secret(value.expose())
            }
            _ => return,
        }
    };
    let clears = match copied {
        Copied::ClearedLater => true,
        Copied::Unsupported => {
            // Best effort: a webview that refuses leaves the text selectable on screen.
            super::banner::copy_element_text(REVEAL_VALUE_ID);
            false
        }
        Copied::Failed => return,
    };
    let note = CopyNote {
        secret: secret.clone(),
        key: key.to_string(),
        clears,
    };
    view.update(move |ui| {
        ui.protected.copied = Some(note);
        Vec::new()
    });
}

/// A read that failed: what failed (the 403 with the user), the `kubectl auth can-i`
/// command to copy, or the action to take, and the code.
fn reveal_failure(view: &View, code: Code, params: &Params) -> Element {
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
    let copied = super::banner::copied_text(view, REVEAL_COMMAND_ID);
    let code_text = code.as_str();
    let copy_view = view.clone();
    rsx! {
        div { class: "banner critical inline reveal-failed", role: "alert",
            div { class: "banner-body",
                p { class: "banner-title", "{title}" }
                if let Some(detail) = detail {
                    p { class: "banner-detail", "{detail}" }
                }
                if let Some(command) = command {
                    p { class: "banner-command",
                        code { id: REVEAL_COMMAND_ID, class: "selectable", "{command}" }
                    }
                }
                p { class: "banner-detail",
                    code { class: "banner-code", "{code_text}" }
                }
            }
            if params.contains_key(kd_api::codes::param::COMMAND) {
                div { class: "banner-actions",
                    button {
                        class: "btn small",
                        r#type: "button",
                        onclick: move |_| super::banner::copy_command(&copy_view, REVEAL_COMMAND_ID),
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

// ------------------------------------------------------------------ banner and toast

/// The exec banner in the one banner slot, until "Fermer": no terminal opened (the
/// command to copy), kubectl not found (the command and how the PATH was read), the
/// script could not be written.
pub fn banner(view: &View) -> Option<Element> {
    let Some(ProtectedNotice::Banner(banner)) = &view.data.protected.notice else {
        return None;
    };
    Some(exec_banner(view, banner))
}

fn exec_banner(view: &View, banner: &ExecBanner) -> Element {
    let catalog = view.catalog();
    let now = view.frame.now;
    let (title, detail) = if banner.manual {
        // "Aucun terminal trouvé : commande copiée" would be wrong: it was not copied.
        let detail = (banner.code != Code::ExecTerminalNotFound)
            .then(|| reason_text(view, banner.code, &banner.params));
        (catalog.text(keys::EXEC_COPY_MANUAL), detail)
    } else {
        // A refused delete shows its `kubectl auth can-i` command once, in its own line
        // with "Copier la commande": the action line takes its variant without it.
        let mut action_params = banner.params.clone();
        if banner.code.family() == kd_api::codes::CodeFamily::Delete && banner.command.is_some() {
            action_params.remove(kd_api::codes::param::COMMAND);
        }
        let detail = catalog
            .action(banner.code, &action_params, now)
            .map(|action| display_safe(&action).into_owned());
        (reason_text(view, banner.code, &banner.params), detail)
    };
    let command = banner
        .command
        .as_deref()
        .map(|command| display_safe(command).into_owned());
    // A failed delete: what the cluster answered (made display-safe by the host).
    let server_message = banner
        .params
        .get(kd_api::codes::param::MESSAGE)
        .filter(|_| banner.code.family() == kd_api::codes::CodeFamily::Delete)
        .map(|message| {
            let message = display_safe(message).into_owned();
            catalog.text_parts(keys::DELETE_SERVER_MESSAGE, "message", &message)
        });
    let code_text = banner.code.as_str();
    let copy_label = catalog.text(keys::ACTION_COPY_COMMAND);
    let close_label = catalog.text(keys::ACTION_CLOSE);
    let copied = super::banner::copied_text(view, crate::protected::EXEC_COMMAND_ID);
    let copy_view = view.clone();
    let close_view = view.clone();
    rsx! {
        section { class: "banner critical exec-banner", role: "alert",
            div { class: "banner-body",
                p { class: "banner-title", "{title}" }
                p { class: "banner-detail",
                    if let Some(detail) = detail {
                        "{detail}"
                    }
                    code { class: "banner-code", "{code_text}" }
                }
                if let Some(message) = server_message {
                    p { class: "banner-detail server-message",
                        "{message.before}"
                        code { "{message.mono}" }
                        "{message.after}"
                    }
                }
                if let Some(command) = &command {
                    p { class: "banner-command",
                        code { id: crate::protected::EXEC_COMMAND_ID, class: "selectable", "{command}" }
                    }
                }
            }
            div { class: "banner-actions",
                if command.is_some() {
                    button {
                        class: "btn primary",
                        r#type: "button",
                        onclick: move |_| super::banner::copy_command(&copy_view, crate::protected::EXEC_COMMAND_ID),
                        "{copy_label}"
                    }
                }
                button {
                    class: "btn",
                    r#type: "button",
                    onclick: move |_| {
                        let mut data = close_view.host_data;
                        data.with_mut(|data| data.protected.notice = None);
                    },
                    "{close_label}"
                }
                if let Some(copied) = copied {
                    span { class: "copied", role: "status", "{copied}" }
                }
            }
        }
    }
}

/// The toast of the last action: "Shell ouvert dans Terminal", "Commande copiée", or
/// why an action did not run. A delete refused or answered with a toast, and a plugin
/// folder refused ("Ajouter un dossier…"), also say what to do when the code has an
/// action line ("Ouvrez son détail, puis réessayez").
pub fn toast(view: &View) -> Element {
    let Some(ProtectedNotice::Toast { toast, .. }) = &view.data.protected.notice else {
        return rsx! {};
    };
    let catalog = view.catalog();
    let action = match toast {
        Toast::Reason { code, params }
            if code.family() == kd_api::codes::CodeFamily::Delete
                || matches!(
                    code,
                    Code::AuthPluginFolderInvalid | Code::AuthPluginTooManyFolders
                ) =>
        {
            catalog
                .action(*code, params, view.frame.now)
                .map(|action| display_safe(&action).into_owned())
        }
        _ => None,
    };
    let text = match toast {
        Toast::Launched { terminal } => {
            let terminal = display_safe(terminal).into_owned();
            catalog.text_with(keys::EXEC_LAUNCHED, &[("terminal", &terminal)])
        }
        Toast::Copied => catalog.text(keys::EXEC_COPIED),
        Toast::Reason { code, params } => reason_text(view, *code, params),
        Toast::DeleteRequested { kind, name } => {
            let kind = display_safe(kind).into_owned();
            let name = display_safe(name).into_owned();
            catalog.text_with(keys::DELETE_REQUESTED, &[("kind", &kind), ("name", &name)])
        }
        Toast::ForwardsStopped { count, context } => {
            let context = display_safe(context).into_owned();
            let count = u64::try_from(*count).unwrap_or(u64::MAX);
            catalog.text_count(
                keys::PORT_FORWARD_STOPPED_ON_SWITCH,
                count,
                &[("context", &context)],
            )
        }
    };
    rsx! {
        div { class: "toast", role: "status",
            "{text}"
            if let Some(action) = action {
                span { class: "toast-action", "{action}" }
            }
        }
    }
}

/// Shows why a protected action cannot run (`s` while the identity is not confirmed).
pub fn show_reason(view: &View, code: Code, params: Params) {
    let mut data = view.host_data;
    data.with_mut(|data| data.protected.show_reason(code, params));
}
