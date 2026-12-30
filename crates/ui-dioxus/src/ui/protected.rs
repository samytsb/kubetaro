//! The protected actions on screen: the container chooser, the scale dialog and the
//! confirmation popup, "Ouvrir un shell" of the "⋯" menu of the "Why?", the exec banner
//! and the toast. The buttons of the action bar ("Shell", "Mettre à l'échelle…",
//! "Redémarrer…", "Cordonner…", "Drainer…", "Déclencher…", "Suspendre…", "Éditer",
//! "Supprimer…") are drawn by [`super::actions`]; the editor of an edit by
//! [`super::edit`], the popup of a group by [`super::group`].
//!
//! The rules come from [`crate::protected`]; this module draws them and wires the
//! buttons. Everything the host must decide goes to it as a command: the UI asks, shows
//! the popup of the host, and sends its action button once.
//!
//! The buttons of a detail that act at once (the action bar: "Shell", "Redirection de
//! port…", "Éditer", "Supprimer…"; "Afficher les valeurs" of [`super::secret_values`]) ignore
//! clicks, and take no pointer event, for
//! [`crate::state::CLICK_GUARD`] after the detail opened: the second click of the double
//! click that opened it lands on them. The action button of the popup does the same for
//! as long after the popup opened, Enter included.

use std::rc::Rc;
use std::time::Instant;

use dioxus::desktop::DesktopContext;
use dioxus::desktop::tao::event::{Event as WindowLoopEvent, WindowEvent};
use dioxus::prelude::*;
use kd_api::catalog::{exec_shell_key, protected_action_key};
use kd_api::edit::{EditChange, EditChangeKind};
use kd_api::group::GroupAction;
use kd_api::protected::{
    ConfirmationRequest, DRAIN_FLAGS, DeleteConsequence, ExecShellChoice, MAX_REPLICAS,
    ProtectedAction, WriteFacts, WriteNote,
};
use kd_api::view::TableId;
use kd_api::{Code, Command, ObjectKey, Params};
use kd_catalog::create::keys as create_keys;
use kd_catalog::group::{keys as group_keys, toast_key};
use kd_catalog::keys;

use super::{Handles, View, icons};
use crate::clipboard;
use crate::keys::{Effect, FocusTarget, KeyInput, focus_back};
use crate::protected::{
    ConfirmButton, ContainerChooser, ExecBanner, GroupLeave, ProtectedData, ProtectedKey,
    ProtectedModal, ProtectedNotice, ScaleDialog, Toast, action_guarded, cancel_commands,
    confirm_block, exec_block, exec_click, forget_on_navigation, held_replicas, hide_popup,
    leave_group, modal, modal_key, move_chooser, offers_terminal, open_pending_exec,
    popup_guard_end, prefill_scale, press_action, press_terminal, reconcile_popup, write_in_flight,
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
/// of an exec once the detail of its Pod is there, prefills the scale dialog with the
/// replicas the app holds (until the user types), keeps the state of the confirmation
/// popup with its request (a new popup opens now, "Annuler" focused) and the port
/// fields with their dialog (and the unfolded row of the page of the port-forwards
/// with its row; a dialog that shows folds it), drops the values of a Secret the detail no longer
/// shows and the content of a Helm release likewise (telling the host), asks again for the YAML of a Secret that changed while
/// its YAML tab is open, and keeps the editor of the YAML tab with the YAML read and
/// the answers of the host ([`crate::edit::reconcile`]: an applied edit reads the YAML
/// again; an editor that went during its check cancels it).
///
/// Returns where the focus goes when the text field of the editor had it and went:
/// the caller moves it ([`super::focus`]).
pub fn after_change(
    source: &Source,
    state: &mut Signal<UiState>,
    data: &mut Signal<HostData>,
    frame: &Frame,
) -> Option<FocusTarget> {
    let mut next = state.peek().clone();
    let mut protected = data.peek().protected.clone();
    let mut values = data.peek().secret_values.clone();
    let mut release = data.peek().release.clone();
    let mut yaml_dropped = data.peek().yaml_dropped.clone();
    let detail = data.peek().detail.clone();
    open_pending_exec(&mut next, detail.as_deref());
    if let Some(object) = next
        .protected
        .scale
        .as_ref()
        .map(|dialog| dialog.object.clone())
    {
        let held = held_replicas(frame, detail.as_deref(), &object);
        prefill_scale(&mut next.protected, held);
    }
    // The popup of a check cancelled as it came never opens: the host forgets it.
    let forget_create = crate::create::reconcile(&mut next.protected, &mut protected);
    let now = next.clock.now();
    reconcile_popup(&mut next.protected, &protected, now);
    if next.picker.open || crate::live::modal(&next, frame).is_some() {
        hide_popup(&mut next.protected);
    }
    let other_dialog =
        crate::live::modal(&next, frame).is_some() || modal(&next, &protected).is_some();
    crate::port_forward::reconcile(
        &mut next.port_forward,
        &data.peek().port_forward,
        &frame.status.forwards,
        other_dialog,
    );
    next.port_forward
        .follow(&frame.status.forwards, &frame.status.saved_forwards);
    forget_on_navigation(&next, &mut protected);
    let tell_host = crate::secret_values::forget_elsewhere(&mut next, &mut values);
    let hide_release = crate::helm::forget_elsewhere(&mut next, &mut release);
    let yaml_again = crate::secret_values::yaml_again(&next, &mut yaml_dropped);
    let reconciled = crate::edit::reconcile(
        &mut next,
        &mut protected,
        data.peek().yaml.as_deref(),
        values.as_ref(),
    );
    let edited = reconciled.applied;
    let changed = {
        let current = data.peek();
        protected != current.protected
            || values != current.secret_values
            || release != current.release
            || yaml_dropped != current.yaml_dropped
            || edited.is_some()
    };
    if changed {
        data.with_mut(|data| {
            data.protected = protected;
            data.secret_values = values;
            data.release = release;
            data.yaml_dropped = yaml_dropped;
            // The edit was applied: the YAML shown is the object before it.
            if edited.is_some() {
                data.yaml = None;
            }
        });
    }
    if next != *state.peek() {
        state.set(next);
    }
    if tell_host {
        send(source, frame, crate::secret_values::hide());
    }
    if hide_release {
        send(source, frame, Command::HideRelease);
    }
    let mut commands: Vec<Command> = yaml_again.into_iter().chain(forget_create).collect();
    if let Some(key) = edited {
        let command = Command::RequestYaml { key };
        // One read, even when the Secret edited also changed while its values showed.
        if !commands.contains(&command) {
            commands.push(command);
        }
    }
    // The editor went during its check: the host forgets it, its popup never opens.
    if reconciled.cancel {
        commands.push(Command::CancelProtectedAction);
    }
    for command in commands {
        // The YAML tab of the detail: the generation of the table under it.
        let table = state.peek().active_table();
        let _ = source.send(frame.generation_for(table), command);
    }
    reconciled
        .refocus
        .then(|| FocusTarget::of_region(state.peek().focus))
}

/// Whether a protected dialog or the port-forward dialog is on screen (the window
/// under it is inert). The context picker takes their place while it is open.
pub fn dialog_open(view: &View) -> bool {
    !view.ui.picker.open
        && crate::live::modal(&view.ui, &view.frame).is_none()
        && (modal(&view.ui, &view.data.protected).is_some()
            || view.data.port_forward.dialog.is_some())
}

/// The keys while a protected dialog is open; returns whether one was open (the dialog
/// then owns every key: the window shortcuts are off). In the popup, Enter activates
/// only the button that has the focus (never by default: the key is held), and Tab
/// stays between its two buttons (and the names of a group).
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
        ProtectedKey::Leave => {
            event.prevent_default();
            leave(view, false);
        }
        ProtectedKey::Press => {
            event.prevent_default();
            press(view);
        }
        ProtectedKey::PressTerminal => {
            event.prevent_default();
            press_button(view, press_terminal);
        }
        ProtectedKey::PressAnother => {
            event.prevent_default();
            super::debug_shell::add_another(view);
        }
        ProtectedKey::Focus(button) => {
            event.prevent_default();
            // A disabled button cannot take the focus: the action once sent, "Annuler"
            // of a delete or an edit under way.
            let usable = match button {
                ConfirmButton::Action | ConfirmButton::Terminal => {
                    !ui.protected.popup.sent
                        && !crate::operate::reads(&data)
                        && crate::debug_shell::can_press(&ui, &data)
                }
                ConfirmButton::Option | ConfirmButton::Image | ConfirmButton::Another => {
                    !ui.protected.popup.sent
                }
                ConfirmButton::Cancel => !write_in_flight(&ui.protected, &data),
                ConfirmButton::Names => true,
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
        ProtectedKey::ChooseDebug => {
            event.prevent_default();
            if let ProtectedModal::Chooser(chooser) = open {
                choose_debug(view, chooser.cursor);
            }
        }
        ProtectedKey::Submit => {
            event.prevent_default();
            submit_scale(view);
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

/// "Annuler" or Escape: the chooser or the scale dialog closes, or the confirmation is
/// cancelled. The focus goes back to the region it was in. A delete, an edit, a scale
/// or a restart already sent cannot be cancelled: nothing happens until the host
/// answers. Escape on the popup of a group cancels it, stops it or closes its result
/// ([`leave`]).
pub fn cancel(view: &View) {
    if super::create::cancel(view) {
        return;
    }
    if view.host_data.peek().protected.group.request().is_some() {
        leave(view, true);
        return;
    }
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
        ui.protected.scale = None;
        ui.protected.policy = None;
        ui.protected.group.scale = None;
        ui.protected.popup = crate::protected::ConfirmPopup::default();
        vec![Effect::Focus(FocusTarget::of_region(ui.focus))]
    });
}

/// The safe button of the popup of a group, or Escape (`escape`): "Annuler" before it is
/// sent, "Arrêter" while it runs (the popup stays until the last answer), "Fermer" on its
/// result ([`leave_group`]). A popup that closes gives the focus back to its region.
pub(super) fn leave(view: &View, escape: bool) {
    if super::create::leave_button(view, escape) {
        return;
    }
    let protected = view.host_data.peek().protected.clone();
    let mut next = view.state.peek().clone();
    let command = match leave_group(&mut next, &protected, escape) {
        GroupLeave::Stay => return,
        GroupLeave::Stop(command) => {
            send(&view.app.source, &view.frame, command);
            view.update(move |ui| {
                ui.protected.popup = next.protected.popup;
                Vec::new()
            });
            return;
        }
        GroupLeave::Cancel(command) => Some(command),
        GroupLeave::Close => None,
    };
    if let Some(command) = command {
        send(&view.app.source, &view.frame, command);
    }
    let mut data = view.host_data;
    data.with_mut(|data| data.protected.group.close());
    view.update(|ui| {
        ui.protected.popup = crate::protected::ConfirmPopup::default();
        vec![Effect::Focus(FocusTarget::of_region(ui.focus))]
    });
}

/// Enter or "Continuer…" of the scale dialog: the host is asked for the popup of the
/// scale to the replicas typed (or says why it cannot run), and the dialog closes. The
/// focus goes back to the region it was in, as on "Annuler": the field that had it is
/// gone, and a refusal is a toast with no popup to take it. Nothing while the field is
/// not a number from 0 to the maximum, and nothing offline ([`super::next_step`]). The dialog
/// of a group asks for the group.
pub fn submit_scale(view: &View) {
    if crate::protected::offline(&view.frame).is_some() {
        return;
    }
    let group = view.state.peek().protected.group.scale.clone();
    if let Some(dialog) = group {
        let list = super::row_menu::nav_table(&view.frame, dialog.table);
        view.update(|ui| {
            let Some(mut effects) = crate::group::submit_scale(ui, list) else {
                return Vec::new();
            };
            effects.push(Effect::Focus(FocusTarget::of_region(ui.focus)));
            effects
        });
        return;
    }
    let mut next = view.state.peek().protected.clone();
    let Some(command) = crate::protected::submit_scale(&mut next) else {
        return;
    };
    send(&view.app.source, &view.frame, command);
    view.update(move |ui| {
        ui.protected.scale = next.scale;
        vec![Effect::Focus(FocusTarget::of_region(ui.focus))]
    });
}

/// The action button of the popup ("Supprimer", "Ouvrir le shell") clicked, or Enter
/// while it has the focus: sends the confirmation once, unless its guard runs
/// ([`press_action`]) or the button is dimmed ([`dimmed_action`]). The popup then waits for the host; the keys stay with the window
/// (the button, now disabled, cannot keep the focus). For a group the focus goes to
/// "Arrêter", which comes in place of "Annuler".
pub fn press(view: &View) {
    if confirm_block(&view.frame, &view.host_data.peek().protected).is_some() {
        return;
    }
    press_button(view, press_action);
}

/// Why the action button of the popup is dimmed ([`confirm_block`]), its tooltip and its
/// description ([`dimmed_reason`]): never `disabled`, it keeps the focus and comes back with
/// the network.
pub(super) fn dimmed_action(view: &View) -> Option<String> {
    let (code, params) = confirm_block(&view.frame, &view.data.protected)?;
    Some(reason_text(view, code, &params))
}

/// The id of the hidden description of a dimmed action button.
pub(super) const DIMMED_REASON_ID: &str = "kd-confirm-reason";

/// The hidden description of a dimmed action button, beside it.
pub(super) fn dimmed_reason(reason: Option<&str>) -> Element {
    let Some(reason) = reason else {
        return rsx! {};
    };
    rsx! {
        span { id: DIMMED_REASON_ID, class: "vh", "{reason}" }
    }
}

/// Presses the button of the popup that `take` is about.
fn press_button(view: &View, take: fn(&mut UiState, &ProtectedData) -> Option<Command>) {
    let data = view.host_data.peek().protected.clone();
    let group = data.group.request().is_some() || data.create.request().is_some();
    let mut next = view.state.peek().clone();
    let Some(command) = take(&mut next, &data) else {
        return;
    };
    send(&view.app.source, &view.frame, command);
    view.update(move |ui| {
        ui.protected.popup = next.protected.popup;
        Vec::new()
    });
    if group {
        return;
    }
    if let Some(app) = view.handles.app.peek().clone() {
        spawn(async move {
            let _ = app.set_focus(true).await;
        });
    }
}

/// Remembers a mounted button of the popup, for Tab to move to it.
pub(super) fn remember_popup_button(
    handles: Handles,
    button: ConfirmButton,
    element: Rc<MountedData>,
) {
    let mut buttons = handles.popup_buttons;
    buttons.write().insert(button, element);
}

/// Gives the DOM focus to an element as it comes on screen, over what the menu that opened it
/// gives it back to ([`super::take_focus`]).
pub(super) fn focus_on_mount(handles: Handles, event: &MountedEvent) {
    super::take_focus(handles, event.data());
}

/// Gives the DOM focus to a button of the popup (best effort).
pub(super) fn focus_popup_button(handles: Handles, button: ConfirmButton) {
    let element = handles.popup_buttons.peek().get(&button).cloned();
    if let Some(element) = element {
        spawn(async move {
            let _ = element.set_focus(true).await;
        });
    }
}

/// A button of the popup took the focus (Tab, a click, the focus given when it opens).
pub(super) fn popup_focused(mut state: Signal<UiState>, button: ConfirmButton) {
    if state.peek().protected.popup.focus != Some(button) {
        state.with_mut(|ui| ui.protected.popup.focus = Some(button));
    }
}

/// A button of the popup lost the focus: Enter activates nothing until one has it again.
pub(super) fn popup_blurred(mut state: Signal<UiState>, button: ConfirmButton) {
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

/// "Conteneur de debug…" of row `index` of the chooser, or `d` on the current row: the host is
/// asked for a debug container beside it, and the chooser closes. Nothing beside a container
/// that cannot have one.
pub(super) fn choose_debug(view: &View, index: usize) {
    let ui = view.state.peek().clone();
    let Some(command) = ui
        .protected
        .chooser
        .and_then(|chooser| crate::protected::debug_request(&chooser, index, ui.language))
    else {
        return;
    };
    send(&view.app.source, &view.frame, command);
    view.update(|ui| {
        ui.protected.chooser = None;
        Vec::new()
    });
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
/// wakes it only once a second); and when the drawer that followed the selection of a
/// generic list may ask for its object ([`crate::drawer::due_end`]). `scheduled` holds
/// the end already asked for.
pub fn wake_after_click_guard(view: &View, mut scheduled: CopyValue<Option<Instant>>) {
    let ends = [
        view.ui.detail_click_guard_end(),
        popup_guard_end(&view.ui, &view.data.protected),
        crate::drawer::due_end(&view.ui),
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
/// Nothing is cleaned when the close only asks a question (`asks`: [`super::quit`]).
pub fn watch_window(asks: impl Fn() -> bool + 'static) {
    let Some(desktop) = try_consume_context::<DesktopContext>() else {
        return;
    };
    // Kept for the whole life of the window.
    let _handler = desktop.create_wry_event_handler(move |event, _target| match event {
        WindowLoopEvent::WindowEvent {
            event: WindowEvent::CloseRequested,
            ..
        } if asks() => {}
        WindowLoopEvent::WindowEvent {
            event: WindowEvent::CloseRequested | WindowEvent::Destroyed,
            ..
        }
        | WindowLoopEvent::LoopDestroyed => clean_up(),
        _ => {}
    });
}

/// What every way out of the app does.
pub(super) fn clean_up() {
    clipboard::clear_on_quit();
    kd_shell::live::stop_all_port_forwards();
}

// ------------------------------------------------------------------ dialogs

/// The protected dialog of the frame, if any (a dialog of the connection comes first).
pub fn dialogs(view: &View) -> Element {
    if crate::live::modal(&view.ui, &view.frame).is_some() {
        return rsx! {};
    }
    match modal(&view.ui, &view.data.protected) {
        Some(ProtectedModal::Confirm(request)) => confirm_dialog(view, &request),
        Some(ProtectedModal::Debug(_)) => match &view.data.protected.confirmation {
            Some(request) => confirm_dialog(view, request),
            None => rsx! {},
        },
        Some(ProtectedModal::Scale(dialog)) => scale_dialog(view, &dialog),
        Some(ProtectedModal::Chooser(chooser)) => chooser_dialog(view, &chooser),
        Some(ProtectedModal::GroupScale(dialog)) => super::group::scale_dialog(view, &dialog),
        Some(ProtectedModal::Group { step, .. }) => super::group::dialog(view, step),
        Some(ProtectedModal::Create(stage)) => super::create::dialog(view, stage),
        Some(ProtectedModal::Policy(form)) => super::compliance_orders::dialog(view, &form),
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

/// What the popup says it will do. A shell names the program the host found for it; without
/// one, the template of the settings opens a `kubectl debug`.
fn action_text(view: &View, request: &ConfirmationRequest) -> String {
    let catalog = view.catalog();
    let (ProtectedAction::Exec { container, .. }, Some(facts)) = (&request.action, &request.exec)
    else {
        return catalog.protected_action(&request.action);
    };
    let program = facts
        .program
        .clone()
        .unwrap_or_else(|| catalog.text(exec_shell_key(ExecShellChoice::KubectlDebug)));
    catalog.text_with(
        protected_action_key(&request.action),
        &[("container", container), ("shell", &program)],
    )
}

/// The confirmation popup of the host: the action, the context, namespace, object and
/// identity, then "Annuler" and the action button ("Ouvrir le shell").
///
/// A delete names its object instead: "Supprimer Pod api-0", its UID in the recap, what
/// deleting it does (fixed lines, the last one always: it cannot be undone), and
/// "Supprimer" in the danger style. An edit too: "Modifier Deployment api", its UID and
/// the version read in the recap, then the changed paths with their values before and
/// after (a value of a Secret masked; "+n autres changements" past the list), and
/// "Appliquer". A scale and a restart name their workload too: "Mettre à l'échelle
/// Deployment api" with "Réplicas 3 → 5" in the recap and the notes the app holds (an
/// HPA that manages it, Argo CD that tracks it), "Redémarrer Deployment api" with what
/// a restart does. A cordon, a suspend and a trigger name their object the same way,
/// with what they do (and, for a suspend, Argo CD that tracks it); a trigger also
/// names the Job it creates ("Nouveau Job"). Once sent none can be cancelled:
/// "Annuler" is disabled until the host answers. A drain names its Node ("Drainer Node
/// worker-1"), the command its terminal runs ("Commande"), what it does, and
/// "Drainer dans un terminal" in the danger style.
///
/// The action button takes no pointer event (`guarded`) and ignores every activation
/// while its guard runs ([`action_guarded`]), and is disabled once pressed.
fn confirm_dialog(view: &View, request: &ConfirmationRequest) -> Element {
    let catalog = view.catalog();
    let facts = request.delete.as_ref();
    let edit = request.edit.as_ref();
    let write = request.write.as_ref();
    // A delete, an edit or a write names its object: its real kind, its uid.
    let named = facts
        .map(|facts| (&facts.kind_name, &facts.uid))
        .or(edit.map(|edit| (&edit.kind_name, &edit.uid)))
        .or(write.map(|write| (&write.kind_name, &write.uid)));
    let context = display_safe(&request.context).into_owned();
    let title = catalog.text_with(keys::CONFIRM_TITLE, &[("context", &context)]);
    let debug = super::debug_shell::popup(view, request);
    let action = match &debug {
        Some(debug) => debug.title.clone(),
        None => display_safe(&action_text(view, request)).into_owned(),
    };
    // What an operator carries out has its own texts, and may have a box to tick.
    let operated = kd_catalog::operate::texts(&request.action);
    let empty = catalog.text(keys::TABLE_CELL_EMPTY);
    let drain = matches!(request.action, ProtectedAction::Drain { .. });
    // A cluster-scoped object of a delete, an edit, a write or a drain has no namespace
    // line.
    let namespace = match (&request.namespace, named) {
        (Some(namespace), _) => Some(display_safe(namespace).into_owned()),
        (None, Some(_)) => None,
        (None, None) if drain => None,
        (None, None) => Some(empty.clone()),
    };
    let (kind, object) = match named {
        // The recap names the real kind, never "Resource".
        Some((kind_name, _)) => (
            display_safe(kind_name).into_owned(),
            super::detail::qualified(&request.object),
        ),
        // A drain targets a Node only (the host checks it).
        None if drain => (NODE.to_string(), super::detail::qualified(&request.object)),
        None => match super::release_changes::popup_kind(&request.action) {
            Some(_) => (
                String::new(),
                display_safe(&request.object.name).into_owned(),
            ),
            None => object_text(&request.object),
        },
    };
    let object_name = display_safe(&request.object.name).into_owned();
    let named_line = |key: &str| catalog.text_with(key, &[("kind", &kind), ("name", &object_name)]);
    let action_line = match (&request.action, facts, edit, write) {
        (ProtectedAction::ForceDelete { .. }, Some(_), _, _) => {
            named_line(kd_catalog::deletion::keys::FORCE_OBJECT)
        }
        (_, Some(_), _, _) => named_line(keys::CONFIRM_DELETE_OBJECT),
        (_, None, Some(_), _) => named_line(keys::CONFIRM_EDIT_OBJECT),
        (ProtectedAction::Scale { .. }, None, None, Some(_)) => {
            named_line(keys::CONFIRM_SCALE_OBJECT)
        }
        (ProtectedAction::Restart { .. }, None, None, Some(_)) => {
            named_line(keys::CONFIRM_RESTART_OBJECT)
        }
        (ProtectedAction::Cordon { unschedulable, .. }, None, None, Some(_)) => {
            named_line(if *unschedulable {
                keys::CONFIRM_CORDON_OBJECT
            } else {
                keys::CONFIRM_UNCORDON_OBJECT
            })
        }
        (ProtectedAction::Suspend { suspend, .. }, None, None, Some(_)) => {
            named_line(if *suspend {
                keys::CONFIRM_SUSPEND_OBJECT
            } else {
                keys::CONFIRM_RESUME_OBJECT
            })
        }
        (ProtectedAction::Trigger { .. }, None, None, Some(_)) => {
            named_line(keys::CONFIRM_TRIGGER_OBJECT)
        }
        (ProtectedAction::Drain { .. }, ..) => named_line(keys::CONFIRM_DRAIN_OBJECT),
        _ => super::release_changes::popup_title(view, &request.action).unwrap_or_else(|| {
            operated.map_or_else(|| action.clone(), |texts| named_line(texts.title))
        }),
    };
    // A trigger: the name of the Job it creates.
    let job = write
        .and_then(|write| write.job.as_deref())
        .map(|job| display_safe(job).into_owned());
    // A drain: the command its terminal runs.
    let command = drain.then(|| {
        let node = display_safe(&request.object.name).into_owned();
        format!("kubectl drain {node} {}", DRAIN_FLAGS.join(" "))
    });
    // A scale: the replicas held, then those asked for ("3 → 5"; "—" when not held).
    let replicas = match (&request.action, write) {
        (ProtectedAction::Scale { replicas, .. }, Some(write)) => Some((
            write
                .replicas
                .map_or_else(|| empty.clone(), |held| held.to_string()),
            replicas.to_string(),
        )),
        _ => None,
    };
    let (policy_rows, policy_notes) = super::compliance_orders::popup(view, request).unzip();
    let notes = match write {
        // It says what it read of the rule.
        _ if policy_notes.is_some() => policy_notes,
        Some(write) => Some(write_notes(view, &request.action, write)),
        None if drain => Some(effect_note(catalog.text(keys::DRAIN_EFFECT))),
        None => None,
    };
    let uid = named.map(|(_, uid)| display_safe(uid).into_owned());
    let version = edit.map(|edit| display_safe(&edit.resource_version).into_owned());
    let consequences = facts.map(|facts| delete_consequences(view, &facts.consequences));
    let changes = edit.map(|edit| change_list(view, None, &edit.changes, edit.more));
    let rollback_rows = super::rollout::recap_rows(view, request);
    let rollback_changes = super::rollout::changes(view, request);
    let application_rows = super::argo_tabs::recap_rows(view, request);
    let order_rows = super::argo_rollout::recap_rows(view, request);
    let identity = display_safe(&request.identity).into_owned();
    let popup = &view.ui.protected.popup;
    let sent = popup.request == Some(request.request) && popup.sent;
    let waiting = match &request.action {
        ProtectedAction::Delete { .. } | ProtectedAction::ForceDelete { .. } if sent => {
            Some(catalog.text_with(keys::DELETE_WAITING, &[("name", &object_name)]))
        }
        ProtectedAction::Edit { .. } if sent => {
            Some(catalog.text_with(keys::EDIT_WAITING, &[("name", &object_name)]))
        }
        ProtectedAction::Scale { .. } if sent => {
            Some(catalog.text_with(keys::SCALE_WAITING, &[("name", &object_name)]))
        }
        ProtectedAction::Restart { .. } if sent => {
            Some(catalog.text_with(keys::RESTART_WAITING, &[("name", &object_name)]))
        }
        ProtectedAction::Cordon { unschedulable, .. } if sent => Some(catalog.text_with(
            if *unschedulable {
                keys::CORDON_WAITING
            } else {
                keys::UNCORDON_WAITING
            },
            &[("name", &object_name)],
        )),
        ProtectedAction::Suspend { suspend, .. } if sent => Some(catalog.text_with(
            if *suspend {
                keys::SUSPEND_WAITING
            } else {
                keys::RESUME_WAITING
            },
            &[("name", &object_name)],
        )),
        ProtectedAction::RemoveFinalizer { .. } if sent => Some(catalog.text_with(
            kd_catalog::deletion::keys::REMOVE_WAITING,
            &[("name", &object_name)],
        )),
        ProtectedAction::Trigger { .. } if sent => job
            .as_ref()
            .map(|job| catalog.text_with(keys::TRIGGER_WAITING, &[("job", job)])),
        _ if sent && operated.is_some() => Some(catalog.text_with(
            kd_catalog::operate::keys::WAITING,
            &[("name", &object_name)],
        )),
        _ => None,
    };
    let sync_rows = super::operate::sync_rows(view, request);
    let option = operated.map(|texts| super::operate::option(view, request, &texts));
    let labels = [
        catalog.text(keys::CONFIRM_CONTEXT),
        catalog.text(keys::CONFIRM_NAMESPACE),
        super::release_changes::popup_kind(&request.action)
            .map_or_else(|| catalog.text(keys::CONFIRM_OBJECT), str::to_string),
        catalog.text(keys::CONFIRM_ACTION),
        catalog.text(keys::CONFIRM_IDENTITY),
        catalog.text(keys::CONFIRM_UID),
        catalog.text(keys::CONFIRM_RESOURCE_VERSION),
        catalog.text(keys::SCALE_REPLICAS),
        catalog.text(keys::CONFIRM_JOB),
        catalog.text(keys::CONFIRM_COMMAND),
    ];
    let (action_label, action_class) = match &request.action {
        ProtectedAction::Delete { .. } => (catalog.text(keys::CONFIRM_DELETE_SUBMIT), "btn danger"),
        // What it frees, and on what disk a second Pod may start: the danger style.
        ProtectedAction::ForceDelete { .. } => (
            catalog.text(kd_catalog::deletion::keys::FORCE),
            "btn danger",
        ),
        ProtectedAction::RemoveFinalizer { .. } => (
            catalog.text(kd_catalog::deletion::keys::REMOVE_SUBMIT),
            "btn danger",
        ),
        ProtectedAction::Exec { .. } => (catalog.text(keys::CONFIRM_EXEC_SUBMIT), "btn primary"),
        ProtectedAction::SendFile { .. } => (
            catalog.text(kd_catalog::pod_files::keys::SEND_SUBMIT),
            "btn primary",
        ),
        ProtectedAction::UpgradeRelease { .. } => (
            catalog.text(kd_catalog::release_changes::keys::POPUP_SUBMIT_UPGRADE),
            "btn primary",
        ),
        ProtectedAction::RollBackRelease { .. } => (
            catalog.text(kd_catalog::release_changes::keys::POPUP_SUBMIT_ROLLBACK),
            "btn primary",
        ),
        ProtectedAction::Edit { .. } => (catalog.text(keys::CONFIRM_EDIT_SUBMIT), "btn primary"),
        ProtectedAction::Scale { .. } => (catalog.text(keys::CONFIRM_SCALE_SUBMIT), "btn primary"),
        ProtectedAction::Restart { .. } => {
            (catalog.text(keys::CONFIRM_RESTART_SUBMIT), "btn primary")
        }
        ProtectedAction::Cordon {
            unschedulable: true,
            ..
        } => (catalog.text(keys::CONFIRM_CORDON_SUBMIT), "btn primary"),
        ProtectedAction::Cordon {
            unschedulable: false,
            ..
        } => (catalog.text(keys::CONFIRM_UNCORDON_SUBMIT), "btn primary"),
        ProtectedAction::Suspend { suspend: true, .. } => {
            (catalog.text(keys::CONFIRM_SUSPEND_SUBMIT), "btn primary")
        }
        ProtectedAction::Suspend { suspend: false, .. } => {
            (catalog.text(keys::CONFIRM_RESUME_SUBMIT), "btn primary")
        }
        ProtectedAction::Trigger { .. } => {
            (catalog.text(keys::CONFIRM_TRIGGER_SUBMIT), "btn primary")
        }
        action @ (ProtectedAction::Refresh { .. }
        | ProtectedAction::Sync { .. }
        | ProtectedAction::Resync { .. }
        | ProtectedAction::Renew { .. }
        | ProtectedAction::Rollback { .. }
        | ProtectedAction::RollBackApplication { .. }
        | ProtectedAction::OrderRollout { .. }
        | ProtectedAction::OrderPolicy { .. }) => operated
            .map(|texts| super::operate::submit(view, &texts, action))
            .unwrap_or_default(),
        // It evicts the Pods of the Node: the danger style, like a delete.
        ProtectedAction::Drain { .. } => (catalog.text(keys::CONFIRM_DRAIN_SUBMIT), "btn danger"),
    };
    let action_class = if action_guarded(&view.ui, &view.data.protected) {
        format!("{action_class} guarded")
    } else {
        action_class.to_string()
    };
    let exec = request.exec.as_ref();
    // A debug container has its own button, or none when the Pod cannot take one.
    let (action_label, ready, another_label) = match &debug {
        Some(debug) => (debug.submit.clone(), debug.ready, debug.another.clone()),
        None => (Some(action_label), true, None),
    };
    let cancel_key = if action_label.is_some() {
        keys::ACTION_CANCEL
    } else {
        keys::ACTION_CLOSE
    };
    let (debug_rows, debug_notes) = match debug {
        Some(debug) => (debug.rows, debug.notes),
        None => (rsx! {}, rsx! {}),
    };
    let buttons = PopupButtons {
        another_label,
        terminal_label: offers_terminal(request)
            .then(|| catalog.text(kd_catalog::pod_shell::keys::IN_TERMINAL)),
        cancel_label: catalog.text(cancel_key),
        action_label,
        action_class,
        // A delete, an edit or a write sent cannot be cancelled: the popup waits for the
        // host.
        can_cancel: !(sent && named.is_some()),
        // A sync and a rollback say what they do before their button takes a press.
        sent: sent
            || !ready
            || crate::operate::reads(&view.data.protected)
            || super::release_changes::gone(view, &request.action),
    };
    // The box ticked, or the Application read: another request, the same popup.
    let shown = popup.first.map_or(request.request, |(first, _)| first);
    rsx! {
        div { class: "modal-scrim", "aria-hidden": "true" }
        div {
            class: "dialog protected-confirm on-slab",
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
                        if !kind.is_empty() {
                            "{kind} "
                        }
                        code { "{object}" }
                    }
                }
                if let Some(uid) = uid {
                    div { class: "recap-row",
                        dt { "{labels[5]}" }
                        dd { code { "{uid}" } }
                    }
                }
                if let Some(version) = version {
                    div { class: "recap-row",
                        dt { "{labels[6]}" }
                        dd { code { "{version}" } }
                    }
                }
                if let Some((before, after)) = replicas {
                    div { class: "recap-row",
                        dt { "{labels[7]}" }
                        dd { class: "replicas",
                            code { class: "before", "{before}" }
                            span { class: "arrow", " → " }
                            code { class: "after", "{after}" }
                        }
                    }
                }
                if let Some(job) = job {
                    div { class: "recap-row",
                        dt { "{labels[8]}" }
                        dd { code { "{job}" } }
                    }
                }
                if let Some(command) = command {
                    div { class: "recap-row",
                        dt { "{labels[9]}" }
                        dd { code { class: "selectable", "{command}" } }
                    }
                }
                {super::files_tab::recap_rows(view, &request.action)}
                {debug_rows}
                {super::release_changes::recap_rows(view, &request.action)}
                {sync_rows}
                {rollback_rows}
                {application_rows}
                {order_rows}
                {policy_rows}
                {super::why_deletion::recap_rows(view, request)}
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
            {changes}
            {rollback_changes}
            {notes}
            {exec.map(|facts| super::shell_panel::popup_note(view, facts))}
            {debug_notes}
            {super::why_deletion::popup_note(view, request)}
            {super::files_tab::popup_note(view, &request.action)}
            {super::release_changes::popup_note(view, &request.action)}
            {super::release_changes::popup_option(view, &request.action)}
            {option}
            if let Some(waiting) = waiting {
                p { class: "note", role: "status", "{waiting}" }
            }
            // Drawn again for a new popup: "Annuler" takes the focus again.
            for id in std::iter::once(shown) {
                {popup_buttons(view, id, &buttons)}
            }
        }
    }
}

/// What the two buttons of the popup show.
struct PopupButtons {
    /// "Dans mon terminal", beside a shell that opens in the app.
    terminal_label: Option<String>,
    /// "En ajouter un autre", when a debug container runs already.
    another_label: Option<String>,
    /// "Annuler", or "Fermer" without an action button.
    cancel_label: String,
    /// "Supprimer" or "Ouvrir le shell". `None`: the action cannot be done.
    action_label: Option<String>,
    /// Its class: the danger style for a delete, `guarded` while its guard runs.
    action_class: String,
    /// "Annuler" is enabled (not for a delete already sent).
    can_cancel: bool,
    /// The action was sent, or its popup is not complete yet: its button is disabled.
    sent: bool,
}

/// "Annuler", which takes the focus when the popup of request `id` opens, and the action
/// button. Each tells the state when it takes or loses the focus: Enter activates the
/// button that has it ([`crate::protected::modal_key`]).
fn popup_buttons(view: &View, id: u64, buttons: &PopupButtons) -> Element {
    let cancel_view = view.clone();
    let press_view = view.clone();
    let terminal_view = view.clone();
    let another_view = view.clone();
    let handles = view.handles;
    let state = view.state;
    let dimmed = if buttons.sent {
        None
    } else {
        dimmed_action(view)
    };
    // The guard of the action button is the one of this button too.
    let terminal_class = if buttons.action_class.contains("guarded") {
        "btn guarded"
    } else {
        "btn"
    };
    let PopupButtons {
        terminal_label,
        another_label,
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
                    super::take_focus(handles, element);
                },
                onfocus: move |_| popup_focused(state, ConfirmButton::Cancel),
                onblur: move |_| popup_blurred(state, ConfirmButton::Cancel),
                onclick: move |_| cancel(&cancel_view),
                "{cancel_label}"
            }
            if let Some(label) = terminal_label {
                button {
                    class: terminal_class,
                    r#type: "button",
                    disabled: *sent,
                    onmounted: move |event| {
                        remember_popup_button(handles, ConfirmButton::Terminal, event.data());
                    },
                    onfocus: move |_| popup_focused(state, ConfirmButton::Terminal),
                    onblur: move |_| popup_blurred(state, ConfirmButton::Terminal),
                    onclick: move |_| press_button(&terminal_view, press_terminal),
                    {super::icons::external(13)}
                    "{label}"
                }
            }
            if let Some(label) = another_label {
                button {
                    class: terminal_class,
                    r#type: "button",
                    disabled: *sent,
                    onmounted: move |event| {
                        remember_popup_button(handles, ConfirmButton::Another, event.data());
                    },
                    onfocus: move |_| popup_focused(state, ConfirmButton::Another),
                    onblur: move |_| popup_blurred(state, ConfirmButton::Another),
                    onclick: move |_| super::debug_shell::add_another(&another_view),
                    "{label}"
                }
            }
            if let Some(action_label) = action_label {
                button {
                    class: "{action_class}",
                    r#type: "button",
                    disabled: *sent,
                    title: dimmed.clone(),
                    "aria-disabled": dimmed.is_some().then_some("true"),
                    "aria-describedby": dimmed.is_some().then_some(DIMMED_REASON_ID),
                    onmounted: move |event| {
                        remember_popup_button(handles, ConfirmButton::Action, event.data());
                    },
                    onfocus: move |_| popup_focused(state, ConfirmButton::Action),
                    onblur: move |_| popup_blurred(state, ConfirmButton::Action),
                    onclick: move |_| press(&press_view),
                    "{action_label}"
                }
                {dimmed_reason(dimmed.as_deref())}
            }
        }
    }
}

/// The Kubernetes kind of the object of a drain (never translated).
const NODE: &str = "Node";

/// One plain line under the recap: what the action does.
fn effect_note(line: String) -> Element {
    effect_notes(vec![line])
}

/// The plain lines under the recap: what the action does.
fn effect_notes(lines: Vec<String>) -> Element {
    rsx! {
        div { class: "write-notes plain",
            for (index , line) in lines.into_iter().enumerate() {
                p { key: "{index}", "{line}" }
            }
        }
    }
}

/// What the popup of a write adds under the recap, from what the app already holds (no
/// request): what a restart, a cordon, an uncordon, a suspend, a resume or a trigger
/// does, in a plain line; then, for a scale, an HPA that manages its replicas, and for
/// a scale or a suspend, Argo CD that tracks it (each may set the value back), in the
/// warning well. Nothing for a scale without a note.
fn write_notes(view: &View, action: &ProtectedAction, write: &WriteFacts) -> Element {
    let catalog = view.catalog();
    let effect = match action {
        ProtectedAction::Restart { .. } => Some(keys::RESTART_ROLLOUT),
        ProtectedAction::Cordon {
            unschedulable: true,
            ..
        } => Some(keys::CORDON_EFFECT),
        ProtectedAction::Cordon {
            unschedulable: false,
            ..
        } => Some(keys::UNCORDON_EFFECT),
        ProtectedAction::Suspend { suspend: true, .. } => Some(keys::SUSPEND_EFFECT),
        ProtectedAction::Suspend { suspend: false, .. } => Some(keys::RESUME_EFFECT),
        ProtectedAction::Trigger { .. } => Some(keys::TRIGGER_EFFECT),
        // It has its own box ([`super::why_deletion::popup_note`]).
        ProtectedAction::RemoveFinalizer { .. } => None,
        _ => kd_catalog::operate::texts(action).map(|texts| texts.effect),
    }
    .map(|key| {
        // What an order does depends on where the Rollout stands.
        let own = super::argo_rollout::effects(view, action, write);
        let mut lines = own.unwrap_or_else(|| vec![catalog.text(key)]);
        // The way back of an Application: its source does not change.
        if matches!(action, ProtectedAction::RollBackApplication { .. }) {
            lines.push(catalog.text(kd_catalog::application::keys::EFFECT_SOURCE));
        }
        effect_notes(lines)
    });
    let lines: Vec<(usize, String)> = write
        .notes
        .iter()
        .map(|note| match note {
            WriteNote::Autoscaler { name } => {
                let name = display_safe(name).into_owned();
                catalog.text_with(keys::SCALE_NOTE_AUTOSCALER, &[("name", &name)])
            }
            WriteNote::ArgoCd {
                application: Some(application),
            } => {
                let application = display_safe(application).into_owned();
                catalog.text_with(keys::SCALE_NOTE_ARGO_APP, &[("application", &application)])
            }
            WriteNote::ArgoCd { application: None } => catalog.text(keys::SCALE_NOTE_ARGO),
            WriteNote::NoPeriodicRefresh => {
                catalog.text(kd_catalog::operate::keys::RESYNC_NO_PERIODIC)
            }
        })
        // A rollback says Argo CD with what it read of the Deployment.
        .chain(
            write
                .rollback
                .iter()
                .filter_map(|facts| facts.argo_cd.as_ref())
                .map(|argo| super::rollout::argo_text(view, argo)),
        )
        .enumerate()
        .collect();
    if lines.is_empty() {
        return rsx! {
            {effect}
        };
    }
    rsx! {
        {effect}
        div { class: "write-notes", role: "note",
            for (index , line) in lines {
                p { key: "{index}", "{line}" }
            }
        }
    }
}

/// The dialog of "Mettre à l'échelle…": the workload, its replicas now when the app
/// holds them, one number field (prefilled with them, focused), the bounds, then
/// "Annuler" and "Continuer…" (disabled while the field is not a number from 0 to the
/// maximum, dimmed offline). Enter continues, Escape closes. "Continuer…" only asks the host for the
/// popup "3 → 5": nothing is sent to the cluster before its button.
fn scale_dialog(view: &View, dialog: &ScaleDialog) -> Element {
    let catalog = view.catalog();
    let kind = super::kinds::kind_name(view, dialog.object.kind);
    let name = display_safe(&dialog.object.name).into_owned();
    let title = catalog.text_with(
        keys::CONFIRM_SCALE_OBJECT,
        &[("kind", &kind), ("name", &name)],
    );
    let context = view
        .frame
        .context_name()
        .map(|context| display_safe(context).into_owned())
        .unwrap_or_default();
    let namespace = dialog
        .object
        .namespace
        .as_deref()
        .map(|namespace| display_safe(namespace).into_owned());
    let labels = [
        catalog.text(keys::CONFIRM_CONTEXT),
        catalog.text(keys::CONFIRM_NAMESPACE),
        catalog.text(keys::CONFIRM_OBJECT),
    ];
    let current = dialog.current.map(|replicas| {
        catalog.text_with(keys::SCALE_CURRENT, &[("replicas", &replicas.to_string())])
    });
    let bounds = catalog.text_with(keys::SCALE_BOUNDS, &[("max", &MAX_REPLICAS.to_string())]);
    let help = match current {
        Some(current) => format!("{current} · {bounds}"),
        None => bounds,
    };
    let field = replicas_field(view, &dialog.value, help, |ui, text| {
        crate::protected::type_scale(&mut ui.protected, text);
    });
    let cancel_label = catalog.text(keys::ACTION_CANCEL);
    let continue_label = catalog.text(keys::SCALE_CONTINUE);
    let ready = dialog.replicas().is_some();
    let cancel_view = view.clone();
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
                        code { "{name}" }
                    }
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
                {super::next_step(view, &continue_label, ready, false, submit_scale)}
            }
        }
    }
}

/// The number field of a dialog of the replicas: `value`, focused as it opens, `help`
/// under it; `typed` keeps the new text.
pub(super) fn replicas_field(
    view: &View,
    value: &str,
    help: String,
    typed: fn(&mut UiState, String),
) -> Element {
    let label = view.catalog().text(keys::SCALE_REPLICAS);
    let max_length = MAX_REPLICAS.to_string().len().to_string();
    let view = view.clone();
    let handles = view.handles;
    rsx! {
        div { class: "pf-fields",
            div { class: "pf-field",
                label { r#for: SCALE_FIELD_ID, "{label}" }
                input {
                    id: SCALE_FIELD_ID,
                    r#type: "text",
                    inputmode: "numeric",
                    maxlength: "{max_length}",
                    spellcheck: "false",
                    autocomplete: "off",
                    value: "{value}",
                    "aria-describedby": SCALE_BOUNDS_ID,
                    onmounted: move |event| focus_on_mount(handles, &event),
                    oninput: move |event| {
                        let text = event.value();
                        view.update(move |ui| {
                            typed(ui, text);
                            Vec::new()
                        });
                    },
                }
                span { class: "pf-help", id: SCALE_BOUNDS_ID, "{help}" }
            }
        }
    }
}

/// The id of the field of the scale dialog.
const SCALE_FIELD_ID: &str = "kd-scale-replicas";

/// The id of the bounds under the field of the scale dialog (its description).
const SCALE_BOUNDS_ID: &str = "kd-scale-bounds";

/// One changed path of the popup of an edit, as drawn.
struct ChangeRow {
    index: usize,
    path: String,
    before: String,
    after: String,
    /// The value is one of a Secret: "valeur masquée" in place of both.
    masked: bool,
}

/// The changed paths of an edit, or of the Pod template of a rollback, under `heading`
/// ("Changements" when there is none), in the order of the object: the path in mono, then its
/// value before and after (compact JSON, cut by the host; "—" for none). A value under
/// `data` or `stringData` of a Secret is never shown: "valeur masquée" in its place. The
/// changes past the list are counted ("+3 autres changements").
pub(super) fn change_list(
    view: &View,
    heading: Option<String>,
    changes: &[EditChange],
    more: u32,
) -> Element {
    let heading = heading.unwrap_or_else(|| view.catalog().text(keys::CONFIRM_CHANGES));
    rsx! {
        div { class: "edit-changes",
            p { class: "edit-changes-title", "{heading}" }
            {change_items(view, changes, more)}
        }
    }
}

/// The paths of [`change_list`], without a heading nor a box of their own.
pub(super) fn change_items(view: &View, changes: &[EditChange], more: u32) -> Element {
    let catalog = view.catalog();
    let masked = catalog.text(keys::CONFIRM_MASKED);
    let empty = catalog.text(keys::TABLE_CELL_EMPTY);
    // A value that is not there (the "before" of an added path, the "after" of a
    // removed one) is "—", masked or not.
    let value = |value: &Option<String>, absent: bool, hidden: bool| -> String {
        match value {
            _ if absent => empty.clone(),
            _ if hidden => masked.clone(),
            Some(value) => display_safe(value).into_owned(),
            None => empty.clone(),
        }
    };
    let rows: Vec<ChangeRow> = changes
        .iter()
        .enumerate()
        .map(|(index, change)| ChangeRow {
            index,
            path: display_safe(&change.path).into_owned(),
            before: value(
                &change.before,
                change.kind == EditChangeKind::Added,
                change.masked,
            ),
            after: value(
                &change.after,
                change.kind == EditChangeKind::Removed,
                change.masked,
            ),
            masked: change.masked,
        })
        .collect();
    let more =
        (more > 0).then(|| catalog.text_count(keys::CONFIRM_MORE_CHANGES, u64::from(more), &[]));
    rsx! {
        ul {
            for row in rows {
                li { key: "{row.index}", class: "edit-change",
                    code { class: "path", "{row.path}" }
                    span { class: if row.masked { "values masked" } else { "values" },
                        span { class: "before", "{row.before}" }
                        span { class: "arrow", "aria-hidden": "true", "→" }
                        span { class: "after", "{row.after}" }
                    }
                }
            }
        }
        if let Some(more) = more {
            p { class: "note", "{more}" }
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
    let mut forced = Vec::new();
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
            DeleteConsequence::Forced { .. } => {
                forced = super::why_deletion::forced_lines(view, consequence);
            }
        }
    }
    let last = catalog.text(keys::DELETE_CONSEQUENCE_FINAL);
    rsx! {
        div { class: "delete-consequences",
            for (index , line) in forced.into_iter().enumerate() {
                p { key: "{index}", "{line}" }
            }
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
    let rows: Vec<(usize, String, bool, bool)> = chooser
        .containers
        .iter()
        .enumerate()
        .map(|(index, name)| {
            (
                index,
                display_safe(name).into_owned(),
                index == chooser.cursor,
                chooser.debuggable.contains(name),
            )
        })
        .collect();
    let cancel_view = view.clone();
    rsx! {
        div { class: "modal-scrim", "aria-hidden": "true" }
        div {
            class: "dialog exec-chooser on-slab",
            role: "dialog",
            "aria-modal": "true",
            "aria-label": "{title}",
            h2 {
                "{title} "
                code { "{pod}" }
            }
            p { class: "note", "{heading}" }
            ul { class: "chooser", role: "listbox", "aria-label": "{heading}",
                for (index , name , selected , debug) in rows {
                    {chooser_row(view, index, name, selected, debug)}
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
fn chooser_row(view: &View, index: usize, name: String, selected: bool, debug: bool) -> Element {
    let click_view = view.clone();
    let handles = view.handles;
    rsx! {
        li { key: "{index}", class: "dbg-row",
            button {
                title: "{name}",
                class: if selected { "option sel" } else { "option" },
                r#type: "button",
                role: "option",
                "aria-selected": if selected { "true" } else { "false" },
                onmounted: move |event| {
                    if selected {
                        focus_on_mount(handles, &event);
                    }
                },
                onclick: move |_| choose(&click_view, index),
                span { class: "mono", "{name}" }
            }
            if debug {
                {super::debug_shell::chooser_button(view, index, selected)}
            }
        }
    }
}

// ------------------------------------------------------------------ exec buttons

/// The id of the hidden reason of the Shell button of the detail bar (its accessible
/// description). The bar itself is drawn by [`super::actions`].
pub const DETAIL_EXEC_REASON_ID: &str = "detail-exec-reason";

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
                "aria-disabled": if disabled { "true" },
                "aria-describedby": described,
                onclick: move |_| {
                    if disabled {
                        return;
                    }
                    let pod = target.clone();
                    click_view
                        .update(move |ui| {
                            ui.pane.menu = false;
                            if let Some(detail) = ui.detail.as_mut() {
                                detail.why_menu = false;
                                detail.mode_menu = false;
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
/// script could not be written; also a failed delete or write, and a refused or failed
/// edit whose editor went (its message, the cluster's causes, the 403 command).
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
        // with "Copier la commande": there is nothing else to do.
        let checks = names_object(banner.code) && banner.command.is_some();
        // The action line of an edit speaks of its editor ("Le brouillon est gardé…"):
        // the banner shows an edit only when its editor went.
        let edits = banner.code.family() == kd_api::codes::CodeFamily::Edit;
        let detail = if checks || edits {
            None
        } else {
            catalog
                .action_once(banner.code, &banner.params, now)
                .map(|action| display_safe(&action).into_owned())
        };
        (reason_text(view, banner.code, &banner.params), detail)
    };
    let command = banner
        .command
        .as_deref()
        .map(|command| display_safe(command).into_owned());
    // A failed delete or write: what the cluster answered (made display-safe
    // by the host), and the causes it gave.
    let server_message = banner
        .params
        .get(kd_api::codes::param::MESSAGE)
        .filter(|_| names_object(banner.code))
        .map(|message| {
            let message = display_safe(message).into_owned();
            catalog.text_parts(keys::DELETE_SERVER_MESSAGE, "message", &message)
        });
    let causes: Vec<(usize, Option<String>, String)> = banner
        .causes
        .iter()
        .enumerate()
        .map(|(index, cause)| super::edit::cause_line(index, cause))
        .collect();
    let code_text = banner.code.as_str();
    let copy_label = catalog.text(keys::ACTION_COPY_COMMAND);
    let close_label = catalog.text(keys::ACTION_CLOSE);
    let copied = command.as_deref().and_then(|command| {
        super::banner::copied_text(view, crate::protected::EXEC_COMMAND_ID, command)
    });
    let copy_text = command.clone().unwrap_or_default();
    let copy_view = view.clone();
    let close_view = view.clone();
    rsx! {
        section { class: "banner critical exec-banner on-slab", role: "alert",
            div { class: "banner-body",
                p { class: "banner-title", "{title}" }
                p { class: "banner-detail",
                    if let Some(detail) = detail {
                        span { "{detail}" }
                    }
                    " "
                    code { class: "banner-code", "{code_text}" }
                }
                if let Some(message) = server_message {
                    p { class: "banner-detail server-message",
                        "{message.before}"
                        code { "{message.mono}" }
                        "{message.after}"
                    }
                }
                if !causes.is_empty() {
                    ul { class: "banner-causes",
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
                        onclick: move |_| super::banner::copy_command(&copy_view, crate::protected::EXEC_COMMAND_ID, &copy_text),
                        "{copy_label}"
                    }
                }
                button {
                    class: "btn",
                    r#type: "button",
                    onclick: move |_| {
                        let mut data = close_view.host_data;
                        data.with_mut(|data| data.protected.notice = None);
                        close_view.update(|ui| focus_back(ui));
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

/// Whether a code is about one object of a delete, a write or the reading before one (an edit
/// whose editor went included): its banner shows what the cluster answered, and its
/// `kubectl auth can-i` command once.
fn names_object(code: Code) -> bool {
    use kd_api::codes::CodeFamily;
    matches!(
        code.family(),
        CodeFamily::Delete
            | CodeFamily::Edit
            | CodeFamily::Scale
            | CodeFamily::Restart
            | CodeFamily::Cordon
            | CodeFamily::Suspend
            | CodeFamily::Trigger
            | CodeFamily::Read
            | CodeFamily::Write
    )
}

/// Whether the toast of the last action shows ([`toast`]): no other one does then.
pub(super) fn shows_toast(view: &View) -> bool {
    view.data.protected.shown_toast().is_some()
}

/// The toast of the last action: "Shell ouvert dans Terminal", "Drainage ouvert dans
/// Terminal", "Commande copiée", what a write did ("Cordonné : Node worker-1", "Job
/// backup-manual-tq6nvk créé depuis CronJob backup"…), or why an action did not run. A
/// delete or a write refused or answered with a toast (an unknown uid), and a plugin
/// folder refused ("Ajouter un dossier…"), also say what to do when the code has an
/// action line ("Ouvrez son détail, puis réessayez").
pub fn toast(view: &View) -> Element {
    let Some(toast) = view.data.protected.shown_toast() else {
        return rsx! {};
    };
    let catalog = view.catalog();
    let action = match toast {
        Toast::Reason { code, params }
            if names_object(*code)
                || matches!(
                    code,
                    Code::AuthPluginFolderInvalid
                        | Code::AuthPluginTooManyFolders
                        | Code::ProtectedInvalidTarget
                        | Code::ProtectedUidUnknown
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
        Toast::Release {
            text,
            name,
            revision,
            to,
        } => {
            let name = display_safe(name).into_owned();
            let (revision, to) = (revision.to_string(), to.to_string());
            let values = [
                ("name", name.as_str()),
                ("revision", revision.as_str()),
                ("to", to.as_str()),
            ];
            catalog.text_with(text, &values)
        }
        Toast::DeleteRequested { kind, name } => {
            let kind = display_safe(kind).into_owned();
            let name = display_safe(name).into_owned();
            catalog.text_with(keys::DELETE_REQUESTED, &[("kind", &kind), ("name", &name)])
        }
        Toast::EditApplied { kind, name } => {
            let kind = display_safe(kind).into_owned();
            let name = display_safe(name).into_owned();
            catalog.text_with(keys::EDIT_APPLIED, &[("kind", &kind), ("name", &name)])
        }
        Toast::Scaled {
            kind,
            name,
            replicas,
        } => {
            let kind = display_safe(kind).into_owned();
            let name = display_safe(name).into_owned();
            catalog.text_with(
                keys::SCALE_APPLIED,
                &[
                    ("kind", &kind),
                    ("name", &name),
                    ("replicas", &replicas.to_string()),
                ],
            )
        }
        Toast::Restarted { kind, name } => {
            let kind = display_safe(kind).into_owned();
            let name = display_safe(name).into_owned();
            catalog.text_with(keys::RESTART_APPLIED, &[("kind", &kind), ("name", &name)])
        }
        Toast::Cordoned {
            kind,
            name,
            unschedulable,
        } => {
            let kind = display_safe(kind).into_owned();
            let name = display_safe(name).into_owned();
            let key = if *unschedulable {
                keys::CORDON_APPLIED
            } else {
                keys::UNCORDON_APPLIED
            };
            catalog.text_with(key, &[("kind", &kind), ("name", &name)])
        }
        Toast::Suspended {
            kind,
            name,
            suspend,
        } => {
            let kind = display_safe(kind).into_owned();
            let name = display_safe(name).into_owned();
            let key = if *suspend {
                keys::SUSPEND_APPLIED
            } else {
                keys::RESUME_APPLIED
            };
            catalog.text_with(key, &[("kind", &kind), ("name", &name)])
        }
        Toast::Group {
            action,
            kind,
            count,
        } => {
            let word = crate::group::kind_word(catalog, &view.frame.kinds, kind, *count as usize);
            let replicas = match action {
                GroupAction::Scale { replicas } => replicas.to_string(),
                _ => String::new(),
            };
            catalog.text_with(
                toast_key(*action),
                &[
                    ("count", &catalog.count(u64::from(*count))),
                    ("kind", &word),
                    ("replicas", &replicas),
                ],
            )
        }
        Toast::Requested { text, kind, name } => {
            let kind = display_safe(kind).into_owned();
            let name = display_safe(name).into_owned();
            catalog.text_with(text, &[("kind", &kind), ("name", &name)])
        }
        Toast::Created { kind, name, count } if *count == 1 => {
            let kind = display_safe(kind).into_owned();
            let name = display_safe(name).into_owned();
            catalog.text_with(create_keys::DONE_ONE, &[("kind", &kind), ("name", &name)])
        }
        Toast::Created { count, .. } => {
            catalog.text_count(create_keys::DONE, u64::from(*count), &[])
        }
        Toast::TextCopied => catalog.text(keys::TOAST_COPIED),
        Toast::NamesCopied { count } => {
            let count = u64::try_from(*count).unwrap_or(u64::MAX);
            catalog.text_count(group_keys::NAMES_COPIED, count, &[])
        }
        Toast::CopyFailed => catalog.text(keys::TOAST_COPY_FAILED),
        Toast::Triggered { job, kind, name } => {
            let job = display_safe(job).into_owned();
            let kind = display_safe(kind).into_owned();
            let name = display_safe(name).into_owned();
            catalog.text_with(
                keys::TRIGGER_APPLIED,
                &[("job", &job), ("kind", &kind), ("name", &name)],
            )
        }
        Toast::DrainLaunched { terminal } => {
            let terminal = display_safe(terminal).into_owned();
            catalog.text_with(keys::DRAIN_LAUNCHED, &[("terminal", &terminal)])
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
        div { class: "toast on-slab", role: "status",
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
