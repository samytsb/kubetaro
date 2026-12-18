//! What an edit needs before its dry run: the kind of the object, the object its YAML
//! tab showed, and the patch of the draft. Private: it reads the generic browser and
//! kd-core.
//!
//! - The kind comes from discovery ([`KindHost::kind_of_key`]); an unknown kind, a
//!   scope that does not match the key, a group that is not the one of the object read,
//!   or a name, namespace, group, version or plural that cannot go in the path of the
//!   request is `protected.invalid_target`.
//! - The object read is the [`EditBase`] the detail host keeps for the last YAML tab it
//!   answered (`crate::detail::DetailHost::edit_base`); without one the answer is
//!   `edit.not_read`. The patch goes to the version that was read.
//! - The draft is planned by [`kd_core::edit::plan_edit`]: its refusals keep their code
//!   (`edit.*`, `detail.too_large`), with the kind, the namespace and the name.

use kd_api::codes::param;
use kd_api::edit::EditDraft;
use kd_api::{Code, ObjectKey, Params};
use kd_core::edit::{EditBase, EditPlan, EditRequest, plan_edit};
use serde_json::Value;

use crate::kinds::KindHost;

/// The object an edit sends its two requests for, and its patch, as the popup shows
/// them. `Debug` prints no value of the patch ([`EditPlan`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EditTarget {
    /// API group, empty for the core group.
    pub(crate) group: String,
    /// The version the YAML was read with.
    pub(crate) version: String,
    /// The plural name in URLs.
    pub(crate) plural: String,
    /// The namespace of the object.
    pub(crate) namespace: Option<String>,
    /// The name of the object.
    pub(crate) name: String,
    /// The Kubernetes kind (`Deployment`), never translated.
    pub(crate) kind_name: String,
    /// The uid of the object read (in the patch, and in the popup).
    pub(crate) uid: String,
    /// The resourceVersion of the object read (in the patch: the lock).
    pub(crate) resource_version: String,
    /// Whether the object is a Secret: its answers keep no message.
    pub(crate) secret: bool,
    /// The merge patch and the changed paths.
    pub(crate) plan: EditPlan,
}

impl EditTarget {
    /// The `PATCH` of this edit: the dry run, or the real one.
    pub(crate) fn request(&self, dry_run: bool) -> EditRequest {
        EditRequest {
            group: self.group.clone(),
            version: self.version.clone(),
            plural: self.plural.clone(),
            namespace: self.namespace.clone(),
            name: self.name.clone(),
            kind_name: self.kind_name.clone(),
            secret: self.secret,
            dry_run,
            patch: self.plan.patch.clone(),
        }
    }
}

/// The target of an edit of `object` with `draft`, compared with `base` (the object its
/// YAML tab showed), or why there is none (a code and its params).
pub(crate) fn resolve(
    kinds: &KindHost,
    base: Option<&EditBase>,
    object: &ObjectKey,
    draft: &EditDraft,
) -> Result<EditTarget, (Code, Params)> {
    let Some(kind) = kinds
        .kind_of_key(object)
        .filter(|kind| kind.namespaced == object.namespace.is_some())
    else {
        return Err((
            Code::ProtectedInvalidTarget,
            params(object.kind.as_str(), object),
        ));
    };
    let Some(base) = base else {
        return Err((Code::EditNotRead, params(&kind.name, object)));
    };
    // The patch goes to the version that was read, in the group of the kind.
    let Some((group, version)) = base
        .group_version()
        .filter(|(group, _)| *group == kind.group)
    else {
        return Err((Code::ProtectedInvalidTarget, params(&kind.name, object)));
    };
    let (Some(uid), Some(resource_version)) = (base.uid(), base.resource_version()) else {
        return Err((Code::EditNotRead, params(&kind.name, object)));
    };
    let mut target = EditTarget {
        group,
        version,
        plural: kind.plural.clone(),
        namespace: object.namespace.clone(),
        name: object.name.clone(),
        kind_name: kind.name.clone(),
        uid: uid.to_string(),
        resource_version: resource_version.to_string(),
        secret: base.is_secret() || kind.is_secret(),
        plan: EditPlan {
            patch: Value::Null,
            changes: Vec::new(),
            more: 0,
        },
    };
    // A name or a namespace that cannot go in the path is refused before anything.
    if target.request(true).build().is_none() {
        return Err((Code::ProtectedInvalidTarget, params(&kind.name, object)));
    }
    target.plan = plan_edit(base, draft.as_str()).map_err(|refusal| {
        let mut all = params(&kind.name, object);
        all.extend(refusal.params);
        (refusal.code, all)
    })?;
    Ok(target)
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
