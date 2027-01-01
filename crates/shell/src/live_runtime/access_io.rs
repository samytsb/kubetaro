//! The reading of the roles and the bindings on the `kd-io` thread ([`AccessTasks`]).
//!
//! - It runs as a tokio task over the session transport (`kd_core::access_rights::read`);
//!   what it read goes to the engine thread as [`EngineInput::Access`]. One at a time: a
//!   newer one, `Cancel` or the end of the session aborts it. Outside a session nothing is
//!   read and nothing is answered: the engine thread asks again once connected.
//! - A 403 gets the `kubectl auth can-i` command of the list refused, and the user.
//! - The log has how many lists are missing, never a name.

use crossbeam_channel::Sender;
use kd_api::Code;
use kd_api::codes::param;
use kd_core::access_rights::read;
use kd_core::identity::CanICheck;
use tokio::task::AbortHandle;

use super::cut::Line;
use super::{ClusterSession, EngineInput};
use crate::access::{AccessInput, AccessTask};

/// The reading in flight.
pub(super) struct AccessTasks {
    inputs: Sender<EngineInput>,
    read: Option<AbortHandle>,
}

impl AccessTasks {
    /// Nothing in flight.
    pub(super) fn new(inputs: Sender<EngineInput>) -> Self {
        AccessTasks { inputs, read: None }
    }

    /// Runs one task. `session` is the connected session, if any.
    pub(super) fn execute(&mut self, task: AccessTask, session: Option<&ClusterSession>) {
        self.cancel();
        let AccessTask::Read { id, namespaces } = task else {
            return;
        };
        let Some(session) = session.cloned() else {
            return;
        };
        let inputs = self.inputs.clone();
        let running = tokio::spawn(async move {
            let line = Line::of(&session);
            let mut reading = read(&line, &namespaces).await;
            for gap in &mut reading.gaps {
                if gap.code != Code::AccessForbidden {
                    continue;
                }
                let check = CanICheck {
                    verb: "list".to_string(),
                    resource: format!("{}.rbac.authorization.k8s.io", gap.list.plural()),
                    namespace: None,
                };
                if let Some(command) = check.command_line(Some(&session.context)) {
                    gap.params.insert(param::COMMAND.to_string(), command);
                }
                if let Some(user) = &session.user {
                    gap.params.insert(param::USER.to_string(), user.clone());
                }
            }
            tracing::debug!(missing = reading.gaps.len(), "roles and bindings read");
            let _ = inputs.send(line.tells(EngineInput::Access(AccessInput { id, reading })));
        });
        self.read = Some(running.abort_handle());
    }

    /// Aborts what is in flight (its connections close; its answer never comes).
    pub(super) fn cancel(&mut self) {
        if let Some(read) = self.read.take() {
            read.abort();
        }
    }
}

impl Drop for AccessTasks {
    fn drop(&mut self) {
        self.cancel();
    }
}
