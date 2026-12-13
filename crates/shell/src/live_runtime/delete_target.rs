//! What a delete request needs before its popup opens: the kind of the object, its
//! uid, and what deleting it does. Private: it reads the engine and the generic browser.
//!
//! - The kind comes from discovery ([`KindHost::kind_of_key`]); an unknown kind, a
//!   scope that does not match the key, or a name, namespace, group, version or plural
//!   that cannot go in the path of the request is `protected.invalid_target`.
//! - The uid comes from the open generic detail (`/metadata/uid`), then the engine
//!   [`kd_core::model::State`], then the rows of the running generic tables. Without
//!   one the answer is `delete.uid_unknown`: nothing is sent (its detail reads it).
//! - The consequences, in display order: a Namespace, a CustomResourceDefinition, a
//!   controller owner that recreates it, the objects it owns that the app holds.

use std::collections::BTreeSet;

use kd_api::codes::param;
use kd_api::protected::DeleteConsequence;
use kd_api::resources::{OwnerLink, ResourceKind};
use kd_api::{Code, Kind, ObjectKey, Params};
use kd_core::delete::DeleteRequest;
use kd_core::engine::Engine;
use kd_core::kinds::ESO_GROUP;
use kd_core::model::Uid;
use serde_json::Value;

use crate::kinds::KindHost;

/// The group of the CustomResourceDefinitions.
const CRD_GROUP: &str = "apiextensions.k8s.io";

/// The plural of the CustomResourceDefinitions.
const CRD_PLURAL: &str = "customresourcedefinitions";

/// The kinds that own objects by design: with none held, the popup still says that
/// what they own goes too (without a count).
const OWNER_KINDS: [(&str, &str); 7] = [
    ("apps", "deployments"),
    ("apps", "replicasets"),
    ("apps", "statefulsets"),
    ("apps", "daemonsets"),
    ("batch", "jobs"),
    ("batch", "cronjobs"),
    (ESO_GROUP, "externalsecrets"),
];

/// The object a confirmed delete sends its one request for, as the popup showed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DeleteTarget {
    /// API group, empty for the core group.
    pub(crate) group: String,
    /// The preferred version.
    pub(crate) version: String,
    /// The plural name in URLs.
    pub(crate) plural: String,
    /// Whether objects of the kind live in a namespace.
    pub(crate) namespaced: bool,
    /// The namespace of the object.
    pub(crate) namespace: Option<String>,
    /// The name of the object.
    pub(crate) name: String,
    /// The uid the popup showed (the precondition of the request).
    pub(crate) uid: String,
    /// The Kubernetes kind (`Deployment`), never translated.
    pub(crate) kind_name: String,
    /// What deleting it does.
    pub(crate) consequences: Vec<DeleteConsequence>,
}

/// The target of a delete of `object`, or why there is none (a code and its params).
pub(crate) fn resolve(
    engine: &Engine,
    kinds: &KindHost,
    object: &ObjectKey,
) -> Result<DeleteTarget, (Code, Params)> {
    let Some(kind) = kinds
        .kind_of_key(object)
        .filter(|kind| kind.namespaced == object.namespace.is_some())
    else {
        return Err((
            Code::ProtectedInvalidTarget,
            params(object.kind.as_str(), object),
        ));
    };
    // A name or a namespace that cannot go in the path (a `system:` ClusterRole) is
    // refused before the popup opens, not after its confirmation.
    let sendable = DeleteRequest {
        group: kind.group.clone(),
        version: kind.version.clone(),
        plural: kind.plural.clone(),
        namespace: object.namespace.clone(),
        name: object.name.clone(),
        uid: String::new(),
        kind_name: kind.name.clone(),
    }
    .build()
    .is_some();
    if !sendable {
        return Err((Code::ProtectedInvalidTarget, params(&kind.name, object)));
    }
    let detail = kinds.detail_object(object);
    let meta = engine
        .state()
        .meta(object)
        .filter(|meta| meta.uid != Uid::NIL);
    let row = kinds
        .held_rows()
        .map(|(_, row)| row)
        .find(|row| &row.key == object && row.uid.as_deref().is_some_and(|uid| !uid.is_empty()));
    let uid = detail
        .and_then(|object| object.pointer("/metadata/uid"))
        .and_then(Value::as_str)
        .filter(|uid| !uid.is_empty())
        .map(str::to_string)
        .or_else(|| meta.map(|meta| meta.uid.to_string()))
        .or_else(|| row.and_then(|row| row.uid.clone()));
    let Some(uid) = uid else {
        return Err((Code::DeleteUidUnknown, params(&kind.name, object)));
    };
    let controller = meta
        .and_then(|meta| {
            meta.owner_references
                .iter()
                .find(|owner| owner.controller)
                .map(|owner| (owner.kind.to_string(), owner.name.to_string()))
        })
        .or_else(|| {
            row.and_then(|row| {
                row.owners
                    .iter()
                    .find(|owner| owner.controller)
                    .map(|owner| (owner.kind.clone(), owner.name.clone()))
            })
        })
        .or_else(|| detail.and_then(detail_controller));
    let mut consequences = Vec::new();
    if kind.group.is_empty() && kind.plural == "namespaces" {
        consequences.push(DeleteConsequence::Namespace {
            name: object.name.clone(),
        });
    }
    if kind.group == CRD_GROUP && kind.plural == CRD_PLURAL {
        let defined = kinds
            .kinds()
            .kinds
            .iter()
            .find(|candidate| format!("{}.{}", candidate.plural, candidate.group) == object.name)
            .map_or_else(|| object.name.clone(), |candidate| candidate.name.clone());
        consequences.push(DeleteConsequence::Definition { kind: defined });
    }
    if let Some((owner_kind, owner_name)) = controller {
        consequences.push(DeleteConsequence::Recreated {
            owner_kind,
            owner_name,
        });
    }
    let known = dependents(engine, kinds, &uid);
    if known > 0 {
        consequences.push(DeleteConsequence::Dependents {
            known: Some(u32::try_from(known).unwrap_or(u32::MAX)),
        });
    } else if owns_by_design(&kind) {
        consequences.push(DeleteConsequence::Dependents { known: None });
    }
    Ok(DeleteTarget {
        group: kind.group.clone(),
        version: kind.version.clone(),
        plural: kind.plural.clone(),
        namespaced: kind.namespaced,
        namespace: object.namespace.clone(),
        name: object.name.clone(),
        uid,
        kind_name: kind.name.clone(),
        consequences,
    })
}

impl DeleteTarget {
    /// The one request of a confirmed delete, with the uid the popup showed.
    pub(crate) fn request(&self) -> DeleteRequest {
        DeleteRequest {
            group: self.group.clone(),
            version: self.version.clone(),
            plural: self.plural.clone(),
            namespace: self.namespace.clone(),
            name: self.name.clone(),
            uid: self.uid.clone(),
            kind_name: self.kind_name.clone(),
        }
    }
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

/// The controller owner in the `ownerReferences` of an object read by its detail.
fn detail_controller(object: &Value) -> Option<(String, String)> {
    let owners = object.pointer("/metadata/ownerReferences")?.as_array()?;
    owners.iter().find_map(|owner| {
        if owner.get("controller").and_then(Value::as_bool) != Some(true) {
            return None;
        }
        let kind = owner.get("kind")?.as_str()?;
        let name = owner.get("name")?.as_str()?;
        Some((kind.to_string(), name.to_string()))
    })
}

/// How many objects the app holds whose `ownerReferences` carry `uid`: the engine Pods
/// and Secrets, and the rows of the running generic tables (each object once).
fn dependents(engine: &Engine, kinds: &KindHost, uid: &str) -> usize {
    let parsed = Uid::parse(uid).ok();
    let owned_by = |owners: &[kd_core::model::OwnerRef]| {
        parsed.is_some_and(|parsed| owners.iter().any(|owner| owner.uid == parsed))
    };
    let state = engine.state();
    let mut held: BTreeSet<&ObjectKey> = BTreeSet::new();
    held.extend(
        state
            .pods
            .iter()
            .filter(|(_, pod)| owned_by(&pod.meta.owner_references))
            .map(|(key, _)| key),
    );
    held.extend(
        state
            .secrets
            .iter()
            .filter(|(_, secret)| owned_by(&secret.meta.owner_references))
            .map(|(key, _)| key),
    );
    let row_owned = |owners: &[OwnerLink]| {
        owners
            .iter()
            .any(|owner| owner.uid.eq_ignore_ascii_case(uid))
    };
    held.extend(
        kinds
            .held_rows()
            .filter(|(_, row)| row_owned(&row.owners))
            .map(|(_, row)| &row.key),
    );
    held.retain(|key| key.kind != Kind::Owner);
    held.len()
}

/// Whether the kind owns objects by design (workload controllers, ExternalSecrets).
fn owns_by_design(kind: &ResourceKind) -> bool {
    OWNER_KINDS
        .iter()
        .any(|(group, plural)| kind.group == *group && kind.plural == *plural)
}
