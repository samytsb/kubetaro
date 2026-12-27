//! The readings of the page "Right-sizing" on the `kd-io` thread ([`SizingTasks`]).
//!
//! - A group of namespaces runs as a tokio task over the session transport
//!   (`kd_core::sizing::read_group`, with the autoscalers beside the first one), the unfolded
//!   workload as another (`kd_core::sizing::read_template`). What they read goes to the engine
//!   thread as [`EngineInput::Sizing`]. One of each at a time: a newer one, `Cancel` or the end
//!   of the session aborts it. Outside a session nothing is read and nothing is answered: the
//!   engine thread asks again once connected.
//! - A 403 gets the `kubectl auth can-i` command of the request refused, and the user.
//! - The log has the outcome, never a query, a name or a number that was used.

use crossbeam_channel::Sender;
use kd_api::Code;
use kd_api::codes::param;
use kd_api::sizing::SizingFailure;
use kd_core::identity::CanICheck;
use kd_core::sizing::{read_group, read_scalers, read_template};
use tokio::task::AbortHandle;

use super::cut::Line;
use super::usage_history_io::refusal;
use super::{ClusterSession, EngineInput};
use crate::clock::system_now;
use crate::reach::is_cut;
use crate::sizing::{SizingInput, SizingTask};

/// The readings in flight.
pub(super) struct SizingTasks {
    inputs: Sender<EngineInput>,
    group: Option<AbortHandle>,
    workload: Option<AbortHandle>,
}

impl SizingTasks {
    /// Nothing in flight.
    pub(super) fn new(inputs: Sender<EngineInput>) -> Self {
        SizingTasks {
            inputs,
            group: None,
            workload: None,
        }
    }

    /// Runs one task. `session` is the connected session, if any.
    pub(super) fn execute(&mut self, task: SizingTask, session: Option<&ClusterSession>) {
        let slot = match &task {
            SizingTask::Read { .. } => &mut self.group,
            SizingTask::Open { .. } => &mut self.workload,
            SizingTask::Cancel => {
                self.cancel();
                return;
            }
        };
        if let Some(before) = slot.take() {
            before.abort();
        }
        let Some(session) = session.cloned() else {
            return;
        };
        let inputs = self.inputs.clone();
        let running = tokio::spawn(async move {
            if let Some(input) = run(task, &session).await {
                let _ = inputs.send(input);
            }
        });
        *slot = Some(running.abort_handle());
    }

    /// Aborts what is in flight (its connections close; its answers never come).
    pub(super) fn cancel(&mut self) {
        for task in [self.group.take(), self.workload.take()]
            .into_iter()
            .flatten()
        {
            task.abort();
        }
    }
}

impl Drop for SizingTasks {
    fn drop(&mut self) {
        self.cancel();
    }
}

async fn run(task: SizingTask, session: &ClusterSession) -> Option<EngineInput> {
    let line = Line::of(session);
    match task {
        SizingTask::Read {
            id,
            target,
            namespaces,
            scalers,
        } => {
            let transport = &*session.transport;
            let listed = async {
                match &scalers {
                    Some(versions) => Some(read_scalers(&line, versions).await),
                    None => None,
                }
            };
            let (mut scalers, read) = tokio::join!(
                listed,
                read_group(transport, &target, &namespaces, system_now()),
            );
            for gap in scalers.iter_mut().flat_map(|found| &mut found.gaps) {
                name_the_right(gap, session);
            }
            let result = read.map_err(|refused| {
                let (code, params) = refusal(refused, Some(&target), session);
                SizingFailure { code, params }
            });
            tracing::debug!(
                namespaces = namespaces.len(),
                code = result
                    .as_ref()
                    .map_or_else(|failure| failure.code.as_str(), |_| "ok"),
                "usage of the workloads read"
            );
            let cut = (result.as_ref()).is_err_and(|failure| is_cut(failure.code));
            if result.is_ok() {
                line.note_answer();
            }
            let input = EngineInput::Sizing(SizingInput::Group {
                id,
                scalers,
                result,
            });
            // The Prometheus may break off by itself: the code of its failure tells.
            Some(if cut {
                EngineInput::Cut(Box::new(input))
            } else {
                line.tells(input)
            })
        }
        SizingTask::Open { id, kind, key } => {
            let result = read_template(&line, kind, &key).await;
            tracing::debug!(read = result.is_ok(), "workload read for its requests");
            Some(line.tells(EngineInput::Sizing(SizingInput::Workload { id, result })))
        }
        SizingTask::Cancel => None,
    }
}

/// Adds the `kubectl auth can-i` command and the user to the list of autoscalers a 403 refused.
fn name_the_right(gap: &mut SizingFailure, session: &ClusterSession) {
    if gap.code != Code::AccessForbidden {
        return;
    }
    let vertical = gap
        .params
        .get(param::KIND)
        .is_some_and(|kind| kind.starts_with("Vertical"));
    let check = CanICheck {
        verb: "list".to_string(),
        resource: if vertical {
            "verticalpodautoscalers.autoscaling.k8s.io".to_string()
        } else {
            "horizontalpodautoscalers.autoscaling".to_string()
        },
        namespace: None,
    };
    if let Some(command) = check.command_line(Some(&session.context)) {
        gap.params.insert(param::COMMAND.to_string(), command);
    }
    if let Some(user) = &session.user {
        gap.params.insert(param::USER.to_string(), user.clone());
    }
}
