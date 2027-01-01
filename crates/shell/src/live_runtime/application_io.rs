//! The rollback of an Argo CD Application, on the `kd-io` thread: the read that fills its
//! popup ([`rollback_read`]) and the answer of the confirmed one ([`rollback_answer`]).
//! `protected_io` runs them like the other writes. The sources the request carries never
//! go in a log line nor in an answer: they can hold a password ([`kd_core::application`]).

use kd_api::application::ApplicationRollback;
use kd_api::{Code, Params};
use kd_core::application::read_rollback;
use kd_core::confirmed::{Refused, WriteStep};

use super::ClusterSession;
use super::protected_io::add_can_i;
use super::write_target::WriteTarget;
use crate::protected::EditResult;

/// Reads what going back to `version` does to the Application of `target`, for its popup.
pub(super) async fn rollback_read(
    target: &WriteTarget,
    version: u64,
    session: &ClusterSession,
) -> (Option<u16>, Result<ApplicationRollback, (Code, Params)>) {
    match read_rollback(&*session.transport, &target.object(), version).await {
        Ok(facts) => (None, Ok(facts)),
        Err(refused) => {
            let (status, code, params) = refusal(refused, target, session);
            (status, Err((code, params)))
        }
    }
}

/// The answer of a confirmed rollback of the Application of `target`.
pub(super) fn rollback_answer(
    outcome: Result<u16, Refused>,
    target: &WriteTarget,
    session: &ClusterSession,
) -> (Option<u16>, EditResult) {
    match outcome {
        Ok(status) => (Some(status), EditResult::Accepted),
        Err(mut refused) => {
            let causes = std::mem::take(&mut refused.causes);
            let (status, code, params) = refusal(refused, target, session);
            (
                status,
                EditResult::Failed {
                    code,
                    params,
                    causes,
                },
            )
        }
    }
}

/// The status, the code and the parameters of `refused`, with the command and the user of
/// a 403.
fn refusal(
    refused: Refused,
    target: &WriteTarget,
    session: &ClusterSession,
) -> (Option<u16>, Code, Params) {
    let mut params = refused.params;
    if matches!(refused.code, Code::ReadForbidden | Code::WriteForbidden) {
        let verb = match refused.step {
            WriteStep::Read | WriteStep::List => "get",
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
    }
    (refused.status, refused.code, params)
}
