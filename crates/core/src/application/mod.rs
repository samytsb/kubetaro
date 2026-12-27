//! What an Argo CD Application deploys, what it deployed, and going back to one of these
//! versions: what `argocd app resources`, `argocd app history` and `argocd app rollback`
//! do, from the Application object alone. No Argo CD server, no `argocd`, no token.
//!
//! # Use
//!
//! ```no_run
//! # async fn run(transport: std::sync::Arc<dyn kd_core::live::ApiTransport>) {
//! use kd_core::application::{read_rollback, send_rollback};
//! use kd_core::confirmed::WriteObject;
//!
//! let shop = WriteObject {
//!     group: "argoproj.io".to_string(),
//!     version: "v1alpha1".to_string(),
//!     plural: "applications".to_string(),
//!     namespace: Some("argocd".to_string()),
//!     name: "shop".to_string(),
//!     uid: "0b7c1d4e-0000-4000-8000-000000000002".to_string(),
//!     kind_name: "Application".to_string(),
//! };
//! // What the popup shows, then the confirmed rollback.
//! if let Ok(shown) = read_rollback(&*transport, &shop, 12).await {
//!     let _ = send_rollback(&*transport, &shop, &shown, false, "jane").await;
//! }
//! # }
//! ```
//!
//! # Rules
//!
//! - **What it deploys** ([`depth`]) comes from `status.resources`, **what it deployed**
//!   from `status.history`: the detail reads the object already, so nothing more is asked.
//! - **The health of a resource** is not written there by default since Argo CD 3.0
//!   (`status.resourceHealthSource: appTree`): it is then not known, never healthy.
//! - **The settings of a source** (the Helm parameters and values, the variables of a
//!   plugin or of Jsonnet) can hold a password: only the name of their tool leaves this
//!   module. The rollback copies them into its request, which goes to the cluster only, and
//!   [`hide_source_settings`] takes them out of the object the assistant reads.
//! - **The rollback** is what the server of Argo CD does (`Rollback`, then
//!   `SetAppOperation`): one `GET` of the Application, then one JSON `PATCH`
//!   (`application/json-patch+json`) that sets its `operation` field ([`rollback_body`]):
//!   the revision and the source of the version (the revisions and the sources, when it has
//!   several), the sync options of the spec, and the `apply` strategy, which runs no hook.
//!   A JSON patch and not a merge patch: a merge patch drops the `null` a Helm value can
//!   be, and the source must come back word for word. It carries the uid and the
//!   `resourceVersion` read: a change in between is a 409.
//! - **Nothing is sent**, in the order of Argo CD, when the Application is being deleted
//!   (`write.being_deleted`), when Argo CD syncs it by itself (`write.auto_sync`), when the
//!   version is no longer in the history (`write.revision_gone`), when it has no source
//!   (`write.revision_no_source`), when an operation is set or runs
//!   (`write.sync_running`). Nor when the version is the one in place
//!   (`write.revision_current`), or when the version in place is no longer the one the
//!   popup showed (`write.conflict`).
//! - The answers, the deadlines and the other codes are the ones of [`crate::confirmed`].

#[cfg(test)]
mod tests;

use http::Method;
use kd_api::application::{
    ApplicationDepth, ApplicationRollback, DeployedResource, DeployedVersion, MAX_RESOURCES,
    MAX_VERSIONS, VersionSource,
};
use kd_api::codes::param;
use kd_api::rows::Severity;
use kd_api::{Code, ObjectKey, UnixMillis};
use serde_json::{Map, Value, json};

use crate::argo_rollout::said;
use crate::auth::sanitize::REDACTED;
use crate::confirmed::{
    JSON_PATCH_MEDIA_TYPE, Refused, WriteObject, WriteStep, json_request, read_object, send_change,
};
use crate::live::ApiTransport;
use crate::model::time::parse_rfc3339_millis;
use crate::operate::{operation_runs, shown, without_credentials};

/// The versions Argo CD keeps when `spec.revisionHistoryLimit` does not say.
const DEFAULT_KEPT: u32 = 10;

/// The name Argo CD gives the cluster it runs in.
const IN_CLUSTER: &str = "in-cluster";

/// The address of that cluster, from the inside.
const IN_CLUSTER_SERVER: &str = "kubernetes.default.svc";

/// The settings of a source that can hold a password: where they are, and their tool.
const SETTINGS: [(&str, &str); 9] = [
    ("/helm/parameters", "Helm"),
    ("/helm/fileParameters", "Helm"),
    ("/helm/values", "Helm"),
    ("/helm/valuesObject", "Helm"),
    ("/plugin/env", "plugin"),
    ("/plugin/parameters", "plugin"),
    ("/directory/jsonnet/extVars", "Jsonnet"),
    ("/directory/jsonnet/tlas", "Jsonnet"),
    ("/kustomize", "Kustomize"),
];

/// The API group, the kind and the namespace of a resource, its name: its key when the open
/// cluster serves this kind.
pub type KeyOf<'a> = &'a dyn Fn(&str, &str, Option<&str>, &str) -> Option<ObjectKey>;

/// What `application` (as read) deploys, and what it deployed. `key_of` gives the key of a
/// resource; it is not asked when the Application deploys to another cluster.
pub fn depth(application: &Value, key_of: KeyOf<'_>) -> ApplicationDepth {
    let other_cluster = other_cluster(application);
    let health_written = application
        .pointer("/status/resourceHealthSource")
        .and_then(Value::as_str)
        != Some("appTree");
    let mut resources: Vec<DeployedResource> = array(application, "/status/resources")
        .filter_map(|entry| resource(entry, health_written))
        .map(|mut resource| {
            if other_cluster.is_none() {
                resource.key = key_of(
                    &resource.group,
                    &resource.kind,
                    resource.namespace.as_deref(),
                    &resource.name,
                );
            }
            resource
        })
        .collect();
    resources.sort_by(|a, b| {
        (rank(a.severity()), &a.name, &a.kind, &a.namespace).cmp(&(
            rank(b.severity()),
            &b.name,
            &b.kind,
            &b.namespace,
        ))
    });
    let more_resources = cut(&mut resources, MAX_RESOURCES);
    let mut versions = versions(application);
    let more_versions = cut(&mut versions, MAX_VERSIONS);
    ApplicationDepth {
        resources,
        more_resources,
        health_written,
        compared_at: time(application.pointer("/status/reconciledAt")),
        other_cluster,
        auto_sync: syncs_by_itself(application),
        versions,
        more_versions,
        kept: application
            .pointer("/spec/revisionHistoryLimit")
            .and_then(Value::as_u64)
            .and_then(|limit| u32::try_from(limit).ok())
            .unwrap_or(DEFAULT_KEPT),
    }
}

/// Whether Argo CD syncs `application` by itself: `spec.syncPolicy.automated` is there, and
/// does not say `enabled: false` (Argo CD 3.1).
pub fn syncs_by_itself(application: &Value) -> bool {
    application
        .pointer("/spec/syncPolicy/automated")
        .is_some_and(|automated| {
            automated.is_object()
                && automated.get("enabled").and_then(Value::as_bool) != Some(false)
        })
}

/// The place of a resource in the list: what fails, then what drifts, then what moves.
fn rank(severity: Severity) -> u8 {
    match severity {
        Severity::Failing => 0,
        Severity::Warning => 1,
        Severity::Progressing => 2,
        _ => 3,
    }
}

/// Cuts `list` to `most`: how many went.
fn cut<T>(list: &mut Vec<T>, most: usize) -> u32 {
    let more = list.len().saturating_sub(most);
    list.truncate(most);
    u32::try_from(more).unwrap_or(u32::MAX)
}

/// The items of the array at `pointer`, none when it is not one.
fn array<'v>(value: &'v Value, pointer: &str) -> impl Iterator<Item = &'v Value> {
    value
        .pointer(pointer)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

fn time(value: Option<&Value>) -> Option<UnixMillis> {
    parse_rfc3339_millis(value?.as_str()?).ok()
}

fn is_true(value: Option<&Value>) -> bool {
    value.and_then(Value::as_bool) == Some(true)
}

/// The cluster `application` deploys to, when it is not the one Argo CD runs in, which is
/// the one the Application is read from. Another name, or the public address, of that same
/// cluster counts as another one: only a Secret of Argo CD says they are the same.
fn other_cluster(application: &Value) -> Option<String> {
    let destination = |name: &str| shown(application.pointer(&format!("/spec/destination/{name}")));
    if let Some(name) = destination("name") {
        return (name != IN_CLUSTER).then_some(name);
    }
    let server = destination("server")?;
    let host = server
        .split_once("://")
        .map_or(server.as_str(), |(_, rest)| rest)
        .trim_end_matches('/')
        .trim_end_matches(":443")
        .trim_end_matches(".cluster.local");
    (host != IN_CLUSTER_SERVER).then(|| without_credentials(&server))
}

/// One entry of `status.resources`; `None` without a kind or a name.
fn resource(entry: &Value, health_written: bool) -> Option<DeployedResource> {
    let text = |pointer: &str| shown(entry.pointer(pointer));
    // What is left there from before Argo CD kept it elsewhere is old.
    let health = entry.get("health").filter(|_| health_written);
    Some(DeployedResource {
        kind: text("/kind")?,
        group: text("/group").unwrap_or_default(),
        namespace: text("/namespace"),
        name: text("/name")?,
        key: None,
        sync: text("/status"),
        health: health.and_then(|health| shown(health.get("status"))),
        message: health.and_then(|health| said(health.get("message"))),
        hook: is_true(entry.get("hook")),
        dropped: is_true(entry.get("requiresPruning")),
    })
}

/// The versions of `application`, the newest first. Argo CD adds each one at the end.
fn versions(application: &Value) -> Vec<DeployedVersion> {
    let mut versions: Vec<DeployedVersion> = array(application, "/status/history")
        .filter_map(version)
        .collect();
    if let Some(last) = versions.last_mut() {
        last.current = true;
    }
    versions.reverse();
    versions
}

/// One entry of `status.history`; `None` without a number.
fn version(entry: &Value) -> Option<DeployedVersion> {
    let deployed_at = time(entry.get("deployedAt")).unwrap_or_default();
    Some(DeployedVersion {
        id: entry.get("id")?.as_u64()?,
        sources: version_sources(entry),
        deployed_at,
        took_ms: time(entry.get("deployStartedAt"))
            .map(|started| deployed_at - started)
            .filter(|took| *took >= 0),
        by: shown(entry.pointer("/initiatedBy/username")),
        automated: is_true(entry.pointer("/initiatedBy/automated")),
        current: false,
    })
}

/// Whether the version `entry` has several sources (`sources`): its `source` is then empty.
fn several(entry: &Value) -> bool {
    array(entry, "/sources").next().is_some()
}

/// The sources of the version `entry`, each with what it deployed.
fn version_sources(entry: &Value) -> Vec<VersionSource> {
    if several(entry) {
        return array(entry, "/sources")
            .enumerate()
            .filter_map(|(index, source)| {
                version_source(source, entry.pointer(&format!("/revisions/{index}")))
            })
            .collect();
    }
    entry
        .get("source")
        .and_then(|source| version_source(source, entry.get("revision")))
        .into_iter()
        .collect()
}

/// One source and what it deployed; `None` for an empty one (it has no repository).
fn version_source(source: &Value, revision: Option<&Value>) -> Option<VersionSource> {
    let text = |name: &str| shown(source.get(name));
    Some(VersionSource {
        repository: without_credentials(&text("repoURL")?),
        path: text("path"),
        chart: text("chart"),
        target: text("targetRevision"),
        revision: shown(revision),
        settings: SETTINGS
            .iter()
            .find(|(pointer, _)| source.pointer(pointer).is_some_and(|value| !blank(value)))
            .map(|(_, tool)| (*tool).to_string()),
    })
}

/// Replaces the settings of every source in `object` with `[REDACTED]`: how many there were.
/// A source is what has a `repoURL`, wherever it is: the spec, the history, an operation.
pub fn hide_source_settings(object: &mut Value) -> u32 {
    let mut hidden = 0u32;
    if object.get("repoURL").is_some() {
        for (pointer, _) in SETTINGS {
            if let Some(value) = object.pointer_mut(pointer).filter(|value| !blank(value)) {
                *value = json!(REDACTED);
                hidden = hidden.saturating_add(1);
            }
        }
    }
    let inside: Vec<&mut Value> = match object {
        Value::Object(fields) => fields.values_mut().collect(),
        Value::Array(items) => items.iter_mut().collect(),
        _ => Vec::new(),
    };
    inside
        .into_iter()
        .map(hide_source_settings)
        .fold(hidden, u32::saturating_add)
}

/// Whether `value` says nothing: `null`, or an empty text, list or object.
fn blank(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.is_empty(),
        Value::Array(list) => list.is_empty(),
        Value::Object(fields) => fields.is_empty(),
        _ => false,
    }
}

/// Reads what going back to `version` does to the Application `object`, for its popup.
pub async fn read_rollback(
    transport: &dyn ApiTransport,
    object: &WriteObject,
    version: u64,
) -> Result<ApplicationRollback, Refused> {
    let application = read_object(transport, object).await?;
    checked(object, &application, version).map(|(facts, _)| facts)
}

/// Takes the Application `object` back to the version `shown` in the popup, for `user`: the
/// HTTP status of the accepted change.
pub async fn send_rollback(
    transport: &dyn ApiTransport,
    object: &WriteObject,
    shown: &ApplicationRollback,
    prune: bool,
    user: &str,
) -> Result<u16, Refused> {
    let application = read_object(transport, object).await?;
    let (facts, entry) = checked(object, &application, shown.to.id)?;
    if facts != *shown {
        return Err(Refused::of(object, Code::WriteConflict, WriteStep::Read));
    }
    let body = rollback_body(&application, entry, prune, user);
    let request = object
        .path()
        .and_then(|path| json_request(Method::PATCH, &path, JSON_PATCH_MEDIA_TYPE, &body))
        .ok_or_else(|| Refused::of(object, Code::ProtectedInvalidTarget, WriteStep::Read))?;
    send_change(transport, object, request).await
}

/// What going back to `version` does, and its entry of the history; or why it cannot be
/// done, in the order of the server of Argo CD.
fn checked<'v>(
    object: &WriteObject,
    application: &'v Value,
    version: u64,
) -> Result<(ApplicationRollback, &'v Value), Refused> {
    let refused = |code: Code| {
        let mut refused = Refused::of(object, code, WriteStep::Read);
        if matches!(
            code,
            Code::WriteRevisionGone | Code::WriteRevisionNoSource | Code::WriteRevisionCurrent
        ) {
            refused
                .params
                .insert(param::REVISION.to_string(), version.to_string());
        }
        refused
    };
    let deleting = application
        .pointer("/metadata/deletionTimestamp")
        .is_some_and(|at| !at.is_null());
    if deleting {
        return Err(refused(Code::WriteBeingDeleted));
    }
    if syncs_by_itself(application) {
        return Err(refused(Code::WriteAutoSync));
    }
    let id = |entry: &Value| entry.get("id").and_then(Value::as_u64);
    let versions = versions(application);
    let (Some(entry), Some(to), Some(from)) = (
        array(application, "/status/history").find(|entry| id(entry) == Some(version)),
        versions.iter().find(|held| held.id == version),
        versions.first(),
    ) else {
        return Err(refused(Code::WriteRevisionGone));
    };
    if to.sources.is_empty() {
        return Err(refused(Code::WriteRevisionNoSource));
    }
    if operation_runs(application) {
        return Err(refused(Code::WriteSyncRunning));
    }
    if to.current {
        return Err(refused(Code::WriteRevisionCurrent));
    }
    let facts = ApplicationRollback {
        from: from.clone(),
        to: to.clone(),
    };
    Ok((facts, entry))
}

/// The JSON patch that takes `application` (as read) back to `entry` of its history, as the
/// server of Argo CD writes the operation: who asked, and a sync of the revision and the
/// source of that version with the sync options of the spec, the `apply` strategy (no hook
/// runs) and the prune. Argo CD writes no retry here.
pub fn rollback_body(application: &Value, entry: &Value, prune: bool, user: &str) -> Value {
    let mut sync = Map::new();
    let mut copy = |name: &str, value: Option<&Value>| {
        if let Some(value) = value.filter(|value| !blank(value)) {
            sync.insert(name.to_string(), value.clone());
        }
    };
    copy("revision", entry.get("revision"));
    copy("revisions", entry.get("revisions"));
    if several(entry) {
        // Its `source` is an empty one then, which means nothing.
        copy("sources", entry.get("sources"));
    } else {
        copy("source", entry.get("source"));
    }
    copy(
        "syncOptions",
        application.pointer("/spec/syncPolicy/syncOptions"),
    );
    sync.insert("prune".to_string(), json!(prune));
    sync.insert("syncStrategy".to_string(), json!({ "apply": {} }));
    let metadata = |name: &str| {
        application
            .pointer(&format!("/metadata/{name}"))
            .cloned()
            .unwrap_or_default()
    };
    json!([
        { "op": "replace", "path": "/metadata/uid", "value": metadata("uid") },
        { "op": "replace", "path": "/metadata/resourceVersion",
            "value": metadata("resourceVersion") },
        { "op": "add", "path": "/operation",
            "value": { "initiatedBy": { "username": user }, "sync": sync } },
    ])
}
