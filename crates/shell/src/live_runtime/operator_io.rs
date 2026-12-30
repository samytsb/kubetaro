//! The requests an operator carries out, on the `kd-io` thread: what each confirmed action
//! sends ([`change_of`]), its answer ([`answer`]), and the read that fills the popup of a
//! sync ([`sync_read`]). `protected_io` runs them like the other writes: one task each,
//! never cancelled once confirmed, one log line per answer.

use kd_api::codes::param;
use kd_api::protected::{ProtectedAction, SyncFacts};
use kd_api::{Code, Params};
use kd_core::confirmed::{Refused, WriteStep};
use kd_core::operate::{OperatorChange, read_sync};

use super::ClusterSession;
use super::protected_io::add_can_i;
use super::write_target::WriteTarget;
use crate::clock::system_now;
use crate::protected::EditResult;

/// The verb of the log line of `action` and what it asks of the operator of `target`;
/// `None` for another action. A resync and a renewal take the time of the host now. A sync
/// names `user`, whom Argo CD shows in the history of the Application, and the revisions
/// its popup showed.
pub(super) fn change_of(
    action: &ProtectedAction,
    target: &WriteTarget,
    user: Option<&str>,
) -> Option<(&'static str, OperatorChange)> {
    Some(match action {
        ProtectedAction::Refresh { hard, .. } => (
            if *hard { "hard refresh" } else { "refresh" },
            OperatorChange::Refresh { hard: *hard },
        ),
        ProtectedAction::Sync { prune, .. } => (
            if *prune { "sync with prune" } else { "sync" },
            OperatorChange::Sync {
                prune: *prune,
                user: user.unwrap_or_default().to_string(),
                shown: target.sync.as_ref().map(|facts| {
                    facts
                        .sources
                        .iter()
                        .map(|source| source.target.clone())
                        .collect()
                }),
            },
        ),
        ProtectedAction::Resync { .. } => ("resync", OperatorChange::Resync { at: system_now() }),
        ProtectedAction::Renew { .. } => ("renew", OperatorChange::Renew { at: system_now() }),
        _ => return None,
    })
}

/// The answer of `change`: a 403 gets the `kubectl auth can-i` command of the request
/// refused, and the user.
pub(super) fn answer(
    outcome: Result<u16, Refused>,
    change: &OperatorChange,
    target: &WriteTarget,
    session: &ClusterSession,
) -> (Option<u16>, EditResult) {
    match outcome {
        Ok(status) => (Some(status), EditResult::Accepted),
        Err(refused) => {
            let (status, code, params) = refusal(refused.clone(), change, target, session);
            (
                status,
                EditResult::Failed {
                    code,
                    params,
                    causes: refused.causes,
                },
            )
        }
    }
}

/// The status, the code and the parameters of `refused`, with the command and the user of
/// a 403: `get` for a read, `patch` for a change, and for a renewal `update` of the
/// `status` subresource.
fn refusal(
    refused: Refused,
    change: &OperatorChange,
    target: &WriteTarget,
    session: &ClusterSession,
) -> (Option<u16>, Code, Params) {
    let mut params = refused.params;
    if matches!(refused.code, Code::ReadForbidden | Code::WriteForbidden) {
        let renewal = matches!(change, OperatorChange::Renew { .. });
        let verb = match refused.step {
            WriteStep::Read | WriteStep::List => "get",
            WriteStep::Write if renewal => "update",
            WriteStep::Write => "patch",
        };
        add_can_i(
            &mut params,
            verb,
            &target.group,
            &target.plural,
            target.namespace.as_deref(),
            session,
        );
        if renewal
            && refused.step == WriteStep::Write
            && let Some(command) = params.get_mut(param::COMMAND)
        {
            *command = command.replacen(" --namespace=", " --subresource=status --namespace=", 1);
        }
    }
    (refused.status, refused.code, params)
}

/// Reads the Application of `target` for the popup of its sync.
pub(super) async fn sync_read(
    target: &WriteTarget,
    session: &ClusterSession,
) -> (Option<u16>, Result<SyncFacts, (Code, Params)>) {
    let change = OperatorChange::Sync {
        prune: false,
        user: String::new(),
        shown: None,
    };
    match read_sync(&*session.transport, &target.object()).await {
        Ok(facts) => (None, Ok(facts)),
        Err(refused) => {
            let (status, code, params) = refusal(refused, &change, target, session);
            (status, Err((code, params)))
        }
    }
}
