//! The `POST` of an object to create, on the `kd-io` thread: its dry run, then the real one
//! once the popup is confirmed ([`kd_core::create::send_create`]: one request, no retry).
//!
//! Each answer writes exactly one log line: the context, kind, namespace, name, whether it
//! was the dry run, the status and the code; never the object, a body or a server message.
//! A 403 gets the `kubectl auth can-i create` command and the user.

use std::sync::Arc;

use crossbeam_channel::Sender;
use kd_api::Code;
use kd_api::text::display_safe;
use kd_core::create::{CreateOutcome, send_create};
use tokio::task::JoinHandle;

use super::create_target::CreateTarget;
use super::protected_io::add_can_i;
use super::{ClusterSession, EngineInput};
use crate::protected::{EditResult, ProtectedInput};

/// Sends the `POST` of `target` and answers it: [`ProtectedInput::EditCheck`] for a dry
/// run, [`ProtectedInput::Write`] for the real one.
pub(super) fn create(
    inputs: Sender<EngineInput>,
    id: u64,
    target: Arc<CreateTarget>,
    session: ClusterSession,
    dry_run: bool,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let shown = &target.shown;
        let outcome = send_create(&*session.transport, &target.request(dry_run)).await;
        let (status, result) = match outcome {
            CreateOutcome::Accepted { status } => (Some(status), EditResult::Accepted),
            CreateOutcome::Failed {
                code,
                mut params,
                status,
                causes,
            } => {
                if code == Code::CreateForbidden {
                    add_can_i(
                        &mut params,
                        "create",
                        &target.group,
                        &target.plural,
                        shown.namespace.as_deref(),
                        &session,
                    );
                }
                let result = EditResult::Failed {
                    code,
                    params,
                    causes,
                };
                (status, result)
            }
        };
        let code = match &result {
            EditResult::Accepted => "ok",
            EditResult::Failed { code, .. } => code.as_str(),
        };
        tracing::info!(
            context = %display_safe(&session.context),
            kind = %display_safe(&shown.kind_name),
            namespace = shown.namespace.as_deref(),
            name = %display_safe(&shown.name),
            dry_run,
            status = ?status,
            code = %code,
            "create answered"
        );
        let input = if dry_run {
            ProtectedInput::EditCheck { id, result }
        } else {
            ProtectedInput::Write { id, result }
        };
        let _ = inputs.send(EngineInput::Protected(input));
    })
}
