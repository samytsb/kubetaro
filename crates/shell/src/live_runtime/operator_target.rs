//! What the refresh, the sync and the rollback of an Argo CD Application, the resync of an
//! ExternalSecret, the renewal of a Certificate, an order to a Rollout of Argo Rollouts, and
//! a finalizer taken away need before their popup opens. Private: it reads the engine and the generic browser. Nothing here sends a
//! request (what a sync, a rollback or a finalizer does is read next, by the I/O side, while
//! its popup is open).
//!
//! - The kind comes from discovery ([`KindHost::kind_of_key`]). An unknown kind, a kind the
//!   action does not apply to, a scope that does not match the key, or a name that cannot
//!   go in the path of the request is `protected.invalid_target`.
//! - The uid comes from where a delete reads it ([`super::delete_target::uid_of`]): the
//!   ExternalSecrets are in the engine, the other two in the generic browser. Without one
//!   the answer is `protected.uid_unknown`: nothing is sent.
//! - The note of a resync: an ExternalSecret with no periodic refresh, as the engine holds
//!   it, may not listen to the request.

use kd_api::codes::param;
use kd_api::protected::{ProtectedAction, WriteNote};
use kd_api::{Code, ObjectKey, Params};
use kd_core::engine::Engine;

use super::delete_target;
use super::held_index::HeldIndex;
use super::write_target::WriteTarget;
use crate::kinds::KindHost;

/// Whether `action` is one an operator carries out (the rollback of a Deployment is not:
/// Kubernetes does it), or a finalizer taken away: its target comes from here, not from
/// [`super::write_target`].
pub(crate) fn is_operator_action(action: &ProtectedAction) -> bool {
    matches!(
        action,
        ProtectedAction::Refresh { .. }
            | ProtectedAction::Sync { .. }
            | ProtectedAction::Resync { .. }
            | ProtectedAction::Renew { .. }
            | ProtectedAction::RollBackApplication { .. }
            | ProtectedAction::RemoveFinalizer { .. }
            | ProtectedAction::OrderRollout { .. }
            | ProtectedAction::OrderPolicy { .. }
    )
}

/// The target of `action`, or why there is none (a code and its params). `read`: the uid a
/// page read itself.
pub(crate) fn resolve(
    engine: &Engine,
    kinds: &KindHost,
    action: &ProtectedAction,
    read: Option<String>,
) -> Result<WriteTarget, (Code, Params)> {
    let held = HeldIndex::of(kinds, [action.object()]).with_uid(read);
    resolve_in(engine, kinds, action, &held)
}

/// [`resolve`], for an object of an index already built (a group reads the rows once for
/// all of its objects).
pub(super) fn resolve_in(
    engine: &Engine,
    kinds: &KindHost,
    action: &ProtectedAction,
    held: &HeldIndex<'_>,
) -> Result<WriteTarget, (Code, Params)> {
    let object = action.object();
    let applies = is_operator_action(action) && action.has_valid_target();
    let Some(kind) = kinds
        .kind_of_key(object)
        .filter(|kind| applies && kind.namespaced == object.namespace.is_some())
    else {
        return Err(refused(object));
    };
    let mut target = WriteTarget {
        group: kind.group.clone(),
        version: kind.version.clone(),
        plural: kind.plural.clone(),
        namespace: object.namespace.clone(),
        name: object.name.clone(),
        kind_name: kind.name.clone(),
        uid: String::new(),
        replicas: None,
        job: None,
        sync: None,
        rollback: None,
        application: None,
        finalizer: None,
        rollout: None,
        policy: None,
        notes: Vec::new(),
    };
    if target.object().path().is_none() {
        return Err((Code::ProtectedInvalidTarget, params(&kind.name, object)));
    }
    let Some(uid) = delete_target::uid_of(engine, kinds, object, held) else {
        return Err((Code::ProtectedUidUnknown, params(&kind.name, object)));
    };
    target.uid = uid;
    let no_periodic_refresh = matches!(action, ProtectedAction::Resync { .. })
        && engine
            .state()
            .external_secrets
            .get(object)
            .is_some_and(|held| held.refresh_interval_ms == Some(0));
    if no_periodic_refresh {
        target.notes.push(WriteNote::NoPeriodicRefresh);
    }
    Ok(target)
}

/// Why an action that does not apply to `object` has no target.
pub(crate) fn refused(object: &ObjectKey) -> (Code, Params) {
    (
        Code::ProtectedInvalidTarget,
        params(object.kind.as_str(), object),
    )
}

/// The `kind`, `namespace` and `name` of a refusal.
fn params(kind_name: &str, object: &ObjectKey) -> Params {
    let mut params = Params::from([
        (param::KIND.to_string(), kind_name.to_string()),
        (param::NAME.to_string(), object.name.clone()),
    ]);
    if let Some(namespace) = &object.namespace {
        params.insert(param::NAMESPACE.to_string(), namespace.clone());
    }
    params
}
