//! The detail of an object of the generic browser: built on the
//! engine thread of the host from the sanitized object of one GET, its Events, and
//! what is loaded (engine state, Pod index, rows of the generic tables).
//!
//! - "Résumé": metadata (labels, allowlisted annotations, owner), `status.conditions`
//!   when the object has some, the fields and the declared ports of the hook of its
//!   group (a Secret: metadata only, nothing else is read), and the relations (shown
//!   in "Related"): the owner chain (owners, then their owners among the loaded rows),
//!   the children (loaded rows and Pods whose owner has this uid), then the relations
//!   of the hook;
//! - "Événements": the Events listed with `involvedObject.uid`;
//! - "Pourquoi": only for an Argo CD Application or a cert-manager Certificate whose
//!   row fails ([`DetailTab::for_object`]) or while it is being deleted
//!   ([`DetailTab::for_deleted`]);
//! - "YAML": the existing YAML request.

use std::collections::BTreeSet;

use kd_api::detail::{
    ConditionState, ConditionView, DetailEvent, DetailHeader, DetailPresence, DetailStatus,
    DetailSummary, DetailTab, DetailView, MetadataView, OwnerView, reads_pod_logs,
};
use kd_api::protected::is_application;
use kd_api::resources::{RelatedObject, RelationKind, ResourceKind, ResourceSummary};
use kd_api::rows::Severity;
use kd_api::text::display_safe;
use kd_api::{Freshness, Kind, ObjectKey, UnixMillis};
use serde_json::Value;

use crate::application_set::is_application_set;
use crate::argo_rollout::is_rollout;
use crate::kinds::{RelationContext, enricher_for};
use crate::model::meta::is_allowed_annotation;
use crate::model::text::clean_message;
use crate::model::time::parse_rfc3339_millis;
use crate::model::uid::Uid;
use crate::workload_pods;

/// Most owners followed up the chain.
const MAX_OWNER_DEPTH: usize = 6;

/// Most children listed.
const MAX_CHILDREN: usize = 50;

/// What the host knows about the object of a generic detail.
#[derive(Debug, Clone, PartialEq)]
pub enum ObjectState<'a> {
    /// Not read yet: the view shows the row of the table, if any.
    Loading,
    /// The sanitized object.
    Found(&'a Value),
    /// The GET answered 404.
    Absent,
}

/// The detail view of an object of the generic browser.
pub fn resource_detail_view(
    kind: &ResourceKind,
    key: &ObjectKey,
    object: ObjectState<'_>,
    events: Vec<DetailEvent>,
    context: &RelationContext<'_>,
    now: UnixMillis,
) -> DetailView {
    let row = context.rows.iter().find(|row| row.key == *key);
    let metadata_only = kind.is_secret() || key.kind == Kind::Secret;
    // The Pods of a workload, for its Logs tab.
    let workload_pods = |object: Option<&Value>| {
        reads_pod_logs(key.kind).then(|| {
            let pods = workload_pods::pods_of(context.state, key);
            Box::new(workload_pods::summary(object, &pods))
        })
    };
    let (presence, metadata, summary) = match object {
        ObjectState::Absent => (
            DetailPresence::NotFound,
            MetadataView::default(),
            DetailSummary::Empty,
        ),
        ObjectState::Loading => {
            let metadata = MetadataView {
                created_at: row.and_then(|row| row.created_at).unwrap_or_default(),
                labels: row.map(|row| row.labels.clone()).unwrap_or_default(),
                owner: row.and_then(|row| {
                    let owner = row
                        .owners
                        .iter()
                        .find(|owner| owner.controller)
                        .or_else(|| row.owners.first())?;
                    Some(OwnerView {
                        kind: owner.kind.clone(),
                        name: owner.name.clone(),
                    })
                }),
                ..MetadataView::default()
            };
            let summary = ResourceSummary {
                kind_name: kind.name.clone(),
                api_version: kind.api_version(),
                severity: row.map_or(Severity::Unknown, |row| row.severity),
                conditions: Vec::new(),
                fields: Vec::new(),
                relations: Vec::new(),
                ports: Vec::new(),
                metadata_only,
                issuance: None,
                pods: workload_pods(None),
                release: None,
                application: None,
                rollout: None,
                application_set: None,
            };
            (
                DetailPresence::Present,
                metadata,
                DetailSummary::Resource(summary),
            )
        }
        ObjectState::Found(object) => {
            let enricher = enricher_for(kind);
            let (fields, conditions, ports, extra) = if metadata_only {
                // A Secret: no field, no condition and no port. Its relations (the Pods
                // that use it, the ExternalSecret that writes it) come from the engine
                // state and from this metadata-only object, which holds no value.
                (
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    enricher.relations(kind, object, context),
                )
            } else {
                (
                    enricher.summary_fields(kind, object),
                    conditions_of(object),
                    enricher.ports(kind, object),
                    enricher.relations(kind, object, context),
                )
            };
            let mut relations = owner_chain(object, key, context);
            // One line per object: the relation of its group says more than "child" (a Node
            // owns its static Pods, which also run on it).
            let listed: BTreeSet<&ObjectKey> = extra
                .iter()
                .filter_map(|related| related.key.as_ref())
                .collect();
            let mut children = children_of(object, context);
            children.retain(|child| child.key.as_ref().is_none_or(|key| !listed.contains(key)));
            let made_one = children.iter().any(|child| {
                child
                    .key
                    .as_ref()
                    .is_some_and(|key| is_application(key.kind))
            });
            relations.extend(children);
            relations.extend(extra);
            let summary = ResourceSummary {
                kind_name: kind.name.clone(),
                api_version: kind.api_version(),
                severity: row.map_or(Severity::Unknown, |row| row.severity),
                conditions,
                fields,
                relations,
                ports,
                metadata_only,
                issuance: None,
                pods: workload_pods(Some(object)),
                release: crate::helm::is_releases(kind)
                    .then(|| crate::helm::summary_of(object))
                    .flatten()
                    .map(Box::new),
                application: is_application(key.kind).then(|| {
                    Box::new(crate::application::depth(
                        object,
                        &|group, kind, ns, name| context.served_key(group, kind, ns, name),
                    ))
                }),
                rollout: is_rollout(key.kind)
                    .then(|| Box::new(crate::argo_rollout::depth(object, context.state, key))),
                application_set: is_application_set(key.kind).then(|| {
                    Box::new(crate::application_set::depth(
                        object,
                        made_one,
                        &|group, kind, ns, name| context.served_key(group, kind, ns, name),
                    ))
                }),
            };
            (
                DetailPresence::Present,
                metadata_of(object),
                DetailSummary::Resource(summary),
            )
        }
    };
    // Why only for an Application or a Certificate whose row fails; the relations are
    // in "Related" of the Overview.
    let failing = matches!(&summary, DetailSummary::Resource(summary) if summary.severity == Severity::Failing);
    let tabs = tabs_of(key.kind, failing, &metadata);
    DetailView {
        key: key.clone(),
        presence,
        header: DetailHeader {
            kind: key.kind,
            namespace: key.namespace.clone(),
            name: key.name.clone(),
            status: DetailStatus::None,
            freshness: Freshness::Live,
        },
        metadata,
        summary,
        events,
        events_refused: false,
        tabs,
        computed_at: now,
    }
}

/// The tabs of an object: what keeps it too, once it is being deleted.
pub(crate) fn tabs_of(kind: Kind, failing: bool, metadata: &MetadataView) -> Vec<DetailTab> {
    match metadata.deleting_at {
        Some(_) => DetailTab::for_deleted(kind),
        None => DetailTab::for_object(kind, failing),
    }
}

fn safe(text: &str) -> String {
    display_safe(text).into_owned()
}

fn time_at(object: &Value, pointer: &str) -> Option<UnixMillis> {
    object
        .pointer(pointer)
        .and_then(Value::as_str)
        .and_then(|text| parse_rfc3339_millis(text).ok())
}

/// Labels, allowlisted annotations, times and the direct owner.
fn metadata_of(object: &Value) -> MetadataView {
    let pairs = |pointer: &str, allowed: fn(&str) -> bool| -> Vec<(String, String)> {
        let mut pairs: Vec<(String, String)> = object
            .pointer(pointer)
            .and_then(Value::as_object)
            .map(|map| {
                map.iter()
                    .filter(|(key, _)| allowed(key))
                    .filter_map(|(key, value)| Some((safe(key), safe(value.as_str()?))))
                    .collect()
            })
            .unwrap_or_default();
        pairs.sort();
        pairs
    };
    let owners = owner_refs(object);
    let owner = owners
        .iter()
        .find(|owner| owner.controller)
        .or_else(|| owners.first())
        .map(|owner| OwnerView {
            kind: owner.kind.clone(),
            name: owner.name.clone(),
        });
    MetadataView {
        created_at: time_at(object, "/metadata/creationTimestamp").unwrap_or_default(),
        deleting_at: time_at(object, "/metadata/deletionTimestamp"),
        labels: pairs("/metadata/labels", |_| true),
        annotations: pairs("/metadata/annotations", is_allowed_annotation),
        owner,
    }
}

/// `status.conditions`: messages only for conditions that are not `True`, cleaned
/// ([`clean_message`]).
fn conditions_of(object: &Value) -> Vec<ConditionView> {
    let Some(conditions) = object
        .pointer("/status/conditions")
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    conditions
        .iter()
        .filter_map(|condition| {
            let condition_type = condition.get("type")?.as_str()?;
            let status = match condition.get("status").and_then(Value::as_str) {
                Some("True") => ConditionState::True,
                Some("False") => ConditionState::False,
                _ => ConditionState::Unknown,
            };
            let text = |name: &str| {
                condition
                    .get(name)
                    .and_then(Value::as_str)
                    .filter(|text| !text.is_empty())
            };
            Some(ConditionView {
                condition_type: safe(condition_type),
                message: if status == ConditionState::True {
                    None
                } else {
                    text("message").map(clean_message)
                },
                status,
                reason: text("reason").map(safe),
                last_transition_at: time_at(condition, "/lastTransitionTime"),
            })
        })
        .collect()
}

/// One `ownerReferences` entry read from JSON.
#[derive(Clone)]
struct JsonOwner {
    /// `None` for the owner of a loaded row, which does not keep it.
    api_version: Option<String>,
    kind: String,
    name: String,
    uid: String,
    controller: bool,
}

fn owner_refs(object: &Value) -> Vec<JsonOwner> {
    object
        .pointer("/metadata/ownerReferences")
        .and_then(Value::as_array)
        .map(|owners| {
            owners
                .iter()
                .filter_map(|owner| {
                    Some(JsonOwner {
                        api_version: owner
                            .get("apiVersion")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                        kind: safe(owner.get("kind")?.as_str()?),
                        name: safe(owner.get("name")?.as_str()?),
                        uid: owner
                            .get("uid")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                        controller: owner
                            .get("controller")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The owners of the object, then the owners of the first owner found among the
/// loaded rows, and so on.
fn owner_chain(
    object: &Value,
    key: &ObjectKey,
    context: &RelationContext<'_>,
) -> Vec<RelatedObject> {
    let namespace = key.namespace.as_deref();
    let mut relations = Vec::new();
    let key_of = |owner: &JsonOwner| {
        context.key_in(
            owner.api_version.as_deref(),
            &owner.kind,
            namespace,
            &owner.name,
        )
    };
    let mut next = owner_refs(object);
    for _ in 0..MAX_OWNER_DEPTH {
        let Some(first) = next.first().cloned() else {
            break;
        };
        for owner in &next {
            relations.push(RelatedObject {
                relation: RelationKind::Owner,
                label: None,
                kind_name: owner.kind.clone(),
                namespace: namespace.map(str::to_string),
                name: owner.name.clone(),
                key: key_of(owner),
            });
        }
        let parent = context
            .rows
            .iter()
            .find(|row| row.uid.as_deref() == Some(first.uid.as_str()) && !first.uid.is_empty())
            .or_else(|| {
                let parent_key = key_of(&first)?;
                context.rows.iter().find(|row| row.key == parent_key)
            });
        next = parent
            .map(|row| {
                row.owners
                    .iter()
                    .map(|owner| JsonOwner {
                        api_version: None,
                        kind: owner.kind.clone(),
                        name: owner.name.clone(),
                        uid: owner.uid.clone(),
                        controller: owner.controller,
                    })
                    .collect()
            })
            .unwrap_or_default();
    }
    relations
}

/// The loaded rows and Pods owned by the object (by its uid).
fn children_of(object: &Value, context: &RelationContext<'_>) -> Vec<RelatedObject> {
    let Some(uid) = object
        .pointer("/metadata/uid")
        .and_then(Value::as_str)
        .filter(|uid| !uid.is_empty())
    else {
        return Vec::new();
    };
    let mut children: Vec<RelatedObject> = context
        .rows
        .iter()
        .filter(|row| row.owners.iter().any(|owner| owner.uid == uid))
        .map(|row| RelatedObject {
            relation: RelationKind::Child,
            label: None,
            kind_name: context.kinds.by_kind(row.key.kind).map_or_else(
                || row.key.kind.as_str().to_string(),
                |kind| kind.name.clone(),
            ),
            namespace: row.key.namespace.clone(),
            name: row.key.name.clone(),
            key: Some(row.key.clone()),
        })
        .collect();
    let parsed_uid = Uid::parse(uid).ok();
    children.extend(
        context
            .state
            .pods
            .iter()
            .filter(|(_, pod)| {
                parsed_uid.is_some()
                    && pod
                        .meta
                        .owner_references
                        .iter()
                        .any(|owner| Some(owner.uid) == parsed_uid)
            })
            .map(|(key, _)| RelatedObject {
                relation: RelationKind::Child,
                label: None,
                kind_name: "Pod".to_string(),
                namespace: key.namespace.clone(),
                name: key.name.clone(),
                key: Some(key.clone()),
            }),
    );
    children.truncate(MAX_CHILDREN);
    children
}
