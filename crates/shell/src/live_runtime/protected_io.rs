//! The protected actions on the `kd-io` thread: the reveal GET, the exec and the
//! delete.
//!
//! - A reveal runs as a tokio task over the session transport
//!   (`kd_core::reveal::reveal_key`); its answer goes to the engine thread as
//!   [`EngineInput::Protected`]. A newer reveal, `CancelReveal` or the end of the
//!   session aborts it. Outside a session it fails at once with `protected.offline`.
//!   A 403 gets the `kubectl auth can-i get secrets` command and the user.
//! - A delete runs as a tokio task over the session transport
//!   (`kd_core::delete::delete_object`: exactly one `DELETE` of that object, with the uid
//!   the dialog showed as precondition). It cannot be cancelled; the end of the session
//!   answers one still running with `delete.no_answer` (it may have reached the server).
//!   Outside a session it fails at once with `protected.offline`, and nothing is sent.
//!   A 403 gets the `kubectl auth can-i delete` command and the user. Each answer writes
//!   exactly one log line: the context, kind, namespace, name, uid, status and code,
//!   never a body or a server message.
//! - An exec runs on the blocking pool (`crate::exec_run::run_exec`: it writes a file
//!   and starts a process); it does not need the session, only the resolved
//!   environment.

use std::sync::Arc;

use crossbeam_channel::Sender;
use kd_api::codes::param;
use kd_api::protected::ExecShellChoice;
use kd_api::text::display_safe;
use kd_api::{Code, ObjectKey, Params};
use kd_catalog::Locale;
use kd_core::delete::{DeleteOutcome, delete_object};
use kd_core::identity::CanICheck;
use kd_core::live::ApiTransport;
use kd_core::reveal::{RevealOutcome, RevealRequest, reveal_key};
use tokio::task::{AbortHandle, JoinHandle};

use super::EngineInput;
use super::delete_target::DeleteTarget;
use crate::exec_run::{ExecEnvironment, ExecOutcome, run_exec};
use crate::protected::{DeleteResult, ProtectedInput, ProtectedTask, RevealResult};
use crate::terminal::LauncherHandle;

/// The session a reveal runs in.
#[derive(Clone)]
pub(super) struct RevealSession {
    /// The transport of the session.
    pub(super) transport: Arc<dyn ApiTransport>,
    /// The context (for the `kubectl auth can-i` command).
    pub(super) context: String,
    /// The confirmed user, if any (for the 403 message).
    pub(super) user: Option<String>,
}

/// The reveal in flight and the launcher of the execs.
pub(super) struct ProtectedTasks {
    inputs: Sender<EngineInput>,
    launcher: LauncherHandle,
    /// The reveal in flight: its number and task.
    reveal: Option<(u64, AbortHandle)>,
    /// The deletes sent: their numbers and tasks (never aborted).
    deletes: Vec<(u64, JoinHandle<()>)>,
}

impl ProtectedTasks {
    /// Nothing in flight.
    pub(super) fn new(inputs: Sender<EngineInput>, launcher: LauncherHandle) -> Self {
        ProtectedTasks {
            inputs,
            launcher,
            reveal: None,
            deletes: Vec::new(),
        }
    }

    /// Runs one task. `session` is the connected session, if any; `environment` what
    /// an exec needs, once the environment is read.
    pub(super) fn execute(
        &mut self,
        task: ProtectedTask,
        session: Option<&RevealSession>,
        environment: Option<ExecEnvironment>,
    ) {
        match task {
            ProtectedTask::Reveal { id, secret, key } => match session {
                Some(session) => self.reveal(id, secret, key, session.clone()),
                None => refuse(&self.inputs, ProtectedTask::Reveal { id, secret, key }),
            },
            ProtectedTask::CancelReveal => self.cancel_reveal(),
            ProtectedTask::Exec {
                id,
                pod,
                container,
                shell,
                language,
            } => match environment {
                Some(environment) => self.exec(id, pod, container, shell, language, environment),
                None => refuse(
                    &self.inputs,
                    ProtectedTask::Exec {
                        id,
                        pod,
                        container,
                        shell,
                        language,
                    },
                ),
            },
            ProtectedTask::Delete { id, target } => match session {
                Some(session) => self.delete(id, target, session.clone()),
                None => refuse(&self.inputs, ProtectedTask::Delete { id, target }),
            },
        }
    }

    /// Aborts the reveal in flight (its connection closes; its answer never comes).
    pub(super) fn cancel_reveal(&mut self) {
        if let Some((_, task)) = self.reveal.take() {
            task.abort();
        }
    }

    /// The session ended: a reveal still running is stopped and answered with `code`;
    /// a delete still running is answered with `delete.no_answer` (it may have reached
    /// the server; its own answer, if it comes, is ignored).
    pub(super) fn end_session(&mut self, code: Code) {
        for (id, task) in std::mem::take(&mut self.deletes) {
            if task.is_finished() {
                continue;
            }
            let result = DeleteResult::Failed {
                code: Code::DeleteNoAnswer,
                params: Params::new(),
            };
            let _ = self
                .inputs
                .send(EngineInput::Protected(ProtectedInput::Delete {
                    id,
                    result,
                }));
        }
        if let Some((id, task)) = self.reveal.take()
            && !task.is_finished()
        {
            task.abort();
            let result = RevealResult::Failed {
                code,
                params: Params::new(),
            };
            let _ = self
                .inputs
                .send(EngineInput::Protected(ProtectedInput::Reveal {
                    id,
                    result,
                }));
        }
    }

    fn reveal(&mut self, id: u64, secret: ObjectKey, key: String, session: RevealSession) {
        self.cancel_reveal();
        let inputs = self.inputs.clone();
        let task = tokio::spawn(async move {
            let namespace = secret.namespace.clone().unwrap_or_default();
            let request = RevealRequest {
                namespace: &namespace,
                name: &secret.name,
                key: &key,
            };
            let result = match reveal_key(&*session.transport, &request).await {
                RevealOutcome::Revealed(value) => RevealResult::Revealed(value),
                RevealOutcome::Failed { code, mut params } => {
                    if code == Code::RevealForbidden {
                        add_can_i(&mut params, &namespace, &session);
                    }
                    RevealResult::Failed { code, params }
                }
            };
            let _ = inputs.send(EngineInput::Protected(ProtectedInput::Reveal {
                id,
                result,
            }));
        });
        self.reveal = Some((id, task.abort_handle()));
    }

    fn delete(&mut self, id: u64, target: DeleteTarget, session: RevealSession) {
        self.deletes.retain(|(_, task)| !task.is_finished());
        let inputs = self.inputs.clone();
        let task = tokio::spawn(async move {
            let outcome = delete_object(&*session.transport, &target.request()).await;
            let (status, result) = match outcome {
                DeleteOutcome::Requested { status } => (Some(status), DeleteResult::Requested),
                DeleteOutcome::Failed {
                    code,
                    mut params,
                    status,
                } => {
                    if code == Code::DeleteForbidden {
                        add_delete_can_i(&mut params, &target, &session);
                    }
                    (status, DeleteResult::Failed { code, params })
                }
            };
            let code = match &result {
                DeleteResult::Requested => "ok",
                DeleteResult::Failed { code, .. } => code.as_str(),
            };
            tracing::info!(
                context = %display_safe(&session.context),
                kind = %target.kind_name,
                namespace = target.namespace.as_deref(),
                name = %target.name,
                uid = %target.uid,
                status = ?status,
                code = %code,
                "delete answered"
            );
            let _ = inputs.send(EngineInput::Protected(ProtectedInput::Delete {
                id,
                result,
            }));
        });
        self.deletes.push((id, task));
    }

    fn exec(
        &self,
        id: u64,
        pod: ObjectKey,
        container: String,
        shell: ExecShellChoice,
        language: Locale,
        environment: ExecEnvironment,
    ) {
        let inputs = self.inputs.clone();
        let launcher = self.launcher.clone();
        tokio::task::spawn_blocking(move || {
            let outcome = run_exec(
                &environment,
                &pod,
                &container,
                shell,
                language,
                &*launcher.0,
            );
            let _ = inputs.send(EngineInput::Protected(ProtectedInput::Exec { id, outcome }));
        });
    }
}

impl Drop for ProtectedTasks {
    fn drop(&mut self) {
        self.cancel_reveal();
    }
}

/// The `kubectl auth can-i get secrets --namespace=<ns> --context=<ctx>` command and
/// the user of a refused reveal.
fn add_can_i(params: &mut Params, namespace: &str, session: &RevealSession) {
    let check = CanICheck {
        verb: "get".to_string(),
        resource: "secrets".to_string(),
        namespace: Some(namespace.to_string()),
    };
    if let Some(command) = check.command_line(Some(&session.context)) {
        params.insert(param::COMMAND.to_string(), command);
    }
    if let Some(user) = &session.user {
        params.insert(param::USER.to_string(), user.clone());
    }
}

/// The `kubectl auth can-i delete <plural[.group]> [--namespace=<ns>] --context=<ctx>`
/// command and the user of a refused delete.
fn add_delete_can_i(params: &mut Params, target: &DeleteTarget, session: &RevealSession) {
    let resource = if target.group.is_empty() {
        target.plural.clone()
    } else {
        format!("{}.{}", target.plural, target.group)
    };
    let check = CanICheck {
        verb: "delete".to_string(),
        resource,
        namespace: target.namespace.clone(),
    };
    if let Some(command) = check.command_line(Some(&session.context)) {
        // A cluster-scoped kind has no namespace to name.
        let command = if target.namespace.is_none() {
            command.replacen(" --all-namespaces", "", 1)
        } else {
            command
        };
        params.insert(param::COMMAND.to_string(), command);
    }
    if let Some(user) = &session.user {
        params.insert(param::USER.to_string(), user.clone());
    }
}

/// Answers a task that cannot run here: a reveal or a delete outside a session, an exec
/// before the environment is read (`protected.offline`; nothing is sent).
pub(super) fn refuse(inputs: &Sender<EngineInput>, task: ProtectedTask) {
    let input = match task {
        ProtectedTask::Reveal { id, .. } => ProtectedInput::Reveal {
            id,
            result: RevealResult::Failed {
                code: Code::ProtectedOffline,
                params: Params::new(),
            },
        },
        ProtectedTask::Exec { id, .. } => ProtectedInput::Exec {
            id,
            outcome: ExecOutcome::Unavailable {
                code: Code::ProtectedOffline,
                params: Params::new(),
            },
        },
        ProtectedTask::Delete { id, .. } => ProtectedInput::Delete {
            id,
            result: DeleteResult::Failed {
                code: Code::ProtectedOffline,
                params: Params::new(),
            },
        },
        ProtectedTask::CancelReveal => return,
    };
    let _ = inputs.send(EngineInput::Protected(input));
}
