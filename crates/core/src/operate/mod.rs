//! The requests an operator carries out, after the user confirmed them in their popup: the
//! refresh and the sync of an Argo CD Application, the resync of an ExternalSecret, the
//! renewal of a cert-manager Certificate. They go to the Kubernetes API only, as the tools
//! of these operators do under the hood: no Argo CD server, no `argocd`, no `cmctl`.
//!
//! # Use
//!
//! ```no_run
//! # async fn run(transport: std::sync::Arc<dyn kd_core::live::ApiTransport>) {
//! use kd_core::confirmed::WriteObject;
//! use kd_core::operate::{OperatorChange, send_operation};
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
//! match send_operation(&*transport, &shop, &OperatorChange::Refresh { hard: false }).await {
//!     Ok(status) => { let _ = status; }
//!     Err(refused) => { let _ = refused.code; }
//! }
//! # }
//! ```
//!
//! # Rules
//!
//! - **Refresh**: one JSON merge `PATCH` of the Application,
//!   `{"metadata":{"annotations":{"argocd.argoproj.io/refresh":"normal"},"uid":"<uid>"}}`
//!   (`hard` drops the manifests Argo CD keeps). Argo CD removes the annotation once it
//!   compared the Application again.
//! - **Resync**: one JSON merge `PATCH` of the ExternalSecret,
//!   `{"metadata":{"annotations":{"force-sync":"<Unix seconds>"},"uid":"<uid>"}}`, the
//!   command the documentation of External Secrets gives. A new value makes External
//!   Secrets read the provider again.
//! - **Sync**: one `GET` of the Application, then one JSON merge `PATCH` of its
//!   `operation` field, which is how its own server starts a sync ([`sync_body`]). The
//!   sync options and the retry of `spec.syncPolicy` are copied into the operation: the
//!   controller reads them there only. No revision is sent, so Argo CD deploys the one of
//!   the spec. Nothing is sent when an operation is set or runs (`write.sync_running`),
//!   or when the spec no longer asks for the revision the popup showed
//!   (`write.conflict`). The patch carries the `resourceVersion` read: somebody who
//!   starts a sync in between makes it a 409.
//! - **Renew**: one `GET` of the Certificate, then one `PUT` of its `/status` with the
//!   `Issuing` condition set ([`renewed`]), exactly what `cmctl renew` does. A `PUT` and
//!   not a `PATCH`: the roles cert-manager installs for the users of a namespace grant
//!   `update` on `certificates/status`, and nothing else. It carries the whole object
//!   read, so its `resourceVersion` makes a change in between a 409. Nothing is sent when
//!   cert-manager is issuing it already (`write.renew_running`).
//! - The answers, the deadlines and the codes are the ones of [`crate::confirmed`].
//!
//! [`read_sync`] is the read of the popup of a sync: what it will deploy, and what a prune
//! would delete.

use http::Method;
use kd_api::protected::{SYNC_PRUNE_NAMES, SyncFacts, SyncSource};
use kd_api::text::display_safe;
use kd_api::{Code, UnixMillis};
use serde_json::{Map, Value, json};

use crate::confirmed::{
    JSON_MEDIA_TYPE, MERGE_PATCH_MEDIA_TYPE, Refused, WriteObject, WriteStep, json_request,
    read_object, send_change,
};
use crate::live::{ApiRequest, ApiTransport};
use crate::workload::restart_time;

/// The annotation that asks Argo CD to compare an Application with its source again.
pub const REFRESH_ANNOTATION: &str = "argocd.argoproj.io/refresh";

/// The annotation whose change makes External Secrets sync an ExternalSecret again.
pub const FORCE_SYNC_ANNOTATION: &str = "force-sync";

/// The type of the condition that makes cert-manager issue a Certificate.
const ISSUING: &str = "Issuing";

/// The most characters of a revision or a repository shown.
const MAX_SHOWN_CHARS: usize = 200;

/// The most sources of an Application shown.
const MAX_SOURCES: usize = 20;

/// What to ask the operator of the object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OperatorChange {
    /// Compare an Application with its source again.
    Refresh {
        /// Whether Argo CD also drops the manifests it keeps.
        hard: bool,
    },
    /// Deploy an Application.
    Sync {
        /// Whether Argo CD deletes what is no longer in the source.
        prune: bool,
        /// Who asks: Argo CD keeps it in the history of the Application.
        user: String,
        /// The revisions the popup showed ([`targets`]), one per source: the Application
        /// must still ask for them. `None` when the popup named none (a group).
        shown: Option<Vec<Option<String>>>,
    },
    /// Read the provider of an ExternalSecret again.
    Resync {
        /// The time of the host.
        at: UnixMillis,
    },
    /// Issue a Certificate again.
    Renew {
        /// The time of the host.
        at: UnixMillis,
    },
}

/// Sends `change` for `object`: the HTTP status of the accepted change.
pub async fn send_operation(
    transport: &dyn ApiTransport,
    object: &WriteObject,
    change: &OperatorChange,
) -> Result<u16, Refused> {
    let refused = |code: Code, step: WriteStep| Refused::of(object, code, step);
    let request = match change {
        OperatorChange::Refresh { hard } => annotate(
            object,
            REFRESH_ANNOTATION,
            if *hard { "hard" } else { "normal" },
        ),
        OperatorChange::Resync { at } => annotate(
            object,
            FORCE_SYNC_ANNOTATION,
            &at.div_euclid(1_000).to_string(),
        ),
        OperatorChange::Sync { prune, user, shown } => {
            let application = read_object(transport, object).await?;
            if operation_runs(&application) {
                return Err(refused(Code::WriteSyncRunning, WriteStep::Read));
            }
            if shown
                .as_ref()
                .is_some_and(|shown| *shown != targets(&application))
            {
                return Err(refused(Code::WriteConflict, WriteStep::Read));
            }
            object.path().and_then(|path| {
                json_request(
                    Method::PATCH,
                    &path,
                    MERGE_PATCH_MEDIA_TYPE,
                    &sync_body(&application, *prune, user),
                )
            })
        }
        OperatorChange::Renew { at } => {
            let certificate = read_object(transport, object).await?;
            if is_issuing(&certificate) {
                return Err(refused(Code::WriteRenewRunning, WriteStep::Read));
            }
            object
                .path()
                .zip(renewed(certificate, *at))
                .and_then(|(path, body)| {
                    json_request(
                        Method::PUT,
                        &format!("{path}/status"),
                        JSON_MEDIA_TYPE,
                        &body,
                    )
                })
        }
    };
    let Some(request) = request else {
        return Err(refused(Code::ProtectedInvalidTarget, WriteStep::Read));
    };
    send_change(transport, object, request).await
}

/// Reads the Application `object` for the popup of its sync: what a sync deploys, and what
/// a prune would delete. `write.sync_running` when an operation runs already: the popup
/// has nothing to offer.
pub async fn read_sync(
    transport: &dyn ApiTransport,
    object: &WriteObject,
) -> Result<SyncFacts, Refused> {
    let application = read_object(transport, object).await?;
    if operation_runs(&application) {
        return Err(Refused::of(object, Code::WriteSyncRunning, WriteStep::Read));
    }
    Ok(sync_facts(&application))
}

/// The one merge `PATCH` that sets the annotation `name` of `object`.
fn annotate(object: &WriteObject, name: &str, value: &str) -> Option<ApiRequest> {
    let body = json!({
        "metadata": { "annotations": { name: value }, "uid": object.uid }
    });
    json_request(
        Method::PATCH,
        &object.path()?,
        MERGE_PATCH_MEDIA_TYPE,
        &body,
    )
}

/// Whether Argo CD has an operation to run on `application`, or runs one.
pub(crate) fn operation_runs(application: &Value) -> bool {
    let asked = application
        .get("operation")
        .is_some_and(|operation| !operation.is_null());
    asked
        || matches!(
            application
                .pointer("/status/operationState/phase")
                .and_then(Value::as_str),
            Some("Running" | "Terminating")
        )
}

/// The merge patch that starts a sync of `application` (as read), as the server of Argo CD
/// writes it: who asked, the `hook` strategy (its default), the prune, and the sync
/// options and the retry of the spec.
pub fn sync_body(application: &Value, prune: bool, user: &str) -> Value {
    let policy = application.pointer("/spec/syncPolicy");
    let mut sync = Map::new();
    sync.insert("prune".to_string(), json!(prune));
    sync.insert("syncStrategy".to_string(), json!({ "hook": {} }));
    if let Some(options) = policy
        .and_then(|policy| policy.get("syncOptions"))
        .filter(|options| options.as_array().is_some_and(|list| !list.is_empty()))
    {
        sync.insert("syncOptions".to_string(), options.clone());
    }
    let mut operation = Map::new();
    operation.insert("initiatedBy".to_string(), json!({ "username": user }));
    operation.insert("sync".to_string(), Value::Object(sync));
    if let Some(retry) = policy
        .and_then(|policy| policy.get("retry"))
        .filter(|retry| retry.is_object())
    {
        operation.insert("retry".to_string(), retry.clone());
    }
    let metadata = |name: &str| application.pointer(&format!("/metadata/{name}")).cloned();
    json!({
        "metadata": {
            "uid": metadata("uid"),
            "resourceVersion": metadata("resourceVersion"),
        },
        "operation": operation,
    })
}

/// The sources of `application`: `spec.sources` when it has some, else `spec.source`.
fn sources(application: &Value) -> Vec<&Value> {
    let several: Vec<&Value> = application
        .pointer("/spec/sources")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .collect();
    if several.is_empty() {
        application.pointer("/spec/source").into_iter().collect()
    } else {
        several
    }
}

/// The revision each source of `application` asks for, `None` when it sets none.
fn targets(application: &Value) -> Vec<Option<String>> {
    sources(application)
        .into_iter()
        .take(MAX_SOURCES)
        .map(|source| shown(source.get("targetRevision")))
        .collect()
}

/// What the popup of a sync of `application` shows.
pub fn sync_facts(application: &Value) -> SyncFacts {
    let compared = |index: usize| {
        application
            .pointer(&format!("/status/sync/revisions/{index}"))
            .or_else(|| {
                application
                    .pointer("/status/sync/revision")
                    .filter(|_| index == 0)
            })
    };
    let sources = sources(application)
        .into_iter()
        .take(MAX_SOURCES)
        .enumerate()
        .map(|(index, source)| SyncSource {
            repository: shown(source.get("repoURL"))
                .map(|url| without_credentials(&url))
                .unwrap_or_default(),
            target: shown(source.get("targetRevision")),
            compared: shown(compared(index)),
        })
        .collect();
    let mut prunable: Vec<String> = application
        .pointer("/status/resources")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|resource| resource.get("requiresPruning").and_then(Value::as_bool) == Some(true))
        .map(|resource| {
            let kind = shown(resource.get("kind")).unwrap_or_default();
            let name = shown(resource.get("name")).unwrap_or_default();
            match shown(resource.get("namespace")) {
                Some(namespace) => format!("{kind} {namespace}/{name}"),
                None => format!("{kind} {name}"),
            }
        })
        .collect();
    let more = prunable.len().saturating_sub(SYNC_PRUNE_NAMES);
    prunable.truncate(SYNC_PRUNE_NAMES);
    SyncFacts {
        sources,
        prunable,
        more: u32::try_from(more).unwrap_or(u32::MAX),
    }
}

/// A text of the cluster as the popup shows it: display-safe, trimmed and cut; `None`
/// when it is empty or no text.
pub(crate) fn shown(value: Option<&Value>) -> Option<String> {
    let text = display_safe(value?.as_str()?.trim());
    let cut: String = text.chars().take(MAX_SHOWN_CHARS).collect();
    (!cut.is_empty()).then_some(cut)
}

/// `url` without the user name and the password it can carry
/// (`https://user:token@git.example.com/apps.git`).
pub(crate) fn without_credentials(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_string();
    };
    let authority = rest.find('/').unwrap_or(rest.len());
    match rest[..authority].rfind('@') {
        Some(at) => format!("{scheme}://{}", &rest[at + 1..]),
        None => url.to_string(),
    }
}

/// Whether cert-manager is issuing `certificate`: its `Issuing` condition is `True`.
fn is_issuing(certificate: &Value) -> bool {
    certificate
        .pointer("/status/conditions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|condition| {
            condition.get("type").and_then(Value::as_str) == Some(ISSUING)
                && condition.get("status").and_then(Value::as_str) == Some("True")
        })
}

/// `certificate` (as read) with its `Issuing` condition set at `at`, word for word as
/// `cmctl renew` sets it; the other conditions and the rest of the object are unchanged.
/// `None` when `at` is out of range.
pub fn renewed(mut certificate: Value, at: UnixMillis) -> Option<Value> {
    let mut condition = json!({
        "type": ISSUING,
        "status": "True",
        "reason": "ManuallyTriggered",
        "message": "Certificate re-issuance manually triggered",
        "lastTransitionTime": restart_time(at)?,
    });
    if let Some(generation) = certificate.pointer("/metadata/generation").cloned() {
        condition["observedGeneration"] = generation;
    }
    let status = certificate
        .as_object_mut()?
        .entry("status")
        .or_insert_with(|| json!({}));
    if !status.is_object() {
        *status = json!({});
    }
    let conditions = status
        .as_object_mut()?
        .entry("conditions")
        .or_insert_with(|| json!([]));
    if !conditions.is_array() {
        *conditions = json!([]);
    }
    let conditions = conditions.as_array_mut()?;
    match conditions
        .iter_mut()
        .find(|held| held.get("type").and_then(Value::as_str) == Some(ISSUING))
    {
        Some(held) => *held = condition,
        None => conditions.push(condition),
    }
    Some(certificate)
}
