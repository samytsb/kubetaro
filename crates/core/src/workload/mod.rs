//! The simple writes of one object, after the user confirmed them in their popup: the
//! scale and the restart of a workload, the cordon (or uncordon) of a Node, the suspend
//! (or resume) of a CronJob. One JSON merge `PATCH` each.
//!
//! # Use
//!
//! ```no_run
//! # async fn run(transport: std::sync::Arc<dyn kd_core::live::ApiTransport>) {
//! use kd_core::workload::{WorkloadChange, WorkloadOutcome, WorkloadRequest, send_workload};
//!
//! let request = WorkloadRequest {
//!     group: "apps".to_string(),
//!     version: "v1".to_string(),
//!     plural: "deployments".to_string(),
//!     namespace: Some("payments".to_string()),
//!     name: "api".to_string(),
//!     uid: "0b7c1d4e-0000-4000-8000-000000000002".to_string(),
//!     kind_name: "Deployment".to_string(),
//!     change: WorkloadChange::Scale { replicas: 5 },
//! };
//! match send_workload(&*transport, &request).await {
//!     WorkloadOutcome::Applied { status } => { let _ = status; }
//!     WorkloadOutcome::Failed { code, .. } => { let _ = code; }
//! }
//! # }
//! ```
//!
//! # Rules
//!
//! - **One request**: `PATCH {object path}`, the path of that one object from
//!   [`ResourceSpec`] (namespaced, or cluster-scoped for a Node, when the namespace is
//!   `None`; the name, the namespace, and the group, version and plural from
//!   discovery checked first: an invalid one sends nothing and answers
//!   `protected.invalid_target`), with no query, `Accept: application/json` and
//!   `Content-Type: application/merge-patch+json`. Never a PUT, a strategic merge
//!   patch, an apply patch or the `scale` subresource; no `fieldManager`, no `force`,
//!   no `dryRun`.
//! - **The body** ([`WorkloadRequest::body`]) sets one value and carries
//!   `metadata.uid`, the uid the popup showed: the API server refuses a patch whose uid
//!   is not the object's, so a newer object of the same name is never changed. A merge
//!   patch has no uid precondition: the uid is an immutable field, and the server
//!   answers 422 Invalid with the cause `metadata.uid` ("field is immutable"), which
//!   this module reports as `*.conflict` (the object was replaced). No
//!   `resourceVersion`: the change sets one target value, and a lock would fail on
//!   every status update of a busy object. Keys are sorted.
//!   - Scale: `{"metadata":{"uid":"<uid>"},"spec":{"replicas":<n>}}`.
//!   - Restart (as `kubectl rollout restart`):
//!     `{"metadata":{"uid":"<uid>"},"spec":{"template":{"metadata":{"annotations":
//!     {"kubectl.kubernetes.io/restartedAt":"<RFC 3339>"}}}}}`, the time of the host
//!     ([`restart_time`]): a new value of the Pod template makes the controller replace
//!     its Pods.
//!   - Cordon or uncordon (as `kubectl cordon` and `kubectl uncordon`):
//!     `{"metadata":{"uid":"<uid>"},"spec":{"unschedulable":true}}` (`false` to
//!     uncordon).
//!   - Suspend or resume (of a CronJob):
//!     `{"metadata":{"uid":"<uid>"},"spec":{"suspend":true}}` (`false` to resume).
//! - **No retry**, and a deadline of [`WORKLOAD_DEADLINE`]. The transport's own single
//!   resend after a 401 credential refresh is unchanged: the server refused before it
//!   acted.
//! - **A 2xx answer** is [`WorkloadOutcome::Applied`]; its body is dropped unread.
//! - **Another answer**: the body is read up to [`MAX_STATUS_BODY_BYTES`]; only `kind`
//!   (`Status`), `message` and `details.causes` are parsed, display-safe and cut (as for
//!   an edit). 403 is `scale.forbidden`, `restart.forbidden`, `cordon.forbidden` or
//!   `suspend.forbidden` (the host adds the `kubectl auth can-i patch` command and the
//!   user), 404 `*.not_found`, 409 `*.conflict`, 400 and 422 `*.invalid` with the
//!   causes, except a 400 or 422 whose causes name `metadata.uid` (the uid shown is no
//!   longer the object's): `*.conflict`. 401 (after the refresh) is the re-login code,
//!   any other status `*.failed` with `param::STATUS`.
//! - **No answer** (a transport timeout, the connection lost once made, the body cut,
//!   the deadline) is `*.no_answer`: the change may have been applied. A failure before
//!   anything reached the server keeps its own code.
//! - The parameters always carry the real kind name, the namespace (none for a Node) and
//!   the name: never a body.
//!
//! Depends only on [`crate::live`], [`crate::edit`] (the parsing of a `Status`) and
//! `kd-api`.

use std::time::Duration;

use http::{Method, StatusCode, header};
use kd_api::codes::param;
use kd_api::edit::EditCause;
use kd_api::{Code, Kind, Params, UnixMillis};
use serde_json::{Value, json};

use crate::delete::{MAX_STATUS_BODY_BYTES, path_part};
use crate::edit::{refusal_status, status_answer};
use crate::live::{ApiTransport, ResourceSpec, code_for_status, params_of};

/// The whole request has this deadline (`*.no_answer` after it).
pub const WORKLOAD_DEADLINE: Duration = Duration::from_secs(30);

/// The annotation of the Pod template a restart sets, as `kubectl rollout restart`.
pub const RESTARTED_AT: &str = "kubectl.kubernetes.io/restartedAt";

/// The one media type asked for (a single `Accept` value).
const JSON_MEDIA_TYPE: &str = "application/json";

/// The media type of a JSON merge patch (RFC 7386).
const MERGE_PATCH_MEDIA_TYPE: &str = "application/merge-patch+json";

/// What the `PATCH` sets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkloadChange {
    /// `spec.replicas`.
    Scale {
        /// The replicas wanted.
        replicas: u32,
    },
    /// The `kubectl.kubernetes.io/restartedAt` annotation of `spec.template`.
    Restart {
        /// Its value: the time of the host, RFC 3339 ([`restart_time`]).
        at: String,
    },
    /// `spec.unschedulable` of a Node: `true` cordons it, `false` uncordons it.
    Cordon {
        /// The value to set.
        unschedulable: bool,
    },
    /// `spec.suspend` of a CronJob: `true` suspends it, `false` resumes it.
    Suspend {
        /// The value to set.
        suspend: bool,
    },
}

/// Which object to change, the uid the popup showed, and the change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkloadRequest {
    /// API group (`apps`).
    pub group: String,
    /// API version.
    pub version: String,
    /// Plural resource name in URLs.
    pub plural: String,
    /// Namespace of the object; `None` for a cluster-scoped one (a Node).
    pub namespace: Option<String>,
    /// Name of the object.
    pub name: String,
    /// The uid the patch carries.
    pub uid: String,
    /// The real kind name (`Deployment`), for the parameters.
    pub kind_name: String,
    /// What the patch sets.
    pub change: WorkloadChange,
}

impl WorkloadRequest {
    /// The parameters of every failure: kind, namespace (when it has one) and name.
    pub fn params(&self) -> Params {
        params_of([
            (param::KIND, Some(self.kind_name.clone())),
            (param::NAMESPACE, self.namespace.clone()),
            (param::NAME, Some(self.name.clone())),
        ])
    }

    /// The JSON merge patch: the change and `metadata.uid`.
    pub fn body(&self) -> Value {
        let spec = match &self.change {
            WorkloadChange::Scale { replicas } => json!({ "replicas": replicas }),
            WorkloadChange::Restart { at } => json!({
                "template": { "metadata": { "annotations": { RESTARTED_AT: at } } }
            }),
            WorkloadChange::Cordon { unschedulable } => json!({ "unschedulable": unschedulable }),
            WorkloadChange::Suspend { suspend } => json!({ "suspend": suspend }),
        };
        json!({ "metadata": { "uid": self.uid }, "spec": spec })
    }

    /// The one `PATCH` request; `None` when the name, the namespace, the group, the
    /// version or the plural cannot go in the path as one segment.
    pub fn build(&self) -> Option<crate::live::ApiRequest> {
        let parts_fit = path_part(&self.group, true)
            && path_part(&self.version, false)
            && path_part(&self.plural, false);
        if !parts_fit {
            return None;
        }
        let spec = ResourceSpec {
            // Only the group, version, plural and scope make the path.
            kind: Kind::Owner,
            group: self.group.clone(),
            version: self.version.clone(),
            plural: self.plural.clone(),
            namespaced: self.namespace.is_some(),
            metadata_only: false,
        };
        let path = spec
            .object_path(self.namespace.as_deref(), &self.name)
            .ok()?;
        let body = serde_json::to_vec(&self.body()).ok()?;
        http::Request::builder()
            .method(Method::PATCH)
            .uri(path)
            .header(header::ACCEPT, JSON_MEDIA_TYPE)
            .header(header::CONTENT_TYPE, MERGE_PATCH_MEDIA_TYPE)
            .body(body)
            .ok()
    }

    /// The codes of this change: forbidden, not found, conflict, invalid, failed, no
    /// answer.
    fn codes(&self) -> [Code; 6] {
        match self.change {
            WorkloadChange::Scale { .. } => [
                Code::ScaleForbidden,
                Code::ScaleNotFound,
                Code::ScaleConflict,
                Code::ScaleInvalid,
                Code::ScaleFailed,
                Code::ScaleNoAnswer,
            ],
            WorkloadChange::Restart { .. } => [
                Code::RestartForbidden,
                Code::RestartNotFound,
                Code::RestartConflict,
                Code::RestartInvalid,
                Code::RestartFailed,
                Code::RestartNoAnswer,
            ],
            WorkloadChange::Cordon { .. } => [
                Code::CordonForbidden,
                Code::CordonNotFound,
                Code::CordonConflict,
                Code::CordonInvalid,
                Code::CordonFailed,
                Code::CordonNoAnswer,
            ],
            WorkloadChange::Suspend { .. } => [
                Code::SuspendForbidden,
                Code::SuspendNotFound,
                Code::SuspendConflict,
                Code::SuspendInvalid,
                Code::SuspendFailed,
                Code::SuspendNoAnswer,
            ],
        }
    }
}

/// `at` as the value of the restart annotation: RFC 3339 in UTC, to the second
/// (`2026-12-17T09:30:00Z`); `None` when out of range.
pub fn restart_time(at: UnixMillis) -> Option<String> {
    jiff::Timestamp::from_second(at.div_euclid(1_000))
        .ok()
        .map(|timestamp| timestamp.strftime("%Y-%m-%dT%H:%M:%SZ").to_string())
}

/// What a scale, a restart, a cordon or a suspend gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkloadOutcome {
    /// The API server accepted it (2xx).
    Applied {
        /// The HTTP status.
        status: u16,
    },
    /// It was refused, or its answer is unknown.
    Failed {
        /// The code.
        code: Code,
        /// Its parameters (kind, namespace, name; the message, the status).
        params: Params,
        /// The HTTP status, when an answer came.
        status: Option<u16>,
        /// The causes of a 400 or a 422, in the server's order.
        causes: Vec<EditCause>,
    },
}

/// Sends the `PATCH` of `request` once, at most [`WORKLOAD_DEADLINE`].
pub async fn send_workload(
    transport: &dyn ApiTransport,
    request: &WorkloadRequest,
) -> WorkloadOutcome {
    match tokio::time::timeout(WORKLOAD_DEADLINE, send_unbounded(transport, request)).await {
        Ok(outcome) => outcome,
        Err(_) => {
            let [.., no_answer] = request.codes();
            failed(no_answer, request, None, Params::new(), Vec::new())
        }
    }
}

/// [`send_workload`] without its deadline.
async fn send_unbounded(
    transport: &dyn ApiTransport,
    request: &WorkloadRequest,
) -> WorkloadOutcome {
    let [forbidden, not_found, conflict, invalid, other, no_answer] = request.codes();
    let Some(built) = request.build() else {
        return failed(
            Code::ProtectedInvalidTarget,
            request,
            None,
            Params::new(),
            Vec::new(),
        );
    };
    let response = match transport.send(built).await {
        Ok(response) => response,
        Err(error) => {
            // A connection lost once made may have carried the PATCH: "may have been
            // applied", never "unreachable".
            let code = if error.may_have_reached_server() {
                no_answer
            } else {
                error.code_of_change(other)
            };
            return failed(code, request, None, Params::new(), Vec::new());
        }
    };
    let status = response.status();
    if status.is_success() {
        drop(response);
        return WorkloadOutcome::Applied {
            status: status.as_u16(),
        };
    }
    let mut extra = Params::new();
    let mut causes = Vec::new();
    let body = response.into_body().collect_limited(MAX_STATUS_BODY_BYTES);
    let body = body.await.unwrap_or_default();
    if let Some(answer) = status_answer(&body, false) {
        if let Some(message) = answer.message {
            extra.insert(param::MESSAGE.to_string(), message);
        }
        causes = answer.causes;
    }
    let code = match refusal_status(status, &body) {
        StatusCode::FORBIDDEN => forbidden,
        StatusCode::NOT_FOUND => not_found,
        StatusCode::CONFLICT => conflict,
        // The uid sent is not the object's: it was replaced since the popup showed it.
        StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY
            if causes.iter().any(names_the_uid) =>
        {
            conflict
        }
        StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY => invalid,
        StatusCode::UNAUTHORIZED => code_for_status(status).unwrap_or(other),
        _ => {
            extra.insert(param::STATUS.to_string(), status.as_u16().to_string());
            other
        }
    };
    failed(code, request, Some(status.as_u16()), extra, causes)
}

/// Whether a cause of a refusal is about `metadata.uid`: the API server checks the uid
/// of a patch as an immutable field (`field is immutable`), never as a precondition.
fn names_the_uid(cause: &EditCause) -> bool {
    cause.field.as_deref() == Some("metadata.uid")
}

/// A failure with the parameters of `request`, and `extra`.
fn failed(
    code: Code,
    request: &WorkloadRequest,
    status: Option<u16>,
    extra: Params,
    causes: Vec<EditCause>,
) -> WorkloadOutcome {
    let mut params = request.params();
    params.extend(extra);
    WorkloadOutcome::Failed {
        code,
        params,
        status,
        causes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deployment(change: WorkloadChange) -> WorkloadRequest {
        WorkloadRequest {
            group: "apps".to_string(),
            version: "v1".to_string(),
            plural: "deployments".to_string(),
            namespace: Some("payments".to_string()),
            name: "api".to_string(),
            uid: "0b7c1d4e-0000-4000-8000-000000000002".to_string(),
            kind_name: "Deployment".to_string(),
            change,
        }
    }

    fn header(request: &crate::live::ApiRequest, name: header::HeaderName) -> Vec<&str> {
        request
            .headers()
            .get_all(name)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .collect()
    }

    #[test]
    fn a_scale_is_one_merge_patch_of_the_replicas_with_the_uid() {
        let request = deployment(WorkloadChange::Scale { replicas: 5 });
        let built = request.build().expect("a valid target");
        assert_eq!(built.method(), Method::PATCH);
        assert_eq!(
            built.uri().to_string(),
            "/apis/apps/v1/namespaces/payments/deployments/api"
        );
        assert_eq!(built.uri().query(), None, "no dryRun, no fieldManager");
        assert_eq!(header(&built, header::ACCEPT), ["application/json"]);
        assert_eq!(
            header(&built, header::CONTENT_TYPE),
            ["application/merge-patch+json"]
        );
        assert_eq!(
            String::from_utf8_lossy(built.body()),
            r#"{"metadata":{"uid":"0b7c1d4e-0000-4000-8000-000000000002"},"spec":{"replicas":5}}"#
        );
        // Zero is a scale too.
        let zero = deployment(WorkloadChange::Scale { replicas: 0 });
        assert_eq!(
            zero.body(),
            json!({"metadata": {"uid": "0b7c1d4e-0000-4000-8000-000000000002"},
                "spec": {"replicas": 0}})
        );
        assert_eq!(
            request.params().get(param::NAMESPACE).map(String::as_str),
            Some("payments")
        );
    }

    #[test]
    fn a_restart_sets_the_annotation_of_the_pod_template_with_the_uid() {
        let at = restart_time(1_797_500_000_123).expect("in range");
        assert_eq!(at, "2026-12-17T09:33:20Z");
        let request = WorkloadRequest {
            group: "apps".to_string(),
            version: "v1".to_string(),
            plural: "statefulsets".to_string(),
            namespace: Some("data".to_string()),
            name: "db".to_string(),
            uid: "uid-db".to_string(),
            kind_name: "StatefulSet".to_string(),
            change: WorkloadChange::Restart { at },
        };
        let built = request.build().expect("a valid target");
        assert_eq!(built.method(), Method::PATCH);
        assert_eq!(
            built.uri().to_string(),
            "/apis/apps/v1/namespaces/data/statefulsets/db"
        );
        assert_eq!(
            header(&built, header::CONTENT_TYPE),
            ["application/merge-patch+json"]
        );
        assert_eq!(
            String::from_utf8_lossy(built.body()),
            r#"{"metadata":{"uid":"uid-db"},"spec":{"template":{"metadata":{"annotations":{"kubectl.kubernetes.io/restartedAt":"2026-12-17T09:33:20Z"}}}}}"#
        );
    }

    #[test]
    fn a_target_that_cannot_go_in_the_path_builds_nothing() {
        for (group, plural, name, namespace) in [
            ("apps", "deployments", "a/b", "payments"),
            ("apps", "deployments", "..", "payments"),
            ("apps", "deployments", "api", "pay/ments"),
            ("apps", "deployments", "", "payments"),
            ("ap?ps", "deployments", "api", "payments"),
            ("apps", "deploy ments", "api", "payments"),
        ] {
            let mut request = deployment(WorkloadChange::Scale { replicas: 1 });
            request.group = group.to_string();
            request.plural = plural.to_string();
            request.name = name.to_string();
            request.namespace = Some(namespace.to_string());
            assert!(
                request.build().is_none(),
                "{group} {plural} {name} {namespace}"
            );
        }
    }

    #[test]
    fn a_cordon_patches_the_node_with_no_namespace_and_a_suspend_the_cron_job() {
        let node = |unschedulable: bool| WorkloadRequest {
            group: String::new(),
            version: "v1".to_string(),
            plural: "nodes".to_string(),
            namespace: None,
            name: "worker-1".to_string(),
            uid: "uid-node".to_string(),
            kind_name: "Node".to_string(),
            change: WorkloadChange::Cordon { unschedulable },
        };
        let built = node(true).build().expect("a valid target");
        assert_eq!(built.method(), Method::PATCH);
        assert_eq!(built.uri().to_string(), "/api/v1/nodes/worker-1");
        assert_eq!(header(&built, header::ACCEPT), ["application/json"]);
        assert_eq!(
            header(&built, header::CONTENT_TYPE),
            ["application/merge-patch+json"]
        );
        assert_eq!(
            String::from_utf8_lossy(built.body()),
            r#"{"metadata":{"uid":"uid-node"},"spec":{"unschedulable":true}}"#
        );
        assert_eq!(
            String::from_utf8_lossy(node(false).build().expect("a valid target").body()),
            r#"{"metadata":{"uid":"uid-node"},"spec":{"unschedulable":false}}"#
        );
        // No namespace in the parameters of a Node.
        let params = node(true).params();
        assert_eq!(params.get(param::NAMESPACE), None);
        assert_eq!(
            params.get(param::NAME).map(String::as_str),
            Some("worker-1")
        );
        assert_eq!(node(true).codes()[0], Code::CordonForbidden);

        let cron_job = |suspend: bool| WorkloadRequest {
            group: "batch".to_string(),
            version: "v1".to_string(),
            plural: "cronjobs".to_string(),
            namespace: Some("payments".to_string()),
            name: "backup".to_string(),
            uid: "uid-cron".to_string(),
            kind_name: "CronJob".to_string(),
            change: WorkloadChange::Suspend { suspend },
        };
        let built = cron_job(true).build().expect("a valid target");
        assert_eq!(
            built.uri().to_string(),
            "/apis/batch/v1/namespaces/payments/cronjobs/backup"
        );
        assert_eq!(built.uri().query(), None);
        assert_eq!(
            String::from_utf8_lossy(built.body()),
            r#"{"metadata":{"uid":"uid-cron"},"spec":{"suspend":true}}"#
        );
        assert_eq!(
            String::from_utf8_lossy(cron_job(false).build().expect("a valid target").body()),
            r#"{"metadata":{"uid":"uid-cron"},"spec":{"suspend":false}}"#
        );
        assert_eq!(cron_job(false).codes()[5], Code::SuspendNoAnswer);
    }
}
