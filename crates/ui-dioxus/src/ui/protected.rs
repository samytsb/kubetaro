//! The protected actions on screen: the container chooser and the confirmation popup,
//! the exec buttons ("Terminal" on a Pod node of the chain, "Shell" in the detail of a
//! Pod), the exec banner and the toast.
//!
//! The rules come from [`crate::protected`]; this module draws them and wires the
//! buttons. Everything the host must decide goes to it as a command: the UI asks, shows
//! the popup of the host, and sends its action button once.
//!
//! The buttons of a detail that act at once ("Shell", "Terminal", "Afficher les
//! valeurs" of [`super::secret_values`]) ignore clicks, and take no pointer event, for
//! [`crate::state::CLICK_GUARD`] after the detail opened: the second click of the double
//! click that opened it lands on them. The action button of the popup does the same for
//! as long after the popup opened, Enter included.

use std::rc::Rc;
use std::time::Instant;

use dioxus::desktop::DesktopContext;
use dioxus::desktop::tao::event::{Event as WindowLoopEvent, WindowEvent};
use dioxus::prelude::*;
use kd_api::protected::{ConfirmationRequest, DeleteConsequence, ProtectedAction};
use kd_api::view::TableId;
use kd_api::{Code, Command, ObjectKey, Params};
use kd_catalog::keys;

use super::{Handles, View, icons};
use crate::clipboard;
use crate::keys::{Effect, FocusTarget, KeyInput};
use crate::protected::{
    ConfirmButton, ContainerChooser, ExecBanner, ProtectedKey, ProtectedModal, ProtectedNotice,
    Toast, action_guarded, cancel_commands, delete_in_flight, exec_block, exec_click,
    forget_on_navigation, modal, modal_key, move_chooser, open_pending_exec, popup_guard_end,
    press_action, reconcile_popup,
};
use crate::source::{Frame, HostData, Source};
use crate::state::UiState;
use crate::text::display_safe;

// ------------------------------------------------------------------ wiring

/// Sends a protected command, tagged with the generation of the Pods view (as the
/// answers to the connection are).
pub(crate) fn send(source: &Source, frame: &Frame, command: Command) {
    // A stopped host shows in the sidebar foot.
    let _ = source.send(frame.generation_for(TableId::Pods), command);
}

/// After any change of the UI state or of the host data: opens the container chooser
/// of an exec once the detail of its Pod is there, keeps the state of the confirmation
/// popup with its request (a new popup opens now, "Annuler" focused) and the port
/// fields with their dialog (and the popover of the port-forwards with its row; a
/// dialog that shows closes it), drops the values of a Secret the detail no longer
/// shows (telling the host), and asks again for the YAML of a Secret that changed while
/// its YAML tab is open.
pub fn after_change(
    source: &Source,
    state: &mut Signal<UiState>,
    data: &mut Signal<HostData>,
    frame: &Frame,
) {
    let mut next = state.peek().clone();
    let mut protected = data.peek().protected.clone();
    let mut values = data.peek().secret_values.clone();
    let mut yaml_dropped = data.peek().yaml_dropped.clone();
    let detail = data.peek().detail.clone();
    open_pending_exec(&mut next, detail.as_deref());
    let now = next.clock.now();
    reconcile_popup(&mut next.protected, &protected, now);
    let other_dialog =
        crate::live::modal(&next, frame).is_some() || modal(&next, &protected).is_some();
    crate::port_forward::reconcile(
        &mut next.port_forward,
        &data.peek().port_forward,
        &frame.status.forwards,
        other_dialog,
    );
    forget_on_navigation(&next, &mut protected);
    let tell_host = crate::secret_values::forget_elsewhere(&mut next, &mut values);
    let yaml_again = crate::secret_values::yaml_again(&next, &mut yaml_dropped);
    let changed = {
        let current = data.peek();
        protected != current.protected
            || values != current.secret_values
            || yaml_dropped != current.yaml_dropped
    };
    if changed {
        data.with_mut(|data| {
            data.protected = protected;
            data.secret_values = values;
            data.yaml_dropped = yaml_dropped;
        });
    }
    if next != *state.peek() {
        state.set(next);
    }
    if tell_host {
        send(source, frame, crate::secret_values::hide());
    }
    if let Some(command) = yaml_again {
        // The YAML tab of the detail: the generation of the table under it.
        let table = state.peek().active_table();
        let _ = source.send(frame.generation_for(table), command);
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
/// then owns every key: the window shortcuts are off). In the popup, Enter activates
/// only the button that has the focus (never by default: the key is held), and Tab
/// stays between its two buttons.
pub fn on_modal_key(view: &View, event: &KeyboardEvent, input: &KeyInput) -> bool {
    let ui = view.state.peek().clone();
    let data = view.host_data.peek().protected.clone();
    let Some(open) = modal(&ui, &data) else {
        return false;
    };
    match modal_key(&open, ui.protected.popup.focus, input) {
        ProtectedKey::Cancel => {
            event.prevent_default();
            cancel(view);
        }
        ProtectedKey::Press => {
            event.prevent_default();
            press(view);
        }
        ProtectedKey::Focus(button) => {
            event.prevent_default();
            // A disabled button cannot take the focus: the action once sent, "Annuler"
            // of a delete under way.
            let usable = match button {
                ConfirmButton::Action => !ui.protected.popup.sent,
                ConfirmButton::Cancel => !delete_in_flight(&ui.protected, &data),
            };
            if usable {
                view.update(|ui| {
                    ui.protected.popup.focus = Some(button);
                    Vec::new()
                });
                focus_popup_button(view.handles, button);
            }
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

/// "Annuler" or Escape: the chooser closes, or the confirmation is cancelled. The focus
/// goes back to the region it was in. A delete already sent cannot be cancelled: nothing
/// happens until the host answers.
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
        data.with_mut(|data| data.protected.confirmation = None);
    }
    view.update(|ui| {
        ui.protected.chooser = None;
        ui.protected.popup = crate::protected::ConfirmPopup::default();
        vec![Effect::Focus(FocusTarget::of_region(ui.focus))]
    });
}

/// The action button of the popup ("Supprimer", "Ouvrir le shell") clicked, or Enter
/// while it has the focus: sends the confirmation once, unless its guard runs
/// ([`press_action`]). The popup then waits for the host; the keys stay with the window
/// (the button, now disabled, cannot keep the focus).
pub fn press(view: &View) {
    let data = view.host_data.peek().protected.clone();
    let mut next = view.state.peek().clone();
    let Some(command) = press_action(&mut next, &data) else {
        return;
    };
    send(&view.app.source, &view.frame, command);
    view.update(move |ui| {
        ui.protected.popup = next.protected.popup;
        Vec::new()
    });
    if let Some(app) = view.handles.app.peek().clone() {
        spawn(async move {
            let _ = app.set_focus(true).await;
        });
    }
}

/// Remembers a mounted button of the popup, for Tab to move to it.
fn remember_popup_button(handles: Handles, button: ConfirmButton, element: Rc<MountedData>) {
    let mut buttons = handles.popup_buttons;
    buttons.write().insert(button, element);
}

/// Gives the DOM focus to a button of the popup (best effort).
fn focus_popup_button(handles: Handles, button: ConfirmButton) {
    let element = handles.popup_buttons.peek().get(&button).cloned();
    if let Some(element) = element {
        spawn(async move {
            let _ = element.set_focus(true).await;
        });
    }
}

/// A button of the popup took the focus (Tab, a click, the focus given when it opens).
fn popup_focused(mut state: Signal<UiState>, button: ConfirmButton) {
    if state.peek().protected.popup.focus != Some(button) {
        state.with_mut(|ui| ui.protected.popup.focus = Some(button));
    }
}

/// A button of the popup lost the focus: Enter activates nothing until one has it again.
fn popup_blurred(mut state: Signal<UiState>, button: ConfirmButton) {
    if state.peek().protected.popup.focus == Some(button) {
        state.with_mut(|ui| ui.protected.popup.focus = None);
    }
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

/// The class of a button of the detail that acts at once: while the click guard of the
/// detail runs, `guarded` takes its pointer events away
/// ([`UiState::detail_click_guarded`]).
pub(crate) fn guarded_class(view: &View, class: &'static str) -> String {
    if view.ui.detail_click_guarded() {
        format!("{class} guarded")
    } else {
        class.to_string()
    }
}

/// The protected buttons of a detail just opened, and the action button of a popup just
/// opened, take no pointer event while their guard runs. Wakes the UI once when the
/// first guard ends, so that they are drawn again without `guarded` (the clock thread
/// wakes it only once a second). `scheduled` holds the end already asked for.
pub fn wake_after_click_guard(view: &View, mut scheduled: CopyValue<Option<Instant>>) {
    let ends = [
        view.ui.detail_click_guard_end(),
        popup_guard_end(&view.ui, &view.data.protected),
    ];
    let Some(end) = ends.into_iter().flatten().min() else {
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

/// Watches the window (desktop only; a headless render has no window): when the app
/// quits, the clipboard is cleared if it still holds a copied Secret value and every
/// port-forward is killed (the macOS window loop never returns: no destructor runs).
pub fn watch_window() {
    let Some(desktop) = try_consume_context::<DesktopContext>() else {
        return;
    };
    // Kept for the whole life of the window.
    let _handler = desktop.create_wry_event_handler(move |event, _target| match event {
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

/// The confirmation popup of the host: the action, the context, namespace, object and
/// identity, then "Annuler" and the action button ("Ouvrir le shell").
///
/// A delete names its object instead: "Supprimer Pod api-0", its UID in the recap, what
/// deleting it does (fixed lines, the last one always: it cannot be undone), and
/// "Supprimer" in the danger style. Once sent it cannot be cancelled: "Annuler" is
/// disabled until the host answers.
///
/// The action button takes no pointer event (`guarded`) and ignores every activation
/// while its guard runs ([`action_guarded`]), and is disabled once pressed.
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
    let popup = &view.ui.protected.popup;
    let sent = popup.request == Some(request.request) && popup.sent;
    let waiting = match &request.action {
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
    let (action_label, action_class) = match &request.action {
        ProtectedAction::Delete { .. } => (catalog.text(keys::CONFIRM_DELETE_SUBMIT), "btn danger"),
        ProtectedAction::Exec { .. } => (catalog.text(keys::CONFIRM_EXEC_SUBMIT), "btn primary"),
    };
    let action_class = if action_guarded(&view.ui, &view.data.protected) {
        format!("{action_class} guarded")
    } else {
        action_class.to_string()
    };
    let buttons = PopupButtons {
        cancel_label: catalog.text(keys::ACTION_CANCEL),
        action_label,
        action_class,
        // A delete sent cannot be cancelled: the popup waits for the host.
        can_cancel: !(sent && facts.is_some()),
        sent,
    };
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
            if let Some(waiting) = waiting {
                p { class: "note", role: "status", "{waiting}" }
            }
            // Drawn again for a new request: "Annuler" takes the focus again.
            for id in std::iter::once(request.request) {
                {popup_buttons(view, id, &buttons)}
            }
        }
    }
}

/// What the two buttons of the popup show.
struct PopupButtons {
    /// "Annuler".
    cancel_label: String,
    /// "Supprimer" or "Ouvrir le shell".
    action_label: String,
    /// Its class: the danger style for a delete, `guarded` while its guard runs.
    action_class: String,
    /// "Annuler" is enabled (not for a delete already sent).
    can_cancel: bool,
    /// The action was sent: its button is disabled.
    sent: bool,
}

/// "Annuler", which takes the focus when the popup of request `id` opens, and the action
/// button. Each tells the state when it takes or loses the focus: Enter activates the
/// button that has it ([`crate::protected::modal_key`]).
fn popup_buttons(view: &View, id: u64, buttons: &PopupButtons) -> Element {
    let cancel_view = view.clone();
    let press_view = view.clone();
    let handles = view.handles;
    let state = view.state;
    let PopupButtons {
        cancel_label,
        action_label,
        action_class,
        can_cancel,
        sent,
    } = buttons;
    rsx! {
        div { key: "{id}", class: "dialog-actions",
            button {
                class: "btn",
                r#type: "button",
                disabled: !can_cancel,
                onmounted: move |event| {
                    let element = event.data();
                    remember_popup_button(handles, ConfirmButton::Cancel, element.clone());
                    spawn(async move {
                        let _ = element.set_focus(true).await;
                    });
                },
                onfocus: move |_| popup_focused(state, ConfirmButton::Cancel),
                onblur: move |_| popup_blurred(state, ConfirmButton::Cancel),
                onclick: move |_| cancel(&cancel_view),
                "{cancel_label}"
            }
            button {
                class: "{action_class}",
                r#type: "button",
                disabled: *sent,
                onmounted: move |event| {
                    remember_popup_button(handles, ConfirmButton::Action, event.data());
                },
                onfocus: move |_| popup_focused(state, ConfirmButton::Action),
                onblur: move |_| popup_blurred(state, ConfirmButton::Action),
                onclick: move |_| press(&press_view),
                "{action_label}"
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
/// plugin approval and the confirmation popup of the host), the same disabled state and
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
