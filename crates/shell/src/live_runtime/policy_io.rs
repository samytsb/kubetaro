//! The changes of a rule of Kyverno or of Gatekeeper ([`ProtectedAction::OrderPolicy`]): the
//! target on the engine thread, the read of the popup and the one request on the `kd-io` thread
//! (`kd_core::compliance`). Private.
//!
//! - A kind is a rule by its group and its name, as discovery gives them: Gatekeeper makes a
//!   kind for each of its models.
//! - The uid comes from where any other action reads it, then from the rules the page read:
//!   an exception is made from the list of who breaks a rule, where the rule is not open.
//! - A 403 gets the `kubectl auth can-i` command of what was refused: a new exception is an
//!   object of its own.
//!
//! [`ProtectedAction::OrderPolicy`]: kd_api::ProtectedAction::OrderPolicy

use kd_api::compliance::{PolicyFacts, PolicyFamily, PolicyMode, PolicyOrder, is_policy};
use kd_api::protected::ProtectedAction;
use kd_api::{Code, Params};
use kd_core::compliance::{OrderContext, PolicyKinds, read_order, send_order};
use kd_core::confirmed::{Refused, WriteStep};
use kd_core::engine::Engine;

use super::protected_io::add_can_i;
use super::write_target::WriteTarget;
use super::{ClusterSession, operator_target};
use crate::compliance::ComplianceHost;
use crate::kinds::KindHost;
use crate::protected::EditResult;

/// What a change of a rule needs, and what its popup said.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct PolicyWrite {
    /// What the cluster serves and where the engine runs.
    pub(crate) context: OrderContext,
    /// What the popup says, once the rule is read.
    pub(crate) shown: Option<PolicyFacts>,
}

/// The target of `action`, or why there is none (a code and its params).
pub(crate) fn target(
    engine: &Engine,
    kinds: &KindHost,
    rules: &ComplianceHost,
    action: &ProtectedAction,
) -> Result<WriteTarget, (Code, Params)> {
    let object = action.object();
    let family = kinds
        .kind_of_key(object)
        .filter(|kind| is_policy(&kind.group, &kind.plural))
        .and_then(|kind| PolicyFamily::of_group(&kind.group))
        .ok_or_else(|| operator_target::refused(object))?;
    let read = rules.uid_of(object);
    let mut target = operator_target::resolve(engine, kinds, action, read)?;
    let served = PolicyKinds::of(kinds.kinds());
    target.policy = Some(Box::new(PolicyWrite {
        context: OrderContext {
            exceptions: served.exception_version(family).map(str::to_string),
            engine_namespace: rules.engine_namespace(family.tool()).map(str::to_string),
        },
        shown: None,
    }));
    Ok(target)
}

/// The word of the log for `order`.
pub(super) fn verb(order: &PolicyOrder) -> &'static str {
    match order {
        PolicyOrder::SetMode { mode } => match mode {
            PolicyMode::Block => "rule set to block",
            PolicyMode::Warn => "rule set to warn",
            PolicyMode::Observe => "rule set to observe",
        },
        PolicyOrder::Except { .. } => "exception of a rule",
        PolicyOrder::Unexcept { .. } => "end of an exception of a rule",
    }
}

/// Reads what `order` does to the rule of `target`, for its popup.
pub(super) async fn order_read(
    target: &WriteTarget,
    order: &PolicyOrder,
    session: &ClusterSession,
) -> (Option<u16>, Result<PolicyFacts, (Code, Params)>) {
    let context = target
        .policy
        .as_deref()
        .cloned()
        .unwrap_or_default()
        .context;
    match read_order(&*session.transport, &target.object(), order, &context).await {
        Ok(facts) => (None, Ok(facts)),
        Err(refused) => {
            let status = refused.status;
            (status, Err(refusal(refused, None, target, session)))
        }
    }
}

/// Sends the confirmed `order`, and its answer.
pub(super) async fn order_send(
    target: &WriteTarget,
    order: &PolicyOrder,
    write: &PolicyWrite,
    session: &ClusterSession,
) -> (Option<u16>, EditResult) {
    let Some(shown) = &write.shown else {
        let failed = EditResult::Failed {
            code: Code::ProtectedRequestStale,
            params: Params::new(),
            causes: Vec::new(),
        };
        return (None, failed);
    };
    let sent = send_order(
        &*session.transport,
        &target.object(),
        order,
        &write.context,
        shown,
    )
    .await;
    match sent {
        Ok(status) => (Some(status), EditResult::Accepted),
        Err(mut refused) => {
            let status = refused.status;
            let causes = std::mem::take(&mut refused.causes);
            let (code, params) = refusal(refused, Some(shown), target, session);
            let failed = EditResult::Failed {
                code,
                params,
                causes,
            };
            (status, failed)
        }
    }
}

/// The code and the parameters of `refused`, with the command and the user of a 403.
fn refusal(
    refused: Refused,
    shown: Option<&PolicyFacts>,
    target: &WriteTarget,
    session: &ClusterSession,
) -> (Code, Params) {
    let mut params = refused.params;
    if matches!(refused.code, Code::ReadForbidden | Code::WriteForbidden) {
        let created = shown
            .and_then(|facts| facts.creates.as_ref())
            .filter(|_| refused.step == WriteStep::Write);
        let namespace = target.namespace.as_deref();
        let (verb, group, plural, namespace) = match (created, refused.step) {
            (Some(new), _) => (
                "create",
                new.group.as_str(),
                kd_api::compliance::KYVERNO_EXCEPTIONS,
                Some(new.namespace.as_str()),
            ),
            (None, WriteStep::Write) => {
                ("patch", target.group.as_str(), &*target.plural, namespace)
            }
            (None, _) => ("get", target.group.as_str(), &*target.plural, namespace),
        };
        add_can_i(&mut params, verb, group, plural, namespace, session);
    }
    (refused.code, params)
}
