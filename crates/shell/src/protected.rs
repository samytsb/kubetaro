//! The host side of the protected actions: the confirmation, "Révéler la clé X", exec
//! and delete. Private: it uses kd-core.
//!
//! The live host owns one [`ProtectedHost`] on its engine thread. It decides whether an
//! action may run ([`Gate`]), builds the [`ConfirmationRequest`], checks the typed
//! name (an exact match, [`confirmation_matches`]: the UI never decides), hands the
//! confirmed action to the I/O side as a [`ProtectedTask`], and turns the answers into
//! events. A host with no context has no engine thread: it refuses every command.
//!
//! Rules:
//! - one confirmation pending at a time; a new request replaces it;
//! - a reveal is offered only for a key of the Secret whose detail is open;
//! - exec, reveal and delete stay disabled while the identity is not confirmed;
//! - a delete names its object: the name to type is the object name, the request
//!   carries what deleting it does ([`DeleteFacts`]), and the one task carries the uid
//!   the dialog showed (never resolved again: a newer object with the same name answers
//!   409). A sent delete cannot be cancelled; the end of the session answers it with
//!   `delete.no_answer` (it may have reached the server);
//! - the revealed value is never kept here: only which key is shown and until when. It
//!   waits in the outbox until the UI channel has room, and is dropped from it when it
//!   is masked; the value lives in the reveal view only;
//! - a shown value is masked after 30 s, on `HideRevealed`, and when the detail is
//!   closed or another object is opened ([`ProtectedHost::navigated`]).

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;

use kd_api::codes::{CodeFamily, param};
use kd_api::connection::IdentityStatus;
use kd_api::protected::{
    ConfirmationRequest, DeleteFacts, ExecShellChoice, HideReason, ProtectedAction,
    REVEAL_LIFETIME_MS, RevealedValue,
};
use kd_api::{Code, Command, Event, EventMessage, Generation, ObjectKey, Params, UnixMillis};
use kd_catalog::Locale;
use kd_core::kubeconfig::{ConfirmationName, confirmation_matches};

use crate::detail::EventSink;
use crate::exec_run::{ExecOutcome, kubectl_missing_params, program_for, target_for};
use crate::live_runtime::delete_target::DeleteTarget;
use crate::settings::Settings;

/// What decides whether an action may run now.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Gate<'a> {
    /// The session is connected (a reveal needs the cluster).
    pub(crate) connected: bool,
    /// The identity of the session.
    pub(crate) identity: &'a IdentityStatus,
    /// The name to type for the context.
    pub(crate) confirmation: Option<&'a ConfirmationName>,
    /// The object of the open detail.
    pub(crate) open_detail: Option<&'a ObjectKey>,
    /// What exec needs.
    pub(crate) exec: ExecGate<'a>,
    /// The target of a delete request, resolved before it (`None` for any other
    /// command).
    pub(crate) delete: Option<&'a Result<DeleteTarget, (Code, Params)>>,
}

/// What exec needs: kubectl, and what the command to copy is made of.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ExecGate<'a> {
    /// Whether kubectl is on the resolved PATH; `None` before the environment is read.
    pub(crate) kubectl_found: Option<bool>,
    /// How the PATH was read.
    pub(crate) path_source: Option<&'a str>,
    /// The kubeconfig files of the app.
    pub(crate) kubeconfig: &'a [PathBuf],
    /// The settings (the shell).
    pub(crate) settings: Option<&'a Settings>,
}

/// A confirmed action for the I/O side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ProtectedTask {
    /// Read one key of one Secret; answer [`ProtectedInput::Reveal`] with `id`.
    Reveal {
        /// Number of the reveal.
        id: u64,
        /// The Secret.
        secret: ObjectKey,
        /// The key.
        key: String,
    },
    /// Forget the reveal in flight.
    CancelReveal,
    /// Open a shell; answer [`ProtectedInput::Exec`] with `id`.
    Exec {
        /// Number of the exec.
        id: u64,
        /// The Pod.
        pod: ObjectKey,
        /// The container.
        container: String,
        /// The shell.
        shell: ExecShellChoice,
        /// The language of the lines the script prints (the language of the UI that
        /// asked).
        language: Locale,
    },
    /// Send the one `DELETE` of an object; answer [`ProtectedInput::Delete`] with `id`.
    Delete {
        /// Number of the delete.
        id: u64,
        /// The object, its kind and the uid the dialog showed.
        target: DeleteTarget,
    },
}

/// What the I/O side answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ProtectedInput {
    /// The answer of a reveal.
    Reveal {
        /// Number of the reveal.
        id: u64,
        /// The value or the failure.
        result: RevealResult,
    },
    /// The answer of an exec.
    Exec {
        /// Number of the exec.
        id: u64,
        /// What happened.
        outcome: ExecOutcome,
    },
    /// The answer of a delete.
    Delete {
        /// Number of the delete.
        id: u64,
        /// What the server answered.
        result: DeleteResult,
    },
}

/// The answer of a delete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DeleteResult {
    /// The server accepted it (the object goes, now or after its finalizers).
    Requested,
    /// The failure (or no answer).
    Failed {
        /// The code.
        code: Code,
        /// Its parameters (never a body).
        params: Params,
    },
}

/// The answer of a reveal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RevealResult {
    /// The value (its `Debug` form hides it).
    Revealed(RevealedValue),
    /// The failure.
    Failed {
        /// The code.
        code: Code,
        /// Its parameters (never a value).
        params: Params,
    },
}

/// Whether a command is a protected-action command.
pub(crate) fn is_protected_command(command: &Command) -> bool {
    matches!(
        command,
        Command::RequestProtectedAction { .. }
            | Command::ConfirmProtectedAction { .. }
            | Command::CancelProtectedAction
            | Command::HideRevealed
    )
}

/// Whether a protected command only stops something: handled whatever its generation.
pub(crate) fn is_protected_stop_command(command: &Command) -> bool {
    matches!(
        command,
        Command::CancelProtectedAction | Command::HideRevealed
    )
}

/// The key shown in the reveal view.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Shown {
    secret: ObjectKey,
    key: String,
    expires_at: UnixMillis,
}

/// The confirmation, the reveal and the execs of one host.
#[derive(Debug, Default)]
pub(crate) struct ProtectedHost {
    pending: Option<ConfirmationRequest>,
    /// The reveal in flight: its number, Secret and key.
    reveal: Option<(u64, ObjectKey, String)>,
    shown: Option<Shown>,
    /// The execs in flight: number to Pod and container.
    execs: BTreeMap<u64, (ObjectKey, String)>,
    /// The target of the pending delete confirmation, as its dialog shows it.
    pending_target: Option<DeleteTarget>,
    /// The deletes in flight: number to object and kind name.
    deletes: BTreeMap<u64, (ObjectKey, String)>,
    last_id: u64,
    outbox: VecDeque<Event>,
}

impl ProtectedHost {
    /// Nothing pending.
    pub(crate) fn new() -> Self {
        ProtectedHost::default()
    }

    fn next_id(&mut self) -> u64 {
        self.last_id += 1;
        self.last_id
    }

    /// Handles a protected command (its generation already checked); returns what the
    /// I/O side must do.
    pub(crate) fn handle(&mut self, command: &Command, gate: &Gate<'_>) -> Vec<ProtectedTask> {
        match command {
            Command::RequestProtectedAction { action } => {
                self.request(action, gate);
                Vec::new()
            }
            Command::ConfirmProtectedAction { request, typed } => {
                self.confirm(*request, typed, gate)
            }
            Command::CancelProtectedAction => {
                // A sent delete is not cancelled: only the dialog goes.
                self.pending = None;
                self.pending_target = None;
                Vec::new()
            }
            Command::HideRevealed => self.hide(HideReason::Asked),
            _ => Vec::new(),
        }
    }

    /// Why `action` cannot run now, if it cannot.
    fn refusal(&self, action: &ProtectedAction, gate: &Gate<'_>) -> Option<(Code, Params)> {
        let object = action.object();
        if !action.has_valid_target() {
            return Some((Code::ProtectedInvalidTarget, target_params(object)));
        }
        if let ProtectedAction::RevealKey { secret, .. } = action
            && gate.open_detail != Some(secret)
        {
            return Some((Code::ProtectedInvalidTarget, target_params(object)));
        }
        if !gate.identity.is_confirmed() || gate.exec.kubectl_found.is_none() {
            return Some((Code::ProtectedIdentityUnconfirmed, Params::new()));
        }
        let Some(confirmation) = gate.confirmation else {
            return Some((Code::ProtectedOffline, Params::new()));
        };
        let context_params =
            || Params::from([(param::CONTEXT.to_string(), confirmation.context.clone())]);
        match action {
            ProtectedAction::RevealKey { .. } | ProtectedAction::Delete { .. }
                if !gate.connected =>
            {
                Some((Code::ProtectedOffline, context_params()))
            }
            // Resolved only for a request: a confirm sends the target its dialog showed.
            ProtectedAction::Delete { .. } => match gate.delete {
                Some(Err((code, params))) => Some((*code, params.clone())),
                _ => None,
            },
            ProtectedAction::Exec {
                pod,
                container,
                shell,
                ..
            } => {
                let Some(target) = target_for(&confirmation.context, pod, container) else {
                    return Some((Code::ExecInvalidArgument, Params::new()));
                };
                if gate.exec.kubectl_found == Some(false) {
                    let default_settings = Settings::default();
                    let settings = gate.exec.settings.unwrap_or(&default_settings);
                    let program = program_for(*shell, settings);
                    let params = kubectl_missing_params(
                        gate.exec.kubeconfig,
                        gate.exec.path_source,
                        &target,
                        &program,
                    );
                    return Some((Code::ExecKubectlNotFound, params));
                }
                None
            }
            ProtectedAction::RevealKey { .. } => None,
        }
    }

    fn request(&mut self, action: &ProtectedAction, gate: &Gate<'_>) {
        if let Some((code, params)) = self.refusal(action, gate) {
            self.outbox.push_back(Event::ActionUnavailable {
                action: action.clone(),
                code,
                params,
            });
            return;
        }
        let (Some(confirmation), Some(user)) = (gate.confirmation, gate.identity.user()) else {
            return;
        };
        let target = match (action, gate.delete) {
            (ProtectedAction::Delete { .. }, Some(Ok(target))) => Some(target.clone()),
            (ProtectedAction::Delete { object }, _) => {
                self.outbox.push_back(Event::ActionUnavailable {
                    action: action.clone(),
                    code: Code::ProtectedInvalidTarget,
                    params: target_params(object),
                });
                return;
            }
            _ => None,
        };
        // A delete names its object: the name to type is the object name, not the
        // cluster's.
        let (expected, ambiguous) = match &target {
            Some(target) => (target.name.clone(), false),
            None => (confirmation.expected.clone(), confirmation.ambiguous),
        };
        let request = ConfirmationRequest {
            request: self.next_id(),
            context: confirmation.context.clone(),
            short_name: confirmation.short.clone(),
            expected,
            ambiguous,
            namespace: action.namespace().map(str::to_string),
            object: action.object().clone(),
            action: action.clone(),
            identity: user.to_string(),
            delete: target.as_ref().map(|target| DeleteFacts {
                kind_name: target.kind_name.clone(),
                uid: target.uid.clone(),
                consequences: target.consequences.clone(),
            }),
        };
        self.pending = Some(request.clone());
        self.pending_target = target;
        self.outbox.push_back(Event::ConfirmationRequired {
            request: Box::new(request),
        });
    }

    fn confirm(&mut self, request: u64, typed: &str, gate: &Gate<'_>) -> Vec<ProtectedTask> {
        let Some(pending) = self
            .pending
            .as_ref()
            .filter(|pending| pending.request == request)
        else {
            self.outbox.push_back(Event::ConfirmationRejected {
                request,
                code: Code::ProtectedRequestStale,
                params: Params::new(),
            });
            return Vec::new();
        };
        if !confirmation_matches(&pending.expected, typed) {
            let params = Params::from([(param::EXPECTED.to_string(), pending.expected.clone())]);
            self.outbox.push_back(Event::ConfirmationRejected {
                request,
                code: Code::ProtectedNameMismatch,
                params,
            });
            return Vec::new();
        }
        let action = pending.action.clone();
        // The situation may have changed while the dialog was open: the action runs only
        // in the context and as the identity the dialog showed.
        let as_shown = still_as_shown(pending, gate);
        self.pending = None;
        let target = self.pending_target.take();
        let refusal = match self.refusal(&action, gate) {
            None if !as_shown => Some((Code::ProtectedRequestStale, Params::new())),
            other => other,
        };
        if let Some((code, params)) = refusal {
            self.outbox.push_back(Event::ActionUnavailable {
                action,
                code,
                params,
            });
            return Vec::new();
        }
        match action {
            ProtectedAction::RevealKey { secret, key } => {
                // A new reveal masks the one shown.
                let mut tasks = self.hide(HideReason::Asked);
                let id = self.next_id();
                self.reveal = Some((id, secret.clone(), key.clone()));
                tasks.push(ProtectedTask::Reveal { id, secret, key });
                tasks
            }
            ProtectedAction::Exec {
                pod,
                container,
                shell,
                language,
            } => {
                let id = self.next_id();
                self.execs.insert(id, (pod.clone(), container.clone()));
                vec![ProtectedTask::Exec {
                    id,
                    pod,
                    container,
                    shell,
                    language: Locale::from_code(&language).unwrap_or_default(),
                }]
            }
            ProtectedAction::Delete { object } => {
                // The uid sent is the one the dialog showed.
                let Some(target) = target.filter(|target| {
                    target.name == object.name && target.namespace == object.namespace
                }) else {
                    self.outbox.push_back(Event::ConfirmationRejected {
                        request,
                        code: Code::ProtectedRequestStale,
                        params: Params::new(),
                    });
                    return Vec::new();
                };
                let id = self.next_id();
                self.deletes.insert(id, (object, target.kind_name.clone()));
                vec![ProtectedTask::Delete { id, target }]
            }
        }
    }

    /// Masks the value shown (or the one on its way) and forgets the reveal in flight.
    fn hide(&mut self, reason: HideReason) -> Vec<ProtectedTask> {
        let mut tasks = Vec::new();
        if self.reveal.take().is_some() {
            tasks.push(ProtectedTask::CancelReveal);
        }
        // A value not yet delivered never leaves the host.
        self.outbox
            .retain(|event| !matches!(event, Event::KeyRevealed { .. }));
        if let Some(shown) = self.shown.take() {
            self.outbox.push_back(Event::RevealHidden {
                secret: shown.secret,
                key: shown.key,
                reason,
            });
        }
        tasks
    }

    /// The detail moved: `open` is the object now open (`None`: closed). A shown value
    /// is masked when it is not of that object; a pending confirmation of a reveal of
    /// another object is dropped.
    pub(crate) fn navigated(&mut self, open: Option<&ObjectKey>) -> Vec<ProtectedTask> {
        let other_secret = |secret: &ObjectKey| open != Some(secret);
        if self
            .pending
            .as_ref()
            .is_some_and(|pending| matches!(&pending.action, ProtectedAction::RevealKey { secret, .. } if other_secret(secret)))
        {
            self.pending = None;
        }
        let shown_elsewhere = self
            .shown
            .as_ref()
            .is_some_and(|shown| other_secret(&shown.secret));
        let loading_elsewhere = self
            .reveal
            .as_ref()
            .is_some_and(|(_, secret, _)| other_secret(secret));
        if shown_elsewhere || loading_elsewhere {
            return self.hide(HideReason::Navigation);
        }
        Vec::new()
    }

    /// Takes what the I/O side answered.
    pub(crate) fn apply(&mut self, input: ProtectedInput, now: UnixMillis) {
        match input {
            ProtectedInput::Reveal { id, result } => {
                let Some((_, secret, key)) = self.reveal.take_if(|(current, _, _)| *current == id)
                else {
                    return;
                };
                match result {
                    RevealResult::Revealed(value) => {
                        let expires_at = now + REVEAL_LIFETIME_MS;
                        self.shown = Some(Shown {
                            secret: secret.clone(),
                            key: key.clone(),
                            expires_at,
                        });
                        self.outbox.push_back(Event::KeyRevealed {
                            secret,
                            key,
                            value,
                            expires_at,
                        });
                    }
                    RevealResult::Failed { code, params } => {
                        self.outbox.push_back(Event::RevealFailed {
                            secret,
                            key,
                            code,
                            params,
                        });
                    }
                }
            }
            ProtectedInput::Exec { id, outcome } => {
                let Some((pod, container)) = self.execs.remove(&id) else {
                    return;
                };
                let event = match outcome {
                    ExecOutcome::Launched { terminal } => Event::ExecLaunched {
                        pod,
                        container,
                        terminal,
                    },
                    ExecOutcome::Copied {
                        command,
                        copied,
                        code,
                    } => Event::ExecCopied {
                        pod,
                        container,
                        command,
                        copied,
                        code,
                    },
                    ExecOutcome::Unavailable { code, params } => Event::ExecUnavailable {
                        pod,
                        container,
                        code,
                        params,
                    },
                    ExecOutcome::Failed { code, params } => Event::ExecFailed {
                        pod,
                        container,
                        code,
                        params,
                    },
                };
                self.outbox.push_back(event);
            }
            ProtectedInput::Delete { id, result } => {
                let Some((object, kind_name)) = self.deletes.remove(&id) else {
                    return;
                };
                let event = match result {
                    DeleteResult::Requested => Event::DeleteRequested { object, kind_name },
                    DeleteResult::Failed { code, mut params } => {
                        if code.family() == CodeFamily::Delete {
                            add_object_params(&mut params, &object, &kind_name);
                        }
                        Event::DeleteFailed {
                            object,
                            kind_name,
                            code,
                            params,
                        }
                    }
                };
                self.outbox.push_back(event);
            }
        }
    }

    /// Masks the value shown once its time is over.
    pub(crate) fn tick(&mut self, now: UnixMillis) -> Vec<ProtectedTask> {
        if self
            .shown
            .as_ref()
            .is_some_and(|shown| now >= shown.expires_at)
        {
            return self.hide(HideReason::Expired);
        }
        Vec::new()
    }

    /// The pending confirmation (tests).
    #[cfg(test)]
    pub(crate) fn pending(&self) -> Option<&ConfirmationRequest> {
        self.pending.as_ref()
    }

    /// Sends what waits to `sink`, tagged with `generation`, while it has room.
    /// Returns whether anything was sent.
    pub(crate) fn flush(&mut self, generation: Generation, sink: &dyn EventSink) -> bool {
        let mut sent = false;
        while let Some(event) = self.outbox.pop_front() {
            let message = EventMessage {
                generation,
                body: event,
            };
            if let Some(kept) = sink.try_send(message) {
                self.outbox.push_front(kept.body);
                break;
            }
            sent = true;
        }
        sent
    }
}

/// Whether the gate is still what the dialog of `pending` showed: the same full context
/// name, the same name to type (for a delete, whose name to type is the object's, the
/// same cluster short name), and the same confirmed identity.
fn still_as_shown(pending: &ConfirmationRequest, gate: &Gate<'_>) -> bool {
    let is_delete = matches!(pending.action, ProtectedAction::Delete { .. });
    let same_context = gate.confirmation.is_some_and(|confirmation| {
        confirmation.context == pending.context
            && if is_delete {
                confirmation.short == pending.short_name
            } else {
                confirmation.expected == pending.expected
            }
    });
    let same_identity = gate.identity.user() == Some(pending.identity.as_str());
    same_context && same_identity
}

/// The `kind`, `namespace` and `name` of a failed delete, when its answer lacks them.
fn add_object_params(params: &mut Params, object: &ObjectKey, kind_name: &str) {
    params
        .entry(param::KIND.to_string())
        .or_insert_with(|| kind_name.to_string());
    params
        .entry(param::NAME.to_string())
        .or_insert_with(|| object.name.clone());
    if let Some(namespace) = &object.namespace {
        params
            .entry(param::NAMESPACE.to_string())
            .or_insert_with(|| namespace.clone());
    }
}

/// The `kind` and `name` of an object, for `protected.invalid_target`.
fn target_params(object: &ObjectKey) -> Params {
    Params::from([
        (param::KIND.to_string(), object.kind.as_str().to_string()),
        (param::NAME.to_string(), object.name.clone()),
    ])
}

#[cfg(test)]
mod tests;
