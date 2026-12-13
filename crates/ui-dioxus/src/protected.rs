//! The protected actions in the UI, as plain data.
//!
//! Two actions ask for a confirmation: exec (`s`, like k9s) and delete ("Supprimer…",
//! ⌘⌫). The host decides everything (kd-api `protected`): the UI asks
//! ([`Command::RequestProtectedAction`]), shows the popup the host sends, and sends its
//! action button ([`Command::ConfirmProtectedAction`]). The values of a Secret are not
//! a protected action: "Afficher les valeurs" reads them with no popup
//! ([`crate::secret_values`]).
//!
//! The popup ([`ConfirmPopup`]) is safe from the keyboard: "Annuler" has the focus when
//! it opens, Enter only activates the button that has the focus (Enter right after ⌘⌫
//! cancels), Escape cancels, Tab and Shift+Tab move between its two buttons. Its action
//! button ignores every activation for [`CLICK_GUARD`] after the popup opened, and
//! after it was pressed once ([`press_action`]). A delete sent cannot be cancelled: its
//! popup stays, "Annuler" disabled, until the host answers.
//!
//! What lives where:
//! - [`ProtectedUi`] (in [`crate::state::UiState`]): what the UI owns: the exec waiting
//!   for the detail of its Pod, the container chooser, the confirmation popup (when it
//!   opened, its focused button, its action sent).
//! - [`ProtectedData`] (in [`crate::source::HostData`]): what the host said: the popup,
//!   the reasons an action is unavailable, the toast or banner of an exec or a delete.

#[cfg(any(test, feature = "fixtures"))]
pub mod fixture;

use std::time::Instant;

use kd_api::codes::param;
use kd_api::connection::{ConnectionState, LoginTerminalOutcome};
use kd_api::detail::{DetailSummary, DetailView};
use kd_api::protected::{ConfirmationRequest, ExecShellChoice, ProtectedAction};
use kd_api::{Code, Command, Event, ObjectKey, Params, UnixMillis};

use kd_catalog::Locale;

use crate::keys::{Effect, KeyInput, KeyName};
use crate::source::Frame;
use crate::state::{CLICK_GUARD, UiState};

/// How long a toast stays on screen.
pub const TOAST_MILLIS: i64 = 5_000;

/// The id of the command of the exec banner ("Copier la commande").
pub const EXEC_COMMAND_ID: &str = "kd-exec-command";

// ------------------------------------------------------------------ what the UI owns

/// What the UI owns about the protected actions.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProtectedUi {
    /// `s` was pressed on this Pod: the container chooser opens once its detail is
    /// there (the default container comes from the detail).
    pub exec_pending: Option<ObjectKey>,
    /// The container chooser of an exec.
    pub chooser: Option<ContainerChooser>,
    /// The confirmation popup.
    pub popup: ConfirmPopup,
}

/// A button of the confirmation popup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConfirmButton {
    /// "Annuler": it has the focus when the popup opens.
    Cancel,
    /// The action: "Supprimer" or "Ouvrir le shell".
    Action,
}

/// The confirmation popup of a request of the host.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ConfirmPopup {
    /// The request on screen (a new request starts a new popup).
    pub request: Option<u64>,
    /// When the popup opened (the first change after the host sent it). Until
    /// [`CLICK_GUARD`] after that, its action button ignores every activation; a popup
    /// not stamped yet counts as just opened.
    pub opened_at: Option<Instant>,
    /// The button that has the focus ("Annuler" when the popup opens); `None` when the
    /// focus left both. Enter activates this button only.
    pub focus: Option<ConfirmButton>,
    /// The action button was pressed: the confirmation was sent and the popup waits for
    /// the host; a second press sends nothing.
    pub sent: bool,
}

/// The container chooser of an exec: the containers of the Pod, the keyboard row on
/// the default one (the first that is not ready, from the detail).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerChooser {
    /// The Pod.
    pub pod: ObjectKey,
    /// Its containers, in the order of the detail.
    pub containers: Vec<String>,
    /// The keyboard row.
    pub cursor: usize,
}

impl ContainerChooser {
    /// The container of the keyboard row.
    pub fn selected(&self) -> Option<&str> {
        self.containers.get(self.cursor).map(String::as_str)
    }
}

// ------------------------------------------------------------------ what the host said

/// An action the host refused to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unavailable {
    /// The action.
    pub action: ProtectedAction,
    /// Why.
    pub code: Code,
    /// Its parameters.
    pub params: Params,
}

/// A short message after an action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Toast {
    /// "Shell ouvert dans Terminal".
    Launched {
        /// The terminal.
        terminal: String,
    },
    /// "Commande copiée : collez-la dans un terminal".
    Copied,
    /// Why an action did not run.
    Reason {
        /// The code.
        code: Code,
        /// Its parameters.
        params: Params,
    },
    /// "Suppression demandée : Pod api-0".
    DeleteRequested {
        /// The Kubernetes kind.
        kind: String,
        /// The name of the object.
        name: String,
    },
    /// "2 redirections de port de prod arrêtées": a context switch stopped the
    /// port-forwards of the previous context.
    ForwardsStopped {
        /// How many were running.
        count: usize,
        /// The previous context.
        context: String,
    },
}

/// The banner of an exec that did not open a terminal: what failed and the command to
/// run by hand. Also the banner of a failed delete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecBanner {
    /// Why.
    pub code: Code,
    /// Its parameters.
    pub params: Params,
    /// The command to copy, if there is one.
    pub command: Option<String>,
    /// No terminal opened and the command is not on the clipboard: the UI offers to
    /// copy it.
    pub manual: bool,
}

/// What the UI shows after an action: a toast for a while, or a banner until closed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtectedNotice {
    /// A toast; `shown_at` is set by the first wake-up after it arrived.
    Toast {
        /// The message.
        toast: Toast,
        /// When it was first shown.
        shown_at: Option<UnixMillis>,
    },
    /// A banner, until "Fermer".
    Banner(ExecBanner),
}

/// What the host said about the protected actions.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProtectedData {
    /// The popup to show.
    pub confirmation: Option<Box<ConfirmationRequest>>,
    /// The last action the host refused, shown disabled with its reason.
    pub unavailable: Option<Unavailable>,
    /// The toast or banner of the last action.
    pub notice: Option<ProtectedNotice>,
    /// The object whose delete the host accepted: its detail, if open, goes back to its
    /// list (taken by the next wake-up).
    pub deleted: Option<ObjectKey>,
}

impl ProtectedData {
    /// Folds one event of the host. Other events are ignored.
    pub fn apply(&mut self, event: Event) {
        match event {
            Event::ConfirmationRequired { request } => {
                self.confirmation = Some(request);
            }
            Event::ConfirmationRejected {
                request,
                code,
                params,
            } => self.rejected(request, code, params),
            Event::ActionUnavailable {
                action,
                code,
                params,
            } => self.refused(action, code, params),
            Event::ExecLaunched { pod, terminal, .. } => {
                self.close_dialog_of(&pod);
                self.toast(Toast::Launched { terminal });
            }
            Event::ExecCopied {
                pod,
                command,
                copied,
                code,
                ..
            } => {
                self.close_dialog_of(&pod);
                if copied {
                    self.toast(Toast::Copied);
                } else {
                    self.notice = Some(ProtectedNotice::Banner(ExecBanner {
                        code,
                        params: Params::new(),
                        command: Some(command),
                        manual: true,
                    }));
                }
            }
            Event::ExecUnavailable {
                pod, code, params, ..
            }
            | Event::ExecFailed {
                pod, code, params, ..
            } => {
                self.close_dialog_of(&pod);
                self.notice = Some(ProtectedNotice::Banner(exec_banner(code, params)));
            }
            Event::DeleteRequested { object, kind_name } => {
                self.close_dialog_of(&object);
                self.toast(Toast::DeleteRequested {
                    kind: kind_name,
                    name: object.name.clone(),
                });
                self.deleted = Some(object);
            }
            Event::DeleteFailed {
                object,
                code,
                params,
                ..
            } => {
                self.close_dialog_of(&object);
                if code == Code::DeleteNotFound {
                    // The object is gone either way.
                    self.toast(Toast::Reason { code, params });
                } else {
                    self.notice = Some(ProtectedNotice::Banner(exec_banner(code, params)));
                }
            }
            _ => {}
        }
    }

    /// The request is no longer pending (`protected.request_stale`): its popup closes
    /// with a toast.
    fn rejected(&mut self, request: u64, code: Code, params: Params) {
        let current = self
            .confirmation
            .as_ref()
            .is_some_and(|pending| pending.request == request);
        if !current {
            return;
        }
        self.confirmation = None;
        self.toast(Toast::Reason { code, params });
    }

    /// The host refused to start `action`: it is shown disabled with the reason. An
    /// unknown uid is only a toast: the detail's GET brings it, and the next try works.
    fn refused(&mut self, action: ProtectedAction, code: Code, params: Params) {
        if self
            .confirmation
            .as_ref()
            .is_some_and(|pending| pending.action == action)
        {
            self.confirmation = None;
        }
        if code == Code::ExecKubectlNotFound {
            self.notice = Some(ProtectedNotice::Banner(exec_banner(code, params.clone())));
        } else {
            self.toast(Toast::Reason {
                code,
                params: params.clone(),
            });
        }
        if code == Code::DeleteUidUnknown {
            return;
        }
        self.unavailable = Some(Unavailable {
            action,
            code,
            params,
        });
    }

    /// Closes the popup once its action answered.
    fn close_dialog_of(&mut self, object: &ObjectKey) {
        if self
            .confirmation
            .as_ref()
            .is_some_and(|pending| &pending.object == object)
        {
            self.confirmation = None;
        }
    }

    fn toast(&mut self, toast: Toast) {
        self.notice = Some(ProtectedNotice::Toast {
            toast,
            shown_at: None,
        });
    }

    /// Shows `code` as a toast (an action the UI knows is unavailable, such as `s`
    /// while the identity is not confirmed).
    pub fn show_reason(&mut self, code: Code, params: Params) {
        self.toast(Toast::Reason { code, params });
    }

    /// "Lancer dans un terminal" opened no terminal: exactly what an exec shows. The
    /// command copied is the toast "Commande copiée : collez-la dans un terminal"; not
    /// copied, or a script that could not be written, is the exec banner (rule L6,
    /// priority 1) until "Fermer". A terminal that opened is the note next to the
    /// button ([`crate::source::HostData::login_opened`]), not here.
    pub fn login_not_opened(&mut self, outcome: LoginTerminalOutcome) {
        match outcome {
            LoginTerminalOutcome::Launched { .. } => {}
            LoginTerminalOutcome::Copied { copied: true, .. } => self.toast(Toast::Copied),
            LoginTerminalOutcome::Copied { command, code, .. } => {
                self.notice = Some(ProtectedNotice::Banner(ExecBanner {
                    code,
                    params: Params::new(),
                    command: Some(command),
                    manual: true,
                }));
            }
            LoginTerminalOutcome::Failed { code, params } => {
                self.notice = Some(ProtectedNotice::Banner(exec_banner(code, params)));
            }
        }
    }

    /// The host refused a port-forward request: kubectl missing is a banner with what
    /// to do (as for an exec), any other reason a toast.
    pub fn forward_unavailable(&mut self, code: Code, params: Params) {
        if code == Code::PortForwardKubectlNotFound {
            self.notice = Some(ProtectedNotice::Banner(ExecBanner {
                code,
                params,
                command: None,
                manual: false,
            }));
        } else {
            self.toast(Toast::Reason { code, params });
        }
    }

    /// A context switch stopped `count` running port-forwards of `context`.
    pub fn forwards_stopped(&mut self, count: usize, context: String) {
        self.toast(Toast::ForwardsStopped { count, context });
    }

    /// Time goes by: a toast gets its first time, then goes after [`TOAST_MILLIS`].
    pub fn tick(&mut self, now: UnixMillis) {
        if let Some(ProtectedNotice::Toast { shown_at, .. }) = self.notice.as_mut() {
            match shown_at {
                None => *shown_at = Some(now),
                Some(at) if now - *at >= TOAST_MILLIS => self.notice = None,
                Some(_) => {}
            }
        }
    }
}

/// The banner of an exec or delete failure: the command of `exec.kubectl_not_found`,
/// or the `kubectl auth can-i delete` command of a refused delete, is in its parameters.
fn exec_banner(code: Code, params: Params) -> ExecBanner {
    let command = params.get(param::COMMAND).cloned();
    ExecBanner {
        code,
        params,
        command,
        manual: false,
    }
}

// ------------------------------------------------------------------ rules

/// Which action that needs the cluster.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionKind {
    /// Exec (`s`, "Terminal", "Shell").
    Exec,
    /// "Supprimer…" (⌘⌫).
    Delete,
    /// "Redirection de port…" (`⇧F`).
    PortForward,
}

/// Why an action is disabled before the host is even asked: an identity not confirmed,
/// and for a delete or a port-forward no connection. `None`: enabled.
pub fn block_reason(frame: &Frame, kind: ActionKind) -> Option<(Code, Params)> {
    let connection = &frame.status.connection;
    if !connection.identity.is_confirmed() {
        return Some((Code::ProtectedIdentityUnconfirmed, Params::new()));
    }
    if matches!(kind, ActionKind::Delete | ActionKind::PortForward)
        && connection.state != ConnectionState::Connected
    {
        let context = frame.context_name().unwrap_or_default().to_string();
        let params = Params::from([(param::CONTEXT.to_string(), context)]);
        return Some((Code::ProtectedOffline, params));
    }
    None
}

/// Why an exec into `pod` is disabled: [`block_reason`], or the host refused one.
pub fn exec_block(frame: &Frame, data: &ProtectedData, pod: &ObjectKey) -> Option<(Code, Params)> {
    if let Some(reason) = block_reason(frame, ActionKind::Exec) {
        return Some(reason);
    }
    let unavailable = data.unavailable.as_ref()?;
    match &unavailable.action {
        ProtectedAction::Exec { pod: refused, .. } if refused == pod => {
            Some((unavailable.code, unavailable.params.clone()))
        }
        _ => None,
    }
}

/// Why the delete of `object` is disabled: [`block_reason`], or the host refused it.
pub fn delete_block(
    frame: &Frame,
    data: &ProtectedData,
    object: &ObjectKey,
) -> Option<(Code, Params)> {
    if let Some(reason) = block_reason(frame, ActionKind::Delete) {
        return Some(reason);
    }
    let unavailable = data.unavailable.as_ref()?;
    match &unavailable.action {
        ProtectedAction::Delete { object: refused } if refused == object => {
            Some((unavailable.code, unavailable.params.clone()))
        }
        _ => None,
    }
}

/// Drops a refusal about an object the detail no longer shows.
pub fn forget_on_navigation(ui: &UiState, data: &mut ProtectedData) {
    let open = ui.detail.as_ref().map(|detail| &detail.key);
    if data
        .unavailable
        .as_ref()
        .is_some_and(|unavailable| Some(unavailable.action.object()) != open)
    {
        data.unavailable = None;
    }
}

/// Whether a delete was confirmed and waits for the host: it cannot be cancelled any
/// more ("Annuler" disabled, Escape held).
pub fn delete_in_flight(ui: &ProtectedUi, data: &ProtectedData) -> bool {
    data.confirmation.as_ref().is_some_and(|pending| {
        matches!(pending.action, ProtectedAction::Delete { .. })
            && ui.popup.sent
            && ui.popup.request == Some(pending.request)
    })
}

/// What "Annuler", Escape or Enter on "Annuler" sends while a popup is open: the
/// cancel. Nothing for a delete already sent: it cannot be cancelled, the popup waits
/// for the host.
pub fn cancel_commands(ui: &ProtectedUi, data: &ProtectedData) -> Vec<Command> {
    if data.confirmation.is_none() || delete_in_flight(ui, data) {
        return Vec::new();
    }
    vec![Command::CancelProtectedAction]
}

/// Keeps the popup state with the request of the host: a new request opens a new
/// popup at `now`, "Annuler" focused, nothing sent; no request closes it.
pub fn reconcile_popup(ui: &mut ProtectedUi, data: &ProtectedData, now: Instant) {
    let request = data.confirmation.as_ref().map(|pending| pending.request);
    if ui.popup.request == request {
        return;
    }
    ui.popup = match request {
        Some(_) => ConfirmPopup {
            request,
            opened_at: Some(now),
            focus: Some(ConfirmButton::Cancel),
            sent: false,
        },
        None => ConfirmPopup::default(),
    };
}

/// When the guard of the action button of the popup ends, while it runs: the popup of
/// the pending request opened less than [`CLICK_GUARD`] ago. A popup not stamped yet
/// ([`reconcile_popup`]) has no end yet: [`action_guarded`] holds it.
pub fn popup_guard_end(ui: &UiState, data: &ProtectedData) -> Option<Instant> {
    let pending = data.confirmation.as_ref()?;
    let popup = &ui.protected.popup;
    if popup.request != Some(pending.request) {
        return None;
    }
    let end = popup.opened_at?.checked_add(CLICK_GUARD)?;
    (ui.clock.now() < end).then_some(end)
}

/// Whether the action button of the popup ignores activations now: its guard runs, or
/// the popup is not stamped yet (it just arrived).
pub fn action_guarded(ui: &UiState, data: &ProtectedData) -> bool {
    let Some(pending) = data.confirmation.as_ref() else {
        return false;
    };
    let popup = &ui.protected.popup;
    popup.request != Some(pending.request)
        || popup.opened_at.is_none()
        || popup_guard_end(ui, data).is_some()
}

/// The action button of the popup pressed (a click, or Enter or Space while it has the
/// focus): the confirmation to send, marked sent. The button is then disabled and has
/// the focus no more: Enter activates nothing. `None` while its guard runs, once it was
/// sent (no double send), or without a popup.
pub fn press_action(ui: &mut UiState, data: &ProtectedData) -> Option<Command> {
    let pending = data.confirmation.as_ref()?;
    if action_guarded(ui, data) || ui.protected.popup.sent {
        return None;
    }
    ui.protected.popup.sent = true;
    ui.protected.popup.focus = None;
    Some(Command::ConfirmProtectedAction {
        request: pending.request,
    })
}

/// The container chooser of the Pod of `detail`: its containers, the keyboard row on
/// the default container. `None` for another kind or a Pod without container.
pub fn chooser_for(detail: &DetailView) -> Option<ContainerChooser> {
    let DetailSummary::Pod(pod) = &detail.summary else {
        return None;
    };
    let containers: Vec<String> = pod
        .containers
        .iter()
        .map(|container| container.name.clone())
        .collect();
    if containers.is_empty() {
        return None;
    }
    let cursor = pod
        .default_container
        .as_ref()
        .and_then(|name| containers.iter().position(|candidate| candidate == name))
        .unwrap_or(0);
    Some(ContainerChooser {
        pod: detail.key.clone(),
        containers,
        cursor,
    })
}

/// Opens the container chooser of the exec waiting for its detail, once the detail is
/// there. An exec waiting for a detail that is no longer open is dropped.
pub fn open_pending_exec(ui: &mut UiState, detail: Option<&DetailView>) {
    let Some(pod) = ui.protected.exec_pending.clone() else {
        return;
    };
    let open = ui.detail.as_ref().map(|state| &state.key);
    if open != Some(&pod) {
        ui.protected.exec_pending = None;
        return;
    }
    let Some(detail) = detail.filter(|detail| detail.key == pod) else {
        return;
    };
    ui.protected.exec_pending = None;
    ui.protected.chooser = chooser_for(detail);
}

/// The request of an exec into the container of the chooser. The script it opens prints
/// its lines in `language`, the language the UI shows.
pub fn exec_request(chooser: &ContainerChooser, language: Locale) -> Option<Command> {
    let container = chooser.selected()?.to_string();
    Some(Command::RequestProtectedAction {
        action: ProtectedAction::Exec {
            pod: chooser.pod.clone(),
            container,
            shell: ExecShellChoice::Settings,
            language: language.code().to_string(),
        },
    })
}

/// The request of "Supprimer…" of `object`: the host answers with its confirmation popup
/// or why it cannot run. Nothing is deleted before "Supprimer" of that popup.
pub fn delete_request(object: &ObjectKey) -> Command {
    Command::RequestProtectedAction {
        action: ProtectedAction::Delete {
            object: object.clone(),
        },
    }
}

/// "Shell" or "Terminal" clicked: starts an exec into `pod`
/// ([`crate::keys::start_exec`]), unless a click guard runs: the click is the second
/// half of the double click that opened the detail, or the chain drawer.
pub fn exec_click(ui: &mut UiState, pod: ObjectKey) -> Vec<Effect> {
    if ui.detail_click_guarded() || ui.drawer_click_origin().is_some() {
        return Vec::new();
    }
    let table = ui.active_table();
    crate::keys::start_exec(ui, table, pod)
}

// ------------------------------------------------------------------ dialogs and keys

/// The dialog of a protected action on screen.
#[derive(Debug, Clone, PartialEq)]
pub enum ProtectedModal {
    /// The container chooser of an exec.
    Chooser(ContainerChooser),
    /// The confirmation popup of the host.
    Confirm(Box<ConfirmationRequest>),
}

/// The protected dialog to show: the confirmation popup comes over the chooser.
pub fn modal(ui: &UiState, data: &ProtectedData) -> Option<ProtectedModal> {
    if let Some(request) = &data.confirmation {
        return Some(ProtectedModal::Confirm(request.clone()));
    }
    ui.protected.chooser.clone().map(ProtectedModal::Chooser)
}

/// What a key does while a protected dialog is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtectedKey {
    /// Escape, "Annuler", or Enter while "Annuler" has the focus: close without running
    /// anything.
    Cancel,
    /// Enter while the action button of the popup has the focus: press it
    /// ([`press_action`]: nothing while its guard runs or once it was sent).
    Press,
    /// Tab or Shift+Tab in the popup: the focus goes to this button (it stays in the
    /// popup).
    Focus(ConfirmButton),
    /// Enter in the chooser: ask for the exec into the selected container.
    Choose,
    /// j/k or the arrows in the chooser.
    Move(isize),
    /// The key is the dialog's (prevent the window shortcut and the default action).
    Hold,
    /// The key keeps its default action (Space on a focused button, Tab in the chooser).
    Pass,
}

/// The key `input` while `modal` is open; `focus` is the button of the popup that has
/// the focus ([`ConfirmPopup::focus`]).
///
/// In the popup, Enter activates only the focused button and nothing when the focus
/// left both; Tab and Shift+Tab go from one button to the other; Space keeps its
/// default action (a click on the focused button); every other key is held. A key held
/// down never acts: its auto-repeats are held (Escape still cancels), so an Enter kept
/// down on the action button through the click guard confirms nothing.
pub fn modal_key(
    modal: &ProtectedModal,
    focus: Option<ConfirmButton>,
    input: &KeyInput,
) -> ProtectedKey {
    let key = &input.key;
    match (modal, key) {
        (_, KeyName::Escape) => ProtectedKey::Cancel,
        (ProtectedModal::Confirm(_), _) if input.repeat => ProtectedKey::Hold,
        (ProtectedModal::Confirm(_), KeyName::Enter) => match focus {
            Some(ConfirmButton::Cancel) => ProtectedKey::Cancel,
            Some(ConfirmButton::Action) => ProtectedKey::Press,
            None => ProtectedKey::Hold,
        },
        (ProtectedModal::Confirm(_), KeyName::Tab) => ProtectedKey::Focus(match focus {
            Some(ConfirmButton::Cancel) => ConfirmButton::Action,
            Some(ConfirmButton::Action) => ConfirmButton::Cancel,
            None if input.shift => ConfirmButton::Action,
            None => ConfirmButton::Cancel,
        }),
        (ProtectedModal::Confirm(_), KeyName::Char(text)) if text == " " => ProtectedKey::Pass,
        (ProtectedModal::Confirm(_), _) => ProtectedKey::Hold,
        (ProtectedModal::Chooser(_), KeyName::Enter) => ProtectedKey::Choose,
        (ProtectedModal::Chooser(_), KeyName::ArrowDown) => ProtectedKey::Move(1),
        (ProtectedModal::Chooser(_), KeyName::ArrowUp) => ProtectedKey::Move(-1),
        (ProtectedModal::Chooser(_), KeyName::Char(text)) if text == "j" => ProtectedKey::Move(1),
        (ProtectedModal::Chooser(_), KeyName::Char(text)) if text == "k" => ProtectedKey::Move(-1),
        (ProtectedModal::Chooser(_), KeyName::Tab) => ProtectedKey::Pass,
        (ProtectedModal::Chooser(_), _) => ProtectedKey::Hold,
    }
}

/// Moves the keyboard row of the chooser, staying at both ends.
pub fn move_chooser(ui: &mut ProtectedUi, step: isize) {
    if let Some(chooser) = ui.chooser.as_mut() {
        let last = chooser.containers.len().saturating_sub(1);
        chooser.cursor = chooser.cursor.saturating_add_signed(step).min(last);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stale_request_closes_the_popup_with_a_toast() {
        let mut data = ProtectedData::default();
        data.apply(Event::ConfirmationRequired {
            request: Box::new(fixture::exec_confirmation(3)),
        });
        data.apply(Event::ConfirmationRejected {
            request: 3,
            code: Code::ProtectedRequestStale,
            params: Params::new(),
        });
        assert!(data.confirmation.is_none());
        assert!(matches!(
            data.notice,
            Some(ProtectedNotice::Toast {
                toast: Toast::Reason {
                    code: Code::ProtectedRequestStale,
                    ..
                },
                ..
            })
        ));
        data.tick(1_000);
        data.tick(1_000 + TOAST_MILLIS - 1);
        assert!(data.notice.is_some());
        data.tick(1_000 + TOAST_MILLIS);
        assert!(data.notice.is_none());
    }

    #[test]
    fn exec_answers_become_a_toast_or_a_banner() {
        let pod = fixture::exec_pod();
        let mut data = ProtectedData::default();
        data.apply(Event::ExecLaunched {
            pod: pod.clone(),
            container: "app".to_string(),
            terminal: "Terminal".to_string(),
        });
        assert!(matches!(
            data.notice,
            Some(ProtectedNotice::Toast {
                toast: Toast::Launched { .. },
                ..
            })
        ));
        data.apply(Event::ExecCopied {
            pod: pod.clone(),
            container: "app".to_string(),
            command: "kubectl exec".to_string(),
            copied: false,
            code: Code::ExecTerminalNotFound,
        });
        let Some(ProtectedNotice::Banner(banner)) = &data.notice else {
            panic!("a banner: {:?}", data.notice);
        };
        assert!(banner.manual);
        assert_eq!(banner.command.as_deref(), Some("kubectl exec"));
    }

    #[test]
    fn navigation_drops_a_refusal_about_another_object() {
        let pod = fixture::exec_pod();
        let mut ui = crate::fixture::detail_ui(pod.clone(), kd_api::detail::DetailTab::Overview);
        let mut data = ProtectedData {
            unavailable: Some(Unavailable {
                action: ProtectedAction::Delete {
                    object: pod.clone(),
                },
                code: Code::ProtectedOffline,
                params: Params::new(),
            }),
            ..ProtectedData::default()
        };
        forget_on_navigation(&ui, &mut data);
        assert!(data.unavailable.is_some(), "its object is open");
        ui.detail = None;
        forget_on_navigation(&ui, &mut data);
        assert!(data.unavailable.is_none());
    }

    #[test]
    fn the_chooser_starts_on_the_default_container() {
        let detail = crate::fixture::pod_detail();
        let chooser = chooser_for(&detail).expect("a Pod has containers");
        assert_eq!(chooser.containers, ["migrate", "envoy", "app"]);
        assert_eq!(chooser.selected(), Some("app"));
        let mut ui = ProtectedUi {
            chooser: Some(chooser),
            ..ProtectedUi::default()
        };
        move_chooser(&mut ui, 1);
        assert_eq!(ui.chooser.as_ref().map(|chooser| chooser.cursor), Some(2));
        move_chooser(&mut ui, -5);
        assert_eq!(ui.chooser.as_ref().map(|chooser| chooser.cursor), Some(0));
    }
}
