//! The host side of the protected actions: the confirmation, exec and delete. Private:
//! it uses kd-core.
//!
//! The live host owns one [`ProtectedHost`] on its engine thread. It decides whether an
//! action may run ([`Gate`]), builds the [`ConfirmationRequest`] the UI shows in its
//! popup, checks the confirmation it gets back (the pending request, still as shown,
//! still allowed: the UI never decides), hands the confirmed action to the I/O side as
//! a [`ProtectedTask`], and turns the answers into events. A host with no context has
//! no engine thread: it refuses every command.
//!
//! Rules:
//! - one confirmation pending at a time; a new request replaces it;
//! - a confirmation runs the action only when its request is the pending one
//!   (else `protected.request_stale`), when the context and the identity are still the
//!   ones the popup showed (for a delete, the object and the uid too), and when the
//!   gates still let the action run (they are checked again);
//! - exec and delete stay disabled while the identity is not confirmed; only exec waits
//!   for the kubectl lookup (a delete never runs kubectl);
//! - a delete names its object: the request carries what deleting it does
//!   ([`DeleteFacts`]), and the one task carries the uid the popup showed (never
//!   resolved again: a newer object with the same name answers 409). A sent delete
//!   cannot be cancelled; the end of the session answers it with `delete.no_answer` (it
//!   may have reached the server).
//!
//! The values of a Secret ("Afficher les valeurs") are not a protected action: see
//! `crate::secret_values`.

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;

use kd_api::codes::{CodeFamily, param};
use kd_api::connection::IdentityStatus;
use kd_api::protected::{ConfirmationRequest, DeleteFacts, ExecShellChoice, ProtectedAction};
use kd_api::{Code, Command, Event, EventMessage, Generation, ObjectKey, Params};
use kd_catalog::Locale;

use crate::detail::EventSink;
use crate::exec_run::{ExecOutcome, kubectl_missing_params, program_for, target_for};
use crate::live_runtime::delete_target::DeleteTarget;
use crate::settings::Settings;

/// What decides whether an action may run now.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Gate<'a> {
    /// The session is connected (a delete needs the cluster).
    pub(crate) connected: bool,
    /// The identity of the session.
    pub(crate) identity: &'a IdentityStatus,
    /// The full name of the context of the host (`None`: no context, every action is
    /// `protected.offline`).
    pub(crate) context: Option<&'a str>,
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
        /// The object, its kind and the uid the popup showed.
        target: DeleteTarget,
    },
}

/// What the I/O side answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ProtectedInput {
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

/// Whether a command is a protected-action command.
pub(crate) fn is_protected_command(command: &Command) -> bool {
    matches!(
        command,
        Command::RequestProtectedAction { .. }
            | Command::ConfirmProtectedAction { .. }
            | Command::CancelProtectedAction
    )
}

/// Whether a protected command only stops something: handled whatever its generation.
pub(crate) fn is_protected_stop_command(command: &Command) -> bool {
    matches!(command, Command::CancelProtectedAction)
}

/// The confirmation, the execs and the deletes of one host.
#[derive(Debug, Default)]
pub(crate) struct ProtectedHost {
    pending: Option<ConfirmationRequest>,
    /// The execs in flight: number to Pod and container.
    execs: BTreeMap<u64, (ObjectKey, String)>,
    /// The target of the pending delete confirmation, as its popup shows it.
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
            Command::ConfirmProtectedAction { request } => self.confirm(*request, gate),
            Command::CancelProtectedAction => {
                // A sent delete is not cancelled: only the popup goes.
                self.pending = None;
                self.pending_target = None;
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    /// Why `action` cannot run now, if it cannot.
    fn refusal(&self, action: &ProtectedAction, gate: &Gate<'_>) -> Option<(Code, Params)> {
        let object = action.object();
        if !action.has_valid_target() {
            return Some((Code::ProtectedInvalidTarget, target_params(object)));
        }
        // Only exec runs kubectl: it alone waits for the lookup of the PATH.
        let exec = matches!(action, ProtectedAction::Exec { .. });
        if !gate.identity.is_confirmed() || (exec && gate.exec.kubectl_found.is_none()) {
            return Some((Code::ProtectedIdentityUnconfirmed, Params::new()));
        }
        let Some(context) = gate.context else {
            return Some((Code::ProtectedOffline, Params::new()));
        };
        let context_params = || Params::from([(param::CONTEXT.to_string(), context.to_string())]);
        match action {
            ProtectedAction::Delete { .. } if !gate.connected => {
                Some((Code::ProtectedOffline, context_params()))
            }
            // Resolved only for a request: a confirm sends the target its popup showed.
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
                let Some(target) = target_for(context, pod, container) else {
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
        let (Some(context), Some(user)) = (gate.context, gate.identity.user()) else {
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
        let request = ConfirmationRequest {
            request: self.next_id(),
            context: context.to_string(),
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

    /// The action button of the popup of `request` was pressed.
    fn confirm(&mut self, request: u64, gate: &Gate<'_>) -> Vec<ProtectedTask> {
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
        let action = pending.action.clone();
        // The situation may have changed while the popup was open: the action runs only
        // in the context and as the identity the popup showed (a delete: on the object
        // and the uid it showed).
        let as_shown = still_as_shown(pending, self.pending_target.as_ref(), gate);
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
                // The uid sent is the one the popup showed (`still_as_shown` checked it).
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

    /// Takes what the I/O side answered.
    pub(crate) fn apply(&mut self, input: ProtectedInput) {
        match input {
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

/// Whether the gate is still what the popup of `pending` showed: the same full context
/// name and the same confirmed identity; for a delete, the target kept with it is still
/// the object and the uid the popup showed.
fn still_as_shown(
    pending: &ConfirmationRequest,
    target: Option<&DeleteTarget>,
    gate: &Gate<'_>,
) -> bool {
    let same_context = gate.context == Some(pending.context.as_str());
    let same_identity = gate.identity.user() == Some(pending.identity.as_str());
    let same_object = match (&pending.action, &pending.delete) {
        (ProtectedAction::Delete { object }, Some(facts)) => target.is_some_and(|target| {
            target.name == object.name
                && target.namespace == object.namespace
                && target.uid == facts.uid
        }),
        (ProtectedAction::Delete { .. }, None) => false,
        _ => true,
    };
    same_context && same_identity && same_object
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
