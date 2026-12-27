//! The versions of a Deployment, and the rollback to one of them: what `kubectl rollout
//! history` and `kubectl rollout undo` do, with the same requests.
//!
//! # Use
//!
//! ```no_run
//! # async fn run(transport: std::sync::Arc<dyn kd_core::live::ApiTransport>) {
//! use kd_core::confirmed::WriteObject;
//! use kd_core::rollout::{read_history, read_rollback, send_rollback};
//!
//! let api = WriteObject {
//!     group: "apps".to_string(),
//!     version: "v1".to_string(),
//!     plural: "deployments".to_string(),
//!     namespace: Some("payments".to_string()),
//!     name: "api".to_string(),
//!     uid: "0b7c1d4e-0000-4000-8000-000000000002".to_string(),
//!     kind_name: "Deployment".to_string(),
//! };
//! // What the detail shows, then what the popup shows, then the confirmed rollback.
//! let _ = read_history(&*transport, &api).await;
//! if let Ok(facts) = read_rollback(&*transport, &api, Some(3)).await {
//!     let _ = send_rollback(&*transport, &api, &facts).await;
//! }
//! # }
//! ```
//!
//! # Rules
//!
//! - **The read** is one `GET` of the Deployment, then a `LIST` of the ReplicaSets of its
//!   namespace with its own `spec.selector` as label selector
//!   (`limit=`[`PAGE_LIMIT`], the next pages with `continue`, at most [`MAX_PAGES`]). Only
//!   the ReplicaSets it controls (an ownerReference with its uid and `controller: true`)
//!   are its versions.
//! - **The current version** is the ReplicaSet whose Pod template is the one of the
//!   Deployment, the `pod-template-hash` label aside: what the Deployment controller looks
//!   for too. There is none for a moment after a change of the template.
//! - **The rollback** reads both again, and goes on only when the uid, the version and what
//!   it changes are still what the popup showed (`write.conflict`). It is one JSON `PATCH`
//!   (`application/json-patch+json`), the one of kubectl plus the uid:
//!   `replace /spec/template` with the template of the version without its
//!   `pod-template-hash` label, `replace /metadata/annotations` with the annotations of its
//!   ReplicaSet and, for the ones of [`KEPT_ANNOTATIONS`], those of the Deployment, and
//!   `replace /metadata/uid` with the uid shown. The uid is an immutable field: the server
//!   refuses the patch when the Deployment was replaced.
//! - **Nothing is sent** when the rollout is paused (`write.rollout_paused`, as kubectl
//!   refuses it), when the version is no longer kept (`write.revision_gone`), and when it is
//!   the current one (`write.revision_current`).
//! - The answers, the deadlines and the other codes are the ones of [`crate::confirmed`].

mod diff;
#[cfg(test)]
mod tests;

use http::Method;
use kd_api::Code;
use kd_api::codes::param;
use kd_api::rollout::{
    ArgoTracking, MAX_REVISIONS, RollbackFacts, RolloutHistory, RolloutRevision,
};
use kd_api::text::display_safe;
use serde_json::{Map, Value, json};

pub use self::diff::template_changes;
pub(crate) use self::diff::{Difference, differences};
use crate::confirmed::{
    JSON_PATCH_MEDIA_TYPE, Refused, WriteObject, WriteStep, json_request, read_json, read_object,
    send_change,
};
use crate::live::ApiTransport;
use crate::model::time::parse_rfc3339_millis;

/// ReplicaSets asked for in one page.
pub const PAGE_LIMIT: u32 = 100;

/// The most pages read: a Deployment keeps 10 ReplicaSets unless it says otherwise.
pub const MAX_PAGES: usize = 10;

/// The most bytes of one page.
const MAX_PAGE_BYTES: usize = 32 * 1024 * 1024;

/// The most characters of an image or a change cause shown.
const MAX_SHOWN_CHARS: usize = 200;

/// The annotation that numbers the versions.
pub(crate) const REVISION: &str = "deployment.kubernetes.io/revision";

/// Why the version was made, when somebody wrote it (`kubectl annotate`).
const CHANGE_CAUSE: &str = "kubernetes.io/change-cause";

/// The label the Deployment controller adds to the template of each ReplicaSet.
const TEMPLATE_HASH: &str = "pod-template-hash";

/// The annotation Argo CD sets on what it applies: `<application>:<group>/<kind>:...`.
const ARGO_TRACKING_ID: &str = "argocd.argoproj.io/tracking-id";

/// The labels Argo CD can name the Application with.
const ARGO_LABELS: [&str; 2] = ["argocd.argoproj.io/instance", "app.kubernetes.io/instance"];

/// The annotations a rollback leaves as the Deployment has them (`annotationsToSkip` of
/// the Deployment controller, and the ones it shares with `kubectl rollout undo`): they
/// describe the Deployment, not the version.
pub const KEPT_ANNOTATIONS: [&str; 9] = [
    "kubectl.kubernetes.io/last-applied-configuration",
    REVISION,
    "deployment.kubernetes.io/revision-history",
    "deployment.kubernetes.io/desired-replicas",
    "deployment.kubernetes.io/max-replicas",
    "deprecated.deployment.rollback.to",
    "scheduling.k8s.io/workload-name",
    "scheduling.k8s.io/group-template-name",
    "scheduling.k8s.io/parent-compositepodgroup",
];

/// Reads the versions of the Deployment `object`. Its uid is not checked: the history says
/// the one it read.
pub async fn read_history(
    transport: &dyn ApiTransport,
    object: &WriteObject,
) -> Result<RolloutHistory, Refused> {
    let path = object.path().ok_or_else(|| invalid(object))?;
    let deployment =
        read_json(transport, object, &path, crate::confirmed::MAX_OBJECT_BYTES).await?;
    let replica_sets = replica_sets(transport, object, &deployment).await?;
    Ok(history(&deployment, &replica_sets))
}

/// Reads what a rollback of the Deployment `object` to `revision` does, for its popup.
/// `None` is the version before the current one, as `kubectl rollout undo` alone.
pub async fn read_rollback(
    transport: &dyn ApiTransport,
    object: &WriteObject,
    revision: Option<u64>,
) -> Result<RollbackFacts, Refused> {
    let (deployment, replica_sets) = read_versions(transport, object).await?;
    let target = target(object, &deployment, &replica_sets, revision)?;
    Ok(facts(&deployment, &replica_sets, target))
}

/// Rolls the Deployment `object` back to the version `shown` in the popup: the HTTP status
/// of the accepted change.
pub async fn send_rollback(
    transport: &dyn ApiTransport,
    object: &WriteObject,
    shown: &RollbackFacts,
) -> Result<u16, Refused> {
    let (deployment, replica_sets) = read_versions(transport, object).await?;
    let target = target(object, &deployment, &replica_sets, Some(shown.to))?;
    if facts(&deployment, &replica_sets, target) != *shown {
        return Err(Refused::of(object, Code::WriteConflict, WriteStep::Read));
    }
    let body = rollback_body(object, &deployment, target);
    let request = object
        .path()
        .and_then(|path| json_request(Method::PATCH, &path, JSON_PATCH_MEDIA_TYPE, &body))
        .ok_or_else(|| invalid(object))?;
    send_change(transport, object, request).await
}

fn invalid(object: &WriteObject) -> Refused {
    Refused::of(object, Code::ProtectedInvalidTarget, WriteStep::Read)
}

/// The Deployment, still the one shown, and its ReplicaSets.
async fn read_versions(
    transport: &dyn ApiTransport,
    object: &WriteObject,
) -> Result<(Value, Vec<Value>), Refused> {
    let deployment = read_object(transport, object).await?;
    let replica_sets = replica_sets(transport, object, &deployment).await?;
    Ok((deployment, replica_sets))
}

/// Every ReplicaSet `deployment` controls. A refusal has the step [`WriteStep::List`].
async fn replica_sets(
    transport: &dyn ApiTransport,
    object: &WriteObject,
    deployment: &Value,
) -> Result<Vec<Value>, Refused> {
    let selector = deployment
        .pointer("/spec/selector")
        .and_then(label_selector)
        .ok_or_else(|| invalid(object))?;
    let collection = object
        .path()
        .and_then(|path| Some(path.rsplit_once("/deployments/")?.0.to_string()))
        .ok_or_else(|| invalid(object))?;
    let uid = deployment.pointer("/metadata/uid").and_then(Value::as_str);
    let mut kept = Vec::new();
    let mut next = String::new();
    for _ in 0..MAX_PAGES {
        let path = format!(
            "{collection}/replicasets?labelSelector={}&limit={PAGE_LIMIT}{next}",
            percent_encode(&selector)
        );
        let mut page = read_json(transport, object, &path, MAX_PAGE_BYTES)
            .await
            .map_err(|refused| Refused {
                step: WriteStep::List,
                ..refused
            })?;
        if let Some(Value::Array(items)) = page.get_mut("items").map(Value::take) {
            kept.extend(items.into_iter().filter(|item| controlled_by(item, uid)));
        }
        match page.pointer("/metadata/continue").and_then(Value::as_str) {
            Some(token) if !token.is_empty() => {
                next = format!("&continue={}", percent_encode(token));
            }
            _ => break,
        }
    }
    Ok(kept)
}

/// Whether the controller of `item` has the uid `uid`.
pub(crate) fn controlled_by(item: &Value, uid: Option<&str>) -> bool {
    uid.is_some()
        && item
            .pointer("/metadata/ownerReferences")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .any(|owner| {
                owner.get("controller").and_then(Value::as_bool) == Some(true)
                    && owner.get("uid").and_then(Value::as_str) == uid
            })
}

/// The `labelSelector` of a query for the `selector` of a workload; `None` for an empty one
/// (it would list every ReplicaSet of the namespace) or an operator it does not know.
fn label_selector(selector: &Value) -> Option<String> {
    let mut parts = Vec::new();
    for (key, value) in selector
        .get("matchLabels")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        parts.push(format!("{key}={}", value.as_str()?));
    }
    for expression in selector
        .get("matchExpressions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let key = expression.get("key")?.as_str()?;
        let values = || {
            let values = expression.get("values")?.as_array()?;
            let values: Option<Vec<&str>> = values.iter().map(Value::as_str).collect();
            Some(values?.join(","))
        };
        parts.push(match expression.get("operator")?.as_str()? {
            "In" => format!("{key} in ({})", values()?),
            "NotIn" => format!("{key} notin ({})", values()?),
            "Exists" => key.to_string(),
            "DoesNotExist" => format!("!{key}"),
            _ => return None,
        });
    }
    (!parts.is_empty()).then(|| parts.join(","))
}

/// Percent-encodes a query value.
pub(crate) fn percent_encode(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

/// The number of the version of `replica_set`.
fn revision_of(replica_set: &Value) -> Option<u64> {
    annotation(replica_set, REVISION)?.parse().ok()
}

fn annotation<'v>(object: &'v Value, name: &str) -> Option<&'v str> {
    object
        .pointer("/metadata/annotations")?
        .get(name)?
        .as_str()
        .filter(|text| !text.is_empty())
}

/// The Pod template of `object`, without the label the Deployment controller adds.
fn template(object: &Value) -> Value {
    let mut template = object
        .pointer("/spec/template")
        .cloned()
        .unwrap_or_default();
    if let Some(metadata) = template.get_mut("metadata").and_then(Value::as_object_mut) {
        let empty = match metadata.get_mut("labels").and_then(Value::as_object_mut) {
            Some(labels) => labels.remove(TEMPLATE_HASH).is_some() && labels.is_empty(),
            None => false,
        };
        if empty {
            metadata.remove("labels");
        }
    }
    template
}

/// The ReplicaSet whose template is the one of `deployment`: the newest when several are.
fn current<'v>(deployment: &Value, replica_sets: &'v [Value]) -> Option<&'v Value> {
    let wanted = template(deployment);
    replica_sets
        .iter()
        .filter(|replica_set| template(replica_set) == wanted)
        .max_by_key(|replica_set| revision_of(replica_set))
}

/// The versions of `deployment`, the newest first.
pub fn history(deployment: &Value, replica_sets: &[Value]) -> RolloutHistory {
    let running = current(deployment, replica_sets).and_then(revision_of);
    let wanted = template(deployment);
    let mut versions: Vec<(u64, &Value)> = replica_sets
        .iter()
        .filter_map(|replica_set| Some((revision_of(replica_set)?, replica_set)))
        .collect();
    versions.sort_by_key(|(revision, _)| std::cmp::Reverse(*revision));
    let more = versions.len().saturating_sub(MAX_REVISIONS);
    versions.truncate(MAX_REVISIONS);
    let count = |object: &Value, path: &str| {
        object
            .pointer(path)
            .and_then(Value::as_u64)
            .and_then(|count| u32::try_from(count).ok())
            .unwrap_or(0)
    };
    RolloutHistory {
        uid: text(deployment.pointer("/metadata/uid")).unwrap_or_default(),
        paused: is_paused(deployment),
        revisions: versions
            .into_iter()
            .map(|(revision, replica_set)| {
                let (changes, more) = template_changes(&wanted, &template(replica_set));
                RolloutRevision {
                    revision,
                    replica_set: text(replica_set.pointer("/metadata/name")).unwrap_or_default(),
                    created_at: created_at(replica_set),
                    images: images(replica_set),
                    change_cause: annotation(replica_set, CHANGE_CAUSE).map(shown),
                    pods: count(replica_set, "/status/replicas"),
                    ready: count(replica_set, "/status/readyReplicas"),
                    current: Some(revision) == running,
                    changes,
                    more,
                }
            })
            .collect(),
        more: u32::try_from(more).unwrap_or(u32::MAX),
        argo_cd: argo_cd(deployment),
    }
}

fn is_paused(deployment: &Value) -> bool {
    deployment.pointer("/spec/paused").and_then(Value::as_bool) == Some(true)
}

fn created_at(object: &Value) -> i64 {
    object
        .pointer("/metadata/creationTimestamp")
        .and_then(Value::as_str)
        .and_then(|text| parse_rfc3339_millis(text).ok())
        .unwrap_or_default()
}

/// The images of the template of `replica_set`, once each: its containers, then its init
/// containers.
pub(crate) fn images(replica_set: &Value) -> Vec<String> {
    let mut images = Vec::new();
    for list in ["containers", "initContainers"] {
        for container in replica_set
            .pointer(&format!("/spec/template/spec/{list}"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(image) = text(container.get("image"))
                && !images.contains(&image)
            {
                images.push(image);
            }
        }
    }
    images
}

fn text(value: Option<&Value>) -> Option<String> {
    let text = shown(value?.as_str()?);
    (!text.is_empty()).then_some(text)
}

/// A text of the cluster as the app shows it: display-safe, trimmed and cut.
fn shown(text: &str) -> String {
    display_safe(text.trim())
        .chars()
        .take(MAX_SHOWN_CHARS)
        .collect()
}

/// Argo CD, when it manages `deployment`: its tracking annotation or label, or one of its
/// own field managers (it tracks with `app.kubernetes.io/instance` unless told otherwise,
/// a label Helm sets too: the label alone says nothing).
pub fn argo_cd(deployment: &Value) -> Option<ArgoTracking> {
    let label = |name: &str| text(deployment.pointer("/metadata/labels")?.get(name));
    if let Some(id) = annotation(deployment, ARGO_TRACKING_ID) {
        let application = id
            .split_once(':')
            .map_or(id, |(application, _)| application);
        return Some(ArgoTracking {
            application: Some(shown(application)).filter(|name| !name.is_empty()),
        });
    }
    let applied = deployment
        .pointer("/metadata/managedFields")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.get("manager")?.as_str())
        .any(|manager| manager.starts_with("argocd-"));
    if applied {
        return Some(ArgoTracking {
            application: ARGO_LABELS.into_iter().find_map(label),
        });
    }
    let application = label(ARGO_LABELS[0])?;
    Some(ArgoTracking {
        application: Some(application),
    })
}

/// The ReplicaSet of the version to go back to, or why there is none.
fn target<'v>(
    object: &WriteObject,
    deployment: &Value,
    replica_sets: &'v [Value],
    revision: Option<u64>,
) -> Result<&'v Value, Refused> {
    let refused = |code: Code| Refused::of(object, code, WriteStep::Read);
    if is_paused(deployment) {
        return Err(refused(Code::WriteRolloutPaused));
    }
    let running = current(deployment, replica_sets).and_then(revision_of);
    let found = match revision {
        Some(revision) => replica_sets
            .iter()
            .find(|replica_set| revision_of(replica_set) == Some(revision)),
        None => replica_sets
            .iter()
            .filter(|replica_set| {
                let revision = revision_of(replica_set);
                revision.is_some() && revision != running
            })
            .max_by_key(|replica_set| revision_of(replica_set)),
    };
    let Some(found) = found else {
        let mut refused = refused(Code::WriteRevisionGone);
        if let Some(revision) = revision {
            refused
                .params
                .insert(param::REVISION.to_string(), revision.to_string());
        }
        return Err(refused);
    };
    if template(found) == template(deployment) {
        let mut refused = refused(Code::WriteRevisionCurrent);
        if let Some(revision) = revision_of(found) {
            refused
                .params
                .insert(param::REVISION.to_string(), revision.to_string());
        }
        return Err(refused);
    }
    Ok(found)
}

/// What the popup of a rollback of `deployment` to the version of `replica_set` shows.
fn facts(deployment: &Value, replica_sets: &[Value], replica_set: &Value) -> RollbackFacts {
    let (changes, more) = template_changes(&template(deployment), &template(replica_set));
    RollbackFacts {
        from: current(deployment, replica_sets).and_then(revision_of),
        to: revision_of(replica_set).unwrap_or_default(),
        replica_set: text(replica_set.pointer("/metadata/name")).unwrap_or_default(),
        created_at: created_at(replica_set),
        images: images(replica_set),
        changes,
        more,
        argo_cd: argo_cd(deployment),
    }
}

/// The JSON patch that puts back the template and the annotations of `replica_set`.
pub fn rollback_body(object: &WriteObject, deployment: &Value, replica_set: &Value) -> Value {
    let annotations = |object: &Value| -> Map<String, Value> {
        object
            .pointer("/metadata/annotations")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default()
    };
    let kept = |name: &String| KEPT_ANNOTATIONS.contains(&name.as_str());
    let held = annotations(deployment);
    // `replace` needs a member to replace: a Deployment without any annotation has none.
    let operation = if held.is_empty() { "add" } else { "replace" };
    let mut wanted: Map<String, Value> = held.into_iter().filter(|(name, _)| kept(name)).collect();
    wanted.extend(
        annotations(replica_set)
            .into_iter()
            .filter(|(name, _)| !kept(name)),
    );
    json!([
        { "op": "replace", "path": "/spec/template", "value": template(replica_set) },
        { "op": operation, "path": "/metadata/annotations", "value": wanted },
        { "op": "replace", "path": "/metadata/uid", "value": object.uid },
    ])
}
