//! The protected actions in the UI, as plain data.
//!
//! Three actions ask for a confirmation: "Révéler la clé X" of a Secret, exec (`s`, like
//! k9s) and delete ("Supprimer…", ⌘⌫: the name to type is the object's). The host
//! decides everything (kd-api `protected`): the UI asks
//! ([`Command::RequestProtectedAction`]), shows the dialog the host sends, sends the
//! text typed ([`Command::ConfirmProtectedAction`]) and shows the host's verdict. The UI
//! never compares the typed text with the expected name. A delete sent cannot be
//! cancelled: its dialog stays, "Annuler" disabled, until the host answers.
//!
//! What lives where:
//! - [`ProtectedUi`] (in [`crate::state::UiState`]): what the UI owns: the exec waiting
//!   for the detail of its Pod, the container chooser, the text of the confirmation
//!   field, the "Copié" note.
//! - [`ProtectedData`] (in [`crate::source::HostData`]): what the host said: the dialog,
//!   the verdict, the revealed value of one key (its lifetime only), the reasons an
//!   action is unavailable, the toast or banner of an exec.
//!
//! The revealed value ([`RevealedValue`]) is held in [`RevealState::Shown`] only, and
//! dropped (wiped once its last clone goes) when it is masked: after 30 s, on "Masquer",
//! when the window loses its focus (a reveal still on its way is dropped too, and a
//! value arriving while the window has no focus is masked before it is drawn:
//! [`window_focus_changed`], [`mask_while_blurred`]), and on any navigation ([`mask_on_navigation`]:
//! another tab, the detail closed or another object opened, another screen, another
//! context). Its `Debug` and JSON forms never hold it. It is never put in a `title`
//! attribute, a tooltip, the chain or a log.

#[cfg(any(test, feature = "fixtures"))]
pub mod fixture;

use kd_api::codes::param;
use kd_api::connection::{ConnectionState, LoginTerminalOutcome};
use kd_api::detail::{DetailSummary, DetailTab, DetailView};
use kd_api::protected::{
    ConfirmationRequest, ExecShellChoice, HideReason, ProtectedAction, RevealedValue,
};
use kd_api::{Code, Command, Event, ObjectKey, Params, UnixMillis};

use kd_catalog::Locale;

use crate::keys::{Effect, KeyName};
use crate::source::Frame;
use crate::state::UiState;

/// How long a toast stays on screen.
pub const TOAST_MILLIS: i64 = 5_000;

/// The id of the element that holds the revealed value ("Copier" outside macOS copies
/// it, so the value never goes into a script).
pub const REVEAL_VALUE_ID: &str = "kd-reveal-value";

/// The id of the command of the exec banner ("Copier la commande").
pub const EXEC_COMMAND_ID: &str = "kd-exec-command";

/// The id of the `kubectl auth can-i` command of a refused reveal.
pub const REVEAL_COMMAND_ID: &str = "kd-reveal-command";

// ------------------------------------------------------------------ what the UI owns

/// What the UI owns about the protected actions.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProtectedUi {
    /// `s` was pressed on this Pod: the container chooser opens once its detail is
    /// there (the default container comes from the detail).
    pub exec_pending: Option<ObjectKey>,
    /// The container chooser of an exec.
    pub chooser: Option<ContainerChooser>,
    /// The field of the confirmation dialog.
    pub field: ConfirmField,
    /// The revealed value was copied ("Copié · …" next to its buttons).
    pub copied: Option<CopyNote>,
    /// The window lost its focus: a value that arrives now is masked at once.
    pub window_blurred: bool,
}

/// The text field of the confirmation dialog.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ConfirmField {
    /// The request the text belongs to (a new request starts an empty field).
    pub request: Option<u64>,
    /// The text typed (never pasted).
    pub typed: String,
    /// The text was sent: the dialog waits for the host's verdict.
    pub sent: bool,
    /// A paste or a drop was refused: the dialog says so.
    pub paste_refused: bool,
    /// Bumped when the field must be drawn again from [`ConfirmField::typed`] (a
    /// refused paste already changed the text in the webview).
    pub revision: u32,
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

/// The revealed value of a key was copied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyNote {
    /// The Secret.
    pub secret: ObjectKey,
    /// The key.
    pub key: String,
    /// The clipboard is cleared after 30 s (macOS); otherwise the note says to clear
    /// it by hand.
    pub clears: bool,
}

// ------------------------------------------------------------------ what the host said

/// The answer of the host to the text typed, while the dialog stays open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    /// The request.
    pub request: u64,
    /// `protected.name_mismatch`.
    pub code: Code,
    /// Its parameters (`expected`).
    pub params: Params,
}

/// The reveal of one key of the open Secret.
#[derive(Debug, Clone, PartialEq)]
pub struct RevealView {
    /// The Secret.
    pub secret: ObjectKey,
    /// The key.
    pub key: String,
    /// Where it stands.
    pub state: RevealState,
}

/// Where a reveal stands.
#[derive(Debug, Clone, PartialEq)]
pub enum RevealState {
    /// The value is shown until `expires_at` at the latest.
    Shown {
        /// The value (its `Debug` form hides it).
        value: RevealedValue,
        /// When it must be masked.
        expires_at: UnixMillis,
    },
    /// The value was masked (the value is dropped).
    Hidden {
        /// Why.
        reason: HideReason,
    },
    /// The key could not be read.
    Failed {
        /// Why (`reveal.forbidden`, `reveal.key_absent`, …).
        code: Code,
        /// Its parameters (never a value).
        params: Params,
    },
}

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
    /// The dialog to show.
    pub confirmation: Option<Box<ConfirmationRequest>>,
    /// The verdict on the text typed.
    pub verdict: Option<Verdict>,
    /// The reveal of the open Secret.
    pub reveal: Option<RevealView>,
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
                self.verdict = None;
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
            Event::KeyRevealed {
                secret,
                key,
                value,
                expires_at,
            } => {
                if !self.awaits_reveal(&secret, &key) {
                    // Nobody waits for it any more (cancelled, or dropped when the window
                    // lost its focus): it is never shown.
                    return;
                }
                self.close_dialog_of(&secret);
                self.reveal = Some(RevealView {
                    secret,
                    key,
                    state: RevealState::Shown { value, expires_at },
                });
            }
            Event::RevealFailed {
                secret,
                key,
                code,
                params,
            } => {
                self.close_dialog_of(&secret);
                self.reveal = Some(RevealView {
                    secret,
                    key,
                    state: RevealState::Failed { code, params },
                });
            }
            Event::RevealHidden {
                secret,
                key,
                reason,
            } => self.hidden(&secret, &key, reason),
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

    /// The host refused the text typed, or the request is no longer pending.
    fn rejected(&mut self, request: u64, code: Code, params: Params) {
        let current = self
            .confirmation
            .as_ref()
            .is_some_and(|pending| pending.request == request);
        if !current {
            return;
        }
        if code == Code::ProtectedNameMismatch {
            // The dialog stays open with the verdict.
            self.verdict = Some(Verdict {
                request,
                code,
                params,
            });
            return;
        }
        self.confirmation = None;
        self.verdict = None;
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
            self.verdict = None;
        }
        if matches!(
            action,
            ProtectedAction::Exec { .. } | ProtectedAction::Delete { .. }
        ) {
            if code == Code::ExecKubectlNotFound {
                self.notice = Some(ProtectedNotice::Banner(exec_banner(code, params.clone())));
            } else {
                self.toast(Toast::Reason {
                    code,
                    params: params.clone(),
                });
            }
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

    /// The host masked a value: it is dropped.
    fn hidden(&mut self, secret: &ObjectKey, key: &str, reason: HideReason) {
        if let Some(reveal) = self.reveal.as_mut()
            && &reveal.secret == secret
            && reveal.key == key
            && matches!(reveal.state, RevealState::Shown { .. })
        {
            reveal.state = RevealState::Hidden { reason };
        }
    }

    /// Whether the dialog of the reveal of `key` of `secret` is open (it waits for the
    /// value).
    fn awaits_reveal(&self, secret: &ObjectKey, key: &str) -> bool {
        self.confirmation.as_ref().is_some_and(|pending| {
            matches!(
                &pending.action,
                ProtectedAction::RevealKey { secret: asked, key: asked_key }
                    if asked == secret && asked_key == key
            )
        })
    }

    /// Closes the dialog once its action answered (the host accepted the text).
    fn close_dialog_of(&mut self, object: &ObjectKey) {
        if self
            .confirmation
            .as_ref()
            .is_some_and(|pending| &pending.object == object)
        {
            self.confirmation = None;
            self.verdict = None;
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

    /// The value shown, if any: the Secret, the key and the value.
    pub fn shown(&self) -> Option<(&ObjectKey, &str, &RevealedValue, UnixMillis)> {
        let reveal = self.reveal.as_ref()?;
        match &reveal.state {
            RevealState::Shown { value, expires_at } => {
                Some((&reveal.secret, reveal.key.as_str(), value, *expires_at))
            }
            _ => None,
        }
    }

    /// Masks the value shown (the value is dropped); returns whether one was shown.
    pub fn hide(&mut self, reason: HideReason) -> bool {
        match self.reveal.as_mut() {
            Some(reveal) if matches!(reveal.state, RevealState::Shown { .. }) => {
                reveal.state = RevealState::Hidden { reason };
                true
            }
            _ => false,
        }
    }

    /// Time goes by: a value past its time is masked (the host masks it too), a toast
    /// gets its first time, then goes after [`TOAST_MILLIS`].
    pub fn tick(&mut self, now: UnixMillis) {
        if let Some((_, _, _, expires_at)) = self.shown()
            && now >= expires_at
        {
            self.hide(HideReason::Expired);
        }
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

/// Which protected action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionKind {
    /// "Révéler…".
    Reveal,
    /// Exec (`s`, "Terminal", "Shell").
    Exec,
    /// "Supprimer…" (⌘⌫).
    Delete,
    /// "Redirection de port…" (`⇧F`).
    PortForward,
}

/// Why an action is disabled before the host is even asked: an identity not confirmed,
/// and for a reveal, a delete or a port-forward no connection. `None`: enabled.
pub fn block_reason(frame: &Frame, kind: ActionKind) -> Option<(Code, Params)> {
    let connection = &frame.status.connection;
    if !connection.identity.is_confirmed() {
        return Some((Code::ProtectedIdentityUnconfirmed, Params::new()));
    }
    if matches!(
        kind,
        ActionKind::Reveal | ActionKind::Delete | ActionKind::PortForward
    ) && connection.state != ConnectionState::Connected
    {
        let context = frame.context_name().unwrap_or_default().to_string();
        let params = Params::from([(param::CONTEXT.to_string(), context)]);
        return Some((Code::ProtectedOffline, params));
    }
    None
}

/// Why the reveal of `key` of `secret` is disabled: [`block_reason`], or the host
/// refused it.
pub fn reveal_block(
    frame: &Frame,
    data: &ProtectedData,
    secret: &ObjectKey,
    key: &str,
) -> Option<(Code, Params)> {
    if let Some(reason) = block_reason(frame, ActionKind::Reveal) {
        return Some(reason);
    }
    let unavailable = data.unavailable.as_ref()?;
    match &unavailable.action {
        ProtectedAction::RevealKey {
            secret: refused,
            key: refused_key,
        } if refused == secret && refused_key == key => {
            Some((unavailable.code, unavailable.params.clone()))
        }
        _ => None,
    }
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

/// Whether a revealed value of `secret` may stay on screen: its detail is open on the
/// Overview tab (the key list).
pub fn reveal_visible(ui: &UiState, secret: &ObjectKey) -> bool {
    ui.detail
        .as_ref()
        .is_some_and(|detail| &detail.key == secret && detail.tab == DetailTab::Overview)
}

/// Drops what belongs to a view the UI no longer shows: the revealed value (any
/// navigation masks it), the reveal failure or masked note of another Secret, a refusal
/// about another object, the "Copié" note. Returns whether a value was shown: the host
/// must then be told ([`Command::HideRevealed`], which also forgets a reveal in flight).
pub fn mask_on_navigation(ui: &mut UiState, data: &mut ProtectedData) -> bool {
    let mut tell_host = false;
    if let Some(reveal) = &data.reveal
        && !reveal_visible(ui, &reveal.secret)
    {
        tell_host = matches!(reveal.state, RevealState::Shown { .. });
        data.reveal = None;
    }
    let open = ui.detail.as_ref().map(|detail| &detail.key);
    if data
        .unavailable
        .as_ref()
        .is_some_and(|unavailable| Some(unavailable.action.object()) != open)
    {
        data.unavailable = None;
    }
    if ui
        .protected
        .copied
        .as_ref()
        .is_some_and(|note| !reveal_visible(ui, &note.secret))
    {
        ui.protected.copied = None;
    }
    tell_host
}

/// The reveal confirmed and on its way (its dialog waits for the value): the Secret and
/// the key.
pub fn reveal_in_flight<'a>(
    ui: &ProtectedUi,
    data: &'a ProtectedData,
) -> Option<(&'a ObjectKey, &'a str)> {
    let pending = data.confirmation.as_ref()?;
    let sent = ui.field.sent && ui.field.request == Some(pending.request);
    match &pending.action {
        ProtectedAction::RevealKey { secret, key } if sent => Some((secret, key.as_str())),
        _ => None,
    }
}

/// Whether a delete was confirmed and waits for the host: it cannot be cancelled any
/// more ("Annuler" disabled, Escape held).
pub fn delete_in_flight(ui: &ProtectedUi, data: &ProtectedData) -> bool {
    data.confirmation.as_ref().is_some_and(|pending| {
        matches!(pending.action, ProtectedAction::Delete { .. })
            && ui.field.sent
            && ui.field.request == Some(pending.request)
    })
}

/// What "Annuler" or Escape sends while a confirmation is open: the cancel, and for a
/// reveal already confirmed the hide (it forgets the read in flight). Nothing for a
/// delete already sent: it cannot be cancelled, the dialog waits for the host.
pub fn cancel_commands(ui: &ProtectedUi, data: &ProtectedData) -> Vec<Command> {
    let Some(request) = &data.confirmation else {
        return Vec::new();
    };
    if delete_in_flight(ui, data) {
        return Vec::new();
    }
    let mut commands = vec![Command::CancelProtectedAction];
    if ui.field.sent && matches!(request.action, ProtectedAction::RevealKey { .. }) {
        commands.push(Command::HideRevealed);
    }
    commands
}

/// The window gained (`focused`) or lost its focus. Losing it masks the value shown
/// and drops a reveal on its way: its dialog closes and the key says the value was
/// masked. Returns whether the host must be told ([`Command::HideRevealed`],
/// which also cancels the read in flight).
pub fn window_focus_changed(focused: bool, ui: &mut UiState, data: &mut ProtectedData) -> bool {
    ui.protected.window_blurred = !focused;
    if focused {
        return false;
    }
    let mut tell_host = data.hide(HideReason::Asked);
    let in_flight = reveal_in_flight(&ui.protected, data)
        .map(|(secret, key)| (secret.clone(), key.to_string()));
    if let Some((secret, key)) = in_flight {
        data.confirmation = None;
        data.verdict = None;
        data.reveal = Some(RevealView {
            secret,
            key,
            state: RevealState::Hidden {
                reason: HideReason::Asked,
            },
        });
        ui.protected.field.sent = false;
        tell_host = true;
    }
    tell_host
}

/// A value that arrived while the window has no focus is masked at once, before it is
/// drawn. Returns whether the host must be told ([`Command::HideRevealed`]).
pub fn mask_while_blurred(ui: &UiState, data: &mut ProtectedData) -> bool {
    ui.protected.window_blurred && data.hide(HideReason::Asked)
}

/// Keeps the confirmation field with its dialog: a new request starts an empty field,
/// a verdict ends the wait.
pub fn reconcile_field(ui: &mut ProtectedUi, data: &ProtectedData) {
    let request = data.confirmation.as_ref().map(|pending| pending.request);
    if ui.field.request != request {
        ui.field = ConfirmField {
            request,
            revision: ui.field.revision.wrapping_add(1),
            ..ConfirmField::default()
        };
        return;
    }
    if ui.field.sent
        && data
            .verdict
            .as_ref()
            .is_some_and(|verdict| Some(verdict.request) == request)
    {
        ui.field.sent = false;
    }
}

/// Whether the field takes `new` after `old`: one character typed (anywhere), or any
/// text removed, or a selection replaced by one character. More than one character at
/// once is a paste (or a drop): refused, the field must be typed.
pub fn accepts_typed(old: &str, new: &str) -> bool {
    let old: Vec<char> = old.chars().collect();
    let new: Vec<char> = new.chars().collect();
    let prefix = old
        .iter()
        .zip(&new)
        .take_while(|(left, right)| left == right)
        .count();
    let room = old.len().min(new.len()) - prefix;
    let suffix = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(room)
        .take_while(|(left, right)| left == right)
        .count();
    let inserted = new.len() - prefix - suffix;
    inserted <= 1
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

/// The request of "Révéler la clé `key`" of `secret`.
pub fn reveal_request(secret: &ObjectKey, key: &str) -> Command {
    Command::RequestProtectedAction {
        action: ProtectedAction::RevealKey {
            secret: secret.clone(),
            key: key.to_string(),
        },
    }
}

/// The request of "Supprimer…" of `object`: the host answers with its confirmation (the
/// object name to type) or why it cannot run. Nothing is deleted before the name.
pub fn delete_request(object: &ObjectKey) -> Command {
    Command::RequestProtectedAction {
        action: ProtectedAction::Delete {
            object: object.clone(),
        },
    }
}

/// "Révéler…" of `key` clicked: the request to send. `None` while the click guard of
/// the detail runs ([`UiState::detail_click_guarded`]): the click is the second half
/// of the double click that opened the detail.
pub fn reveal_click(ui: &UiState, secret: &ObjectKey, key: &str) -> Option<Command> {
    (!ui.detail_click_guarded()).then(|| reveal_request(secret, key))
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

/// The seconds left before the value is masked, rounded up ("Masquée dans 30 s").
pub fn seconds_left(expires_at: UnixMillis, now: UnixMillis) -> u64 {
    let millis = (expires_at - now).max(0);
    u64::try_from((millis + 999) / 1_000).unwrap_or(0)
}

// ------------------------------------------------------------------ dialogs and keys

/// The dialog of a protected action on screen.
#[derive(Debug, Clone, PartialEq)]
pub enum ProtectedModal {
    /// The container chooser of an exec.
    Chooser(ContainerChooser),
    /// The confirmation of the host.
    Confirm(Box<ConfirmationRequest>),
}

/// The protected dialog to show: the confirmation of the host comes over the chooser.
pub fn modal(ui: &UiState, data: &ProtectedData) -> Option<ProtectedModal> {
    if let Some(request) = &data.confirmation {
        return Some(ProtectedModal::Confirm(request.clone()));
    }
    ui.protected.chooser.clone().map(ProtectedModal::Chooser)
}

/// What a key does while a protected dialog is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtectedKey {
    /// Escape or "Annuler": close without running anything.
    Cancel,
    /// Enter in the confirmation: send the text typed.
    Submit,
    /// Enter in the chooser: ask for the exec into the selected container.
    Choose,
    /// j/k or the arrows in the chooser.
    Move(isize),
    /// The key is the dialog's (prevent the window shortcut).
    Hold,
    /// The key goes to the field (typing).
    Pass,
}

/// The key `key` while `modal` is open.
pub fn modal_key(modal: &ProtectedModal, key: &KeyName) -> ProtectedKey {
    match (modal, key) {
        (_, KeyName::Escape) => ProtectedKey::Cancel,
        (ProtectedModal::Confirm(_), KeyName::Enter) => ProtectedKey::Submit,
        (ProtectedModal::Confirm(_), _) => ProtectedKey::Pass,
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
    use kd_api::protected::RevealedEncoding;

    fn secret(text: &str) -> RevealedValue {
        fixture::revealed(RevealedEncoding::Text, text)
    }

    #[test]
    fn typing_is_accepted_and_pasting_is_refused() {
        assert!(accepts_typed("", "p"));
        assert!(accepts_typed("pay", "payx"));
        assert!(accepts_typed("pay", "pxay"), "one character in the middle");
        assert!(accepts_typed("payments", "pay"), "a selection removed");
        assert!(
            accepts_typed("payments", "paxts"),
            "a selection replaced by one"
        );
        assert!(accepts_typed("aa", "aaa"));
        assert!(!accepts_typed("", "payments"), "a paste");
        assert!(!accepts_typed("pay", "payments"), "a paste at the end");
        assert!(!accepts_typed("pay", "xxpay"));
    }

    #[test]
    fn a_mismatch_keeps_the_dialog_and_an_answer_closes_it() {
        let request = fixture::reveal_confirmation(7);
        let secret_key = request.object.clone();
        let mut data = ProtectedData::default();
        data.apply(Event::ConfirmationRequired {
            request: Box::new(request),
        });
        data.apply(Event::ConfirmationRejected {
            request: 7,
            code: Code::ProtectedNameMismatch,
            params: Params::from([(param::EXPECTED.to_string(), "payments".to_string())]),
        });
        assert!(data.confirmation.is_some());
        assert_eq!(
            data.verdict.as_ref().map(|verdict| verdict.request),
            Some(7)
        );
        data.apply(Event::KeyRevealed {
            secret: secret_key.clone(),
            key: "password".to_string(),
            value: secret("kd-witness"),
            expires_at: 30_000,
        });
        assert!(data.confirmation.is_none());
        assert!(data.shown().is_some());
        assert!(!format!("{data:?}").contains("kd-witness"));
        data.tick(29_999);
        assert!(data.shown().is_some());
        data.tick(30_000);
        assert!(data.shown().is_none(), "masked at expires_at at the latest");
        assert!(matches!(
            data.reveal.as_ref().map(|reveal| &reveal.state),
            Some(RevealState::Hidden {
                reason: HideReason::Expired
            })
        ));
    }

    #[test]
    fn a_stale_request_closes_the_dialog_with_a_toast() {
        let mut data = ProtectedData::default();
        data.apply(Event::ConfirmationRequired {
            request: Box::new(fixture::reveal_confirmation(3)),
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
    fn navigation_drops_the_value_and_tells_the_host() {
        let secret_key = fixture::reveal_secret();
        let mut ui = fixture::reveal_ui();
        let mut data = ProtectedData {
            reveal: Some(RevealView {
                secret: secret_key.clone(),
                key: "password".to_string(),
                state: RevealState::Shown {
                    value: fixture::revealed(RevealedEncoding::Base64, "AAE="),
                    expires_at: 1,
                },
            }),
            ..ProtectedData::default()
        };
        assert!(!mask_on_navigation(&mut ui, &mut data), "still visible");
        assert!(data.shown().is_some());
        if let Some(detail) = ui.detail.as_mut() {
            detail.tab = DetailTab::Yaml;
        }
        assert!(mask_on_navigation(&mut ui, &mut data), "another tab");
        assert!(data.reveal.is_none());
        assert!(!mask_on_navigation(&mut ui, &mut data), "told once");
    }

    /// The reveal of `password` confirmed: its dialog waits for the value.
    fn confirmed_reveal(request: u64) -> (UiState, ProtectedData) {
        let mut ui = fixture::reveal_ui();
        let mut data = ProtectedData::default();
        data.apply(Event::ConfirmationRequired {
            request: Box::new(fixture::reveal_confirmation(request)),
        });
        reconcile_field(&mut ui.protected, &data);
        ui.protected.field.typed = "payments".to_string();
        ui.protected.field.sent = true;
        (ui, data)
    }

    fn key_revealed(secret_key: &ObjectKey) -> Event {
        Event::KeyRevealed {
            secret: secret_key.clone(),
            key: "password".to_string(),
            value: secret("kd-witness-blur"),
            expires_at: 30_000,
        }
    }

    #[test]
    fn losing_the_focus_during_a_reveal_never_shows_the_value() {
        let secret_key = fixture::reveal_secret();
        let (mut ui, mut data) = confirmed_reveal(9);
        assert_eq!(
            reveal_in_flight(&ui.protected, &data),
            Some((&secret_key, "password"))
        );
        // Confirmed, then the window loses its focus before the value arrives.
        assert!(
            window_focus_changed(false, &mut ui, &mut data),
            "the host cancels the read"
        );
        assert!(data.confirmation.is_none(), "the dialog closed");
        assert!(matches!(
            data.reveal.as_ref().map(|reveal| &reveal.state),
            Some(RevealState::Hidden {
                reason: HideReason::Asked
            })
        ));
        // The value was already on its way: it is never shown, focus or not.
        data.apply(key_revealed(&secret_key));
        assert!(!mask_while_blurred(&ui, &mut data));
        assert!(data.shown().is_none());
        assert!(!window_focus_changed(true, &mut ui, &mut data));
        assert!(data.shown().is_none());
        assert!(!format!("{data:?}").contains("kd-witness-blur"));
    }

    #[test]
    fn a_value_arriving_in_an_unfocused_window_is_masked_at_once() {
        let secret_key = fixture::reveal_secret();
        let (mut ui, mut data) = confirmed_reveal(10);
        // The focus went while the dialog was only open (nothing confirmed yet).
        ui.protected.field.sent = false;
        assert!(!window_focus_changed(false, &mut ui, &mut data));
        assert!(data.confirmation.is_some(), "an unconfirmed dialog stays");
        // Defence in depth: however a value gets in while the window has no focus, it
        // is masked before it is drawn.
        data.apply(key_revealed(&secret_key));
        assert!(data.shown().is_some());
        assert!(
            mask_while_blurred(&ui, &mut data),
            "masked and the host told"
        );
        assert!(data.shown().is_none());
        // A shown value is masked when the focus goes.
        let (mut ui, mut data) = confirmed_reveal(11);
        data.apply(key_revealed(&secret_key));
        assert!(data.shown().is_some());
        assert!(
            !mask_while_blurred(&ui, &mut data),
            "the window has its focus"
        );
        assert!(window_focus_changed(false, &mut ui, &mut data));
        assert!(data.shown().is_none());
    }

    #[test]
    fn a_value_nobody_waits_for_is_dropped() {
        let mut data = ProtectedData::default();
        data.apply(key_revealed(&fixture::reveal_secret()));
        assert!(data.reveal.is_none(), "no dialog asked for it");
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

    #[test]
    fn countdown_rounds_up() {
        assert_eq!(seconds_left(30_000, 0), 30);
        assert_eq!(seconds_left(30_000, 1), 30);
        assert_eq!(seconds_left(30_000, 29_001), 1);
        assert_eq!(seconds_left(30_000, 31_000), 0);
    }
}
