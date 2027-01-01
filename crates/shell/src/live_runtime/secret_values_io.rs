//! "Afficher les valeurs" on the `kd-io` thread: the one full GET of a Secret.
//!
//! - A read runs as a tokio task over the session transport
//!   (`kd_core::secret_values::read_secret_values`); its answer goes to the engine
//!   thread as [`EngineInput::SecretValues`]. One read at a time: a newer read, `Cancel`
//!   or the end of the session aborts it (the end of the session answers it with
//!   `watch.unreachable`). Outside a session it fails at once with
//!   `protected.offline`, and nothing is sent.
//! - A 403 gets the `kubectl auth can-i get secrets --namespace=<ns> --context=<ctx>`
//!   command (every word shell-quoted) and the user.
//! - Each answer writes exactly one log line: its outcome (`read` or the code). Never a
//!   name, a key or a value.

use crossbeam_channel::Sender;
use kd_api::codes::param;
use kd_api::{Code, Params};
use kd_core::identity::CanICheck;
use kd_core::secret_values::{SecretRead, SecretValuesOutcome, read_secret_values};
use tokio::task::AbortHandle;

use super::{ClusterSession, EngineInput};
use crate::secret_values::{SecretValuesInput, SecretValuesResult, SecretValuesTask};

/// The read in flight.
pub(super) struct SecretValuesTasks {
    inputs: Sender<EngineInput>,
    /// The read in flight: its number and task.
    read: Option<(u64, AbortHandle)>,
}

impl SecretValuesTasks {
    /// Nothing in flight.
    pub(super) fn new(inputs: Sender<EngineInput>) -> Self {
        SecretValuesTasks { inputs, read: None }
    }

    /// Runs one task. `session` is the connected session, if any.
    pub(super) fn execute(&mut self, task: SecretValuesTask, session: Option<&ClusterSession>) {
        match task {
            SecretValuesTask::Read { id, secret } => {
                self.cancel();
                match (session, SecretRead::of(&secret)) {
                    (Some(session), Some(read)) => self.read(id, read, session.clone()),
                    (None, _) => refuse(&self.inputs, SecretValuesTask::Read { id, secret }),
                    // The engine thread checked it; never a request for another key.
                    (Some(_), None) => answer(
                        &self.inputs,
                        id,
                        SecretValuesResult::Failed {
                            code: Code::ProtectedInvalidTarget,
                            params: Params::new(),
                        },
                    ),
                }
            }
            SecretValuesTask::Cancel => self.cancel(),
        }
    }

    /// Aborts the read in flight (its connection closes; its answer never comes).
    fn cancel(&mut self) {
        if let Some((_, task)) = self.read.take() {
            task.abort();
        }
    }

    /// The session ended: a read still running is stopped and answered with
    /// `watch.unreachable`.
    pub(super) fn end_session(&mut self) {
        if let Some((id, task)) = self.read.take()
            && !task.is_finished()
        {
            task.abort();
            answer(
                &self.inputs,
                id,
                SecretValuesResult::Failed {
                    code: Code::WatchUnreachable,
                    params: Params::new(),
                },
            );
        }
    }

    fn read(&mut self, id: u64, read: SecretRead, session: ClusterSession) {
        let inputs = self.inputs.clone();
        let task = tokio::spawn(async move {
            let result = match read_secret_values(&*session.transport, &read).await {
                SecretValuesOutcome::Read(values) => SecretValuesResult::Read {
                    resource_version: values.resource_version,
                    values: values.values,
                },
                SecretValuesOutcome::Failed { code, mut params } => {
                    if code == Code::RevealForbidden {
                        add_can_i(&mut params, &read.namespace, &session);
                    }
                    SecretValuesResult::Failed { code, params }
                }
            };
            let outcome = match &result {
                SecretValuesResult::Read { .. } => "read",
                SecretValuesResult::Failed { code, .. } => code.as_str(),
            };
            tracing::debug!(outcome = %outcome, "secret values read");
            answer(&inputs, id, result);
        });
        self.read = Some((id, task.abort_handle()));
    }
}

impl Drop for SecretValuesTasks {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Sends the answer of read `id` to the engine thread.
fn answer(inputs: &Sender<EngineInput>, id: u64, result: SecretValuesResult) {
    let _ = inputs.send(EngineInput::SecretValues(SecretValuesInput { id, result }));
}

/// The `kubectl auth can-i get secrets --namespace=<ns> --context=<ctx>` command and
/// the user of a refused read.
pub(super) fn add_can_i(params: &mut Params, namespace: &str, session: &ClusterSession) {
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

/// Answers a read that cannot run here, outside a session (`protected.offline`;
/// nothing is sent). A `Cancel` has nothing to answer.
pub(super) fn refuse(inputs: &Sender<EngineInput>, task: SecretValuesTask) {
    if let SecretValuesTask::Read { id, .. } = task {
        answer(
            inputs,
            id,
            SecretValuesResult::Failed {
                code: Code::ProtectedOffline,
                params: Params::new(),
            },
        );
    }
}
