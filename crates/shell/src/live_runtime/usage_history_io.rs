//! The reads of the Prometheus of the cluster on the `kd-io` thread ([`UsageHistoryTasks`]).
//!
//! - A read runs as a tokio task over the session transport
//!   (`kd_core::usage_history::read_history`); its answer goes to the engine thread as
//!   [`EngineInput::UsageHistory`]. One read and one search at a time: a newer one, `Cancel`
//!   or the end of the session aborts it. Outside a session nothing is read and nothing is
//!   answered: the engine thread asks again once connected.
//! - A 403 gets the `kubectl auth can-i` command of the request refused, and the user.
//! - The log has the outcome of a read, never a query, a name or a number.

use crossbeam_channel::Sender;
use kd_api::codes::param;
use kd_api::usage_history::PrometheusTarget;
use kd_api::{Code, Params};
use kd_core::identity::CanICheck;
use kd_core::usage_history::{Unreadable, find_prometheus, read_history};
use tokio::task::AbortHandle;

use super::{ClusterSession, EngineInput};
use crate::clock::system_now;
use crate::usage_history::{UsageHistoryInput, UsageHistoryTask};

/// The read and the search in flight.
pub(super) struct UsageHistoryTasks {
    inputs: Sender<EngineInput>,
    read: Option<AbortHandle>,
    search: Option<AbortHandle>,
}

impl UsageHistoryTasks {
    /// Nothing in flight.
    pub(super) fn new(inputs: Sender<EngineInput>) -> Self {
        UsageHistoryTasks {
            inputs,
            read: None,
            search: None,
        }
    }

    /// Runs one task. `session` is the connected session, if any.
    pub(super) fn execute(&mut self, task: UsageHistoryTask, session: Option<&ClusterSession>) {
        let slot = match &task {
            UsageHistoryTask::Read { .. } | UsageHistoryTask::Cancel => &mut self.read,
            UsageHistoryTask::Find { .. } => &mut self.search,
        };
        if let Some(before) = slot.take() {
            before.abort();
        }
        let Some(session) = session.cloned() else {
            return;
        };
        let inputs = self.inputs.clone();
        let running = tokio::spawn(async move {
            let input = match task {
                UsageHistoryTask::Read {
                    id,
                    target,
                    subject,
                    range,
                } => {
                    let read =
                        read_history(&*session.transport, &target, &subject, range, system_now());
                    let result = read
                        .await
                        .map_err(|refused| refusal(refused, Some(&target), &session));
                    log(
                        "usage history read",
                        result.as_ref().map(|history| history.points.len()),
                    );
                    UsageHistoryInput::Read { id, result }
                }
                UsageHistoryTask::Find { id } => {
                    let result = find_prometheus(&*session.transport)
                        .await
                        .map_err(|refused| refusal(refused, None, &session));
                    log("search of a Prometheus", result.as_ref().map(Vec::len));
                    UsageHistoryInput::Found { id, result }
                }
                UsageHistoryTask::Cancel => return,
            };
            let _ = inputs.send(EngineInput::UsageHistory(input));
        });
        *slot = Some(running.abort_handle());
    }

    /// Aborts what is in flight (its connections close; its answers never come).
    pub(super) fn cancel(&mut self) {
        for task in [self.read.take(), self.search.take()].into_iter().flatten() {
            task.abort();
        }
    }
}

impl Drop for UsageHistoryTasks {
    fn drop(&mut self) {
        self.cancel();
    }
}

fn log(what: &str, outcome: Result<usize, &(Code, Params)>) {
    match outcome {
        Ok(count) => tracing::debug!(count, "{what}"),
        Err((code, _)) => tracing::debug!(code = code.as_str(), "{what}"),
    }
}

/// The code and the parameters of `refused`, with the command and the user of a 403:
/// `target` is the Service asked, `None` for the list of the Services.
pub(super) fn refusal(
    refused: Unreadable,
    target: Option<&PrometheusTarget>,
    session: &ClusterSession,
) -> (Code, Params) {
    let mut params = refused.params;
    if matches!(
        refused.code,
        Code::UsageHistoryForbidden | Code::UsageHistorySearchForbidden
    ) {
        let check = match target {
            // The name of the resource has the port, as in the path of the request.
            Some(target) => CanICheck {
                verb: "get".to_string(),
                resource: format!("services/{}:{}", target.service, target.port),
                namespace: Some(target.namespace.clone()),
            },
            None => CanICheck {
                verb: "list".to_string(),
                resource: "services".to_string(),
                namespace: None,
            },
        };
        if let Some(command) = check.command_line(Some(&session.context)) {
            let command = match target {
                Some(_) => {
                    command.replacen(" --namespace=", " --subresource=proxy --namespace=", 1)
                }
                None => command,
            };
            params.insert(param::COMMAND.to_string(), command);
        }
        if let Some(user) = &session.user {
            params.insert(param::USER.to_string(), user.clone());
        }
    }
    (refused.code, params)
}
