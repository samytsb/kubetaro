//! The delete of one object, after the user confirmed it in its popup.
//!
//! # Use
//!
//! ```no_run
//! # async fn run(transport: std::sync::Arc<dyn kd_core::live::ApiTransport>) {
//! use kd_core::delete::{DeleteOutcome, DeleteRequest, delete_object};
//!
//! let request = DeleteRequest {
//!     group: String::new(),
//!     version: "v1".to_string(),
//!     plural: "pods".to_string(),
//!     namespace: Some("payments".to_string()),
//!     name: "api-0".to_string(),
//!     uid: "0b7c1d4e-0000-4000-8000-000000000001".to_string(),
//!     kind_name: "Pod".to_string(),
//!     force: false,
//! };
//! match delete_object(&*transport, &request).await {
//!     DeleteOutcome::Requested { status } => { let _ = status; }
//!     DeleteOutcome::Failed { code, params, status } => { let _ = (code, params, status); }
//! }
//! # }
//! ```
//!
//! # Rules
//!
//! - **One request**: `DELETE {object path}`, the path of that one object from
//!   [`ResourceSpec`] (the name, the namespace, and the group, version and plural from
//!   discovery checked first: an invalid one sends nothing and answers
//!   `protected.invalid_target`), never a collection path, never
//!   `deletecollection`, no `dryRun`, and no `gracePeriodSeconds` but the 0 of
//!   [`DeleteRequest::force`] (a Pod whose Node does not answer). Built with
//!   `kube::core::Request::delete`, `Accept: application/json`, and the body exactly
//!   `{"propagationPolicy":"Background","preconditions":{"uid":"<uid>"}}`: the
//!   dependents are deleted by the garbage collector in the background, and the uid
//!   the dialog showed must still be the object's, or the API server answers 409 and
//!   deletes nothing (a newer object with the same name is never deleted).
//! - **No retry**, and a deadline of [`DELETE_DEADLINE`]. The transport's own single
//!   resend after a 401 credential refresh is unchanged: the server refused before it
//!   acted.
//! - **A 2xx answer** is [`DeleteOutcome::Requested`]; its body is dropped unread (the
//!   answer to the delete of a Secret holds its data).
//! - **Another answer**: the body is read up to [`MAX_STATUS_BODY_BYTES`]; only `kind`
//!   (`Status`) and `message` are parsed, and the message goes into `param::MESSAGE`
//!   made display-safe and cut at [`MAX_MESSAGE_CHARS`] characters. 403 is
//!   `delete.forbidden` (the host adds the `kubectl auth can-i delete` command and the
//!   user), 404 `delete.not_found`, 409 `delete.conflict`, 401 (after the refresh) the
//!   re-login code, any other status `delete.failed` with `param::STATUS`.
//! - **No answer** (a transport timeout, the connection lost once made, the body cut,
//!   the deadline: see [`TransportError::may_have_reached_server`]) is
//!   `delete.no_answer`: the request may have reached the server. A failure before
//!   anything reached it (connecting, TLS, proxy, credentials) keeps its own code.
//! - The parameters always carry the real kind name, the name, and the namespace when
//!   there is one: never a body, never Secret data.
//!
//! Depends only on [`crate::live`], the reading of a refusal of `crate::edit`, and `kd-api`.
//!
//! [`TransportError::may_have_reached_server`]: crate::live::TransportError::may_have_reached_server

use std::time::Duration;

use http::{HeaderValue, StatusCode, header};
use kd_api::codes::param;
use kd_api::text::display_safe;
use kd_api::{Code, Kind, Params};
use kube_core::Request;
use kube_core::params::{DeleteParams, Preconditions, PropagationPolicy};
use serde::Deserialize;

use crate::edit::refusal_status;
use crate::live::{ApiTransport, ResourceSpec, code_for_status, params_of};
use crate::model::text::clean_message;

/// The whole request has this deadline (`delete.no_answer` after it).
pub const DELETE_DEADLINE: Duration = Duration::from_secs(30);

/// Largest error body read (a `Status`); a longer one is not parsed.
pub const MAX_STATUS_BODY_BYTES: usize = 64 * 1024;

/// Longest server message kept, in characters (then "…").
pub const MAX_MESSAGE_CHARS: usize = 300;

/// The one media type asked for (a single `Accept` value).
const JSON_MEDIA_TYPE: &str = "application/json";

/// Which object to delete, and the uid the dialog showed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeleteRequest {
    /// API group, empty for the core group.
    pub group: String,
    /// API version.
    pub version: String,
    /// Plural resource name in URLs.
    pub plural: String,
    /// Namespace, `None` for a cluster-scoped object.
    pub namespace: Option<String>,
    /// Name of the object.
    pub name: String,
    /// The uid sent as precondition.
    pub uid: String,
    /// The real kind name (`Deployment`), for the parameters.
    pub kind_name: String,
    /// Delete it at once (`gracePeriodSeconds: 0`), as `kubectl delete --force` does: the API
    /// server forgets the Pod without waiting for its Node.
    pub force: bool,
}

impl DeleteRequest {
    /// The parameters of every failure: kind, namespace and name.
    pub fn params(&self) -> Params {
        params_of([
            (param::KIND, Some(self.kind_name.clone())),
            (param::NAMESPACE, self.namespace.clone()),
            (param::NAME, Some(self.name.clone())),
        ])
    }

    /// The one `DELETE` request; `None` when the name, the namespace, the group, the
    /// version or the plural cannot go in the path as one segment (a `?`, a `/` or a
    /// `..` would make it another request: a collection, a deletecollection).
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
        let namespace = self.namespace.as_deref();
        // `object_path` checks the name; the request is built on the collection.
        spec.object_path(namespace, &self.name).ok()?;
        let collection = spec.collection_path(namespace).ok()?;
        let params = DeleteParams {
            grace_period_seconds: self.force.then_some(0),
            propagation_policy: Some(PropagationPolicy::Background),
            preconditions: Some(Preconditions {
                uid: Some(self.uid.clone()),
                resource_version: None,
            }),
            ..DeleteParams::default()
        };
        let mut built = Request::new(collection).delete(&self.name, &params).ok()?;
        built
            .headers_mut()
            .insert(header::ACCEPT, HeaderValue::from_static(JSON_MEDIA_TYPE));
        Some(built)
    }
}

/// Whether a group, version or plural from discovery is one plain path segment:
/// lower-case letters, digits, `-` and `.`, never `.` or `..`, and empty only where
/// `may_be_empty` (the core group).
pub(crate) fn path_part(text: &str, may_be_empty: bool) -> bool {
    if text.is_empty() {
        return may_be_empty;
    }
    text != "."
        && text != ".."
        && text.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-' || byte == b'.'
        })
}

/// What a delete gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeleteOutcome {
    /// The API server accepted it (2xx): the object goes away (after its finalizers).
    Requested {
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
    },
}

/// Deletes the object of `request`: one `DELETE`, at most [`DELETE_DEADLINE`].
pub async fn delete_object(transport: &dyn ApiTransport, request: &DeleteRequest) -> DeleteOutcome {
    match tokio::time::timeout(DELETE_DEADLINE, delete_unbounded(transport, request)).await {
        Ok(outcome) => outcome,
        Err(_) => failed(Code::DeleteNoAnswer, request, None, Params::new()),
    }
}

/// [`delete_object`] without its deadline.
async fn delete_unbounded(transport: &dyn ApiTransport, request: &DeleteRequest) -> DeleteOutcome {
    let Some(built) = request.build() else {
        return failed(Code::ProtectedInvalidTarget, request, None, Params::new());
    };
    let response = match transport.send(built).await {
        Ok(response) => response,
        Err(error) => {
            // A connection lost once made may have carried the request: "may have been
            // deleted", never "unreachable".
            let code = if error.may_have_reached_server() {
                Code::DeleteNoAnswer
            } else {
                error.code_of_change(Code::DeleteFailed)
            };
            return failed(code, request, None, Params::new());
        }
    };
    let status = response.status();
    if status.is_success() {
        // Dropped unread: the answer to the delete of a Secret holds its data.
        drop(response);
        return DeleteOutcome::Requested {
            status: status.as_u16(),
        };
    }
    let mut extra = Params::new();
    let body = response.into_body().collect_limited(MAX_STATUS_BODY_BYTES);
    let body = body.await.unwrap_or_default();
    if let Some(message) = status_message(&body) {
        extra.insert(param::MESSAGE.to_string(), message);
    }
    let code = match refusal_status(status, &body) {
        StatusCode::FORBIDDEN => Code::DeleteForbidden,
        StatusCode::NOT_FOUND => Code::DeleteNotFound,
        StatusCode::CONFLICT => Code::DeleteConflict,
        StatusCode::UNAUTHORIZED => code_for_status(status).unwrap_or(Code::DeleteFailed),
        _ => {
            extra.insert(param::STATUS.to_string(), status.as_u16().to_string());
            Code::DeleteFailed
        }
    };
    failed(code, request, Some(status.as_u16()), extra)
}

/// A failure with the parameters of `request`, and `extra`.
fn failed(
    code: Code,
    request: &DeleteRequest,
    status: Option<u16>,
    extra: Params,
) -> DeleteOutcome {
    let mut params = request.params();
    params.extend(extra);
    DeleteOutcome::Failed {
        code,
        params,
        status,
    }
}

/// The two fields read from an error answer.
#[derive(Deserialize)]
struct StatusBody {
    #[serde(default)]
    kind: String,
    #[serde(default)]
    message: Option<String>,
}

/// The `message` of a Kubernetes `Status` body, without its secrets, display-safe and cut at
/// [`MAX_MESSAGE_CHARS`] characters with "…"; `None` for anything else.
pub fn status_message(body: &[u8]) -> Option<String> {
    let status: StatusBody = serde_json::from_slice(body).ok()?;
    if status.kind != "Status" {
        return None;
    }
    let message = status.message?;
    let clean = clean_message(message.trim());
    let safe = display_safe(&clean);
    if safe.is_empty() {
        return None;
    }
    if safe.chars().count() <= MAX_MESSAGE_CHARS {
        return Some(safe.into_owned());
    }
    let mut cut: String = safe.chars().take(MAX_MESSAGE_CHARS).collect();
    cut.push('…');
    Some(cut)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_status_message_is_made_safe_and_cut() {
        let body =
            serde_json::json!({"kind": "Status", "message": "pods \"api-0\" is forbidden\u{202e}"});
        let message = status_message(body.to_string().as_bytes());
        assert!(
            message
                .as_deref()
                .is_some_and(|text| !text.contains('\u{202e}')),
            "{message:?}"
        );
        let quoted = serde_json::json!({"kind": "Status",
            "message": "Post \"https://bot:kd-witness@hook.test/x\": refused"});
        assert_eq!(
            status_message(quoted.to_string().as_bytes()).as_deref(),
            Some("Post \"https://hook.test/x\": refused")
        );
        let long = serde_json::json!({"kind": "Status", "message": "x".repeat(400)});
        let cut = status_message(long.to_string().as_bytes()).unwrap_or_default();
        assert_eq!(cut.chars().count(), MAX_MESSAGE_CHARS + 1);
        assert!(cut.ends_with('…'));
        let other = serde_json::json!({"kind": "Pod", "message": "x"});
        assert_eq!(status_message(other.to_string().as_bytes()), None);
        assert_eq!(status_message(b"not json"), None);
    }
}
