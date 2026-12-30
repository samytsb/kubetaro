//! What the writes that read before they write have in common: one `GET` of an object, one
//! request that changes it, and the `read.*` and `write.*` codes of their answers.
//! [`crate::operate`] and [`crate::rollout`] build the requests; nothing here knows what they
//! mean.
//!
//! - **No retry**: each request leaves once, within [`REQUEST_DEADLINE`]. The transport's
//!   own single resend after a 401 credential refresh is unchanged: the server refused
//!   before it acted.
//! - **An error answer** is read up to [`MAX_STATUS_BODY_BYTES`]: only `kind` (`Status`),
//!   `message` and `details.causes` are parsed, display-safe and cut. 403 is
//!   `write.forbidden`, 404 `write.not_found`, 409 `write.conflict`, 400 and 422
//!   `write.invalid` with the causes, except when a cause names `metadata.uid` (the uid
//!   shown is no longer the object's): `write.conflict`. 401 (after the refresh) is the
//!   re-login code, any other status `write.failed` with `param::STATUS`. A read that is
//!   refused is `read.forbidden`, one that fails `read.failed`: no change was refused.
//! - **No answer to a change** (a transport timeout, the connection lost once made, the
//!   deadline) is `write.no_answer`: it may have been applied. A read that has no answer
//!   changed nothing, and keeps the code of the transport.

use std::time::Duration;

use http::{Method, StatusCode, header};
use kd_api::codes::param;
use kd_api::edit::EditCause;
use kd_api::{Code, Kind, Params};
use serde_json::Value;

use crate::decode_meta::METADATA_OBJECT_MEDIA_TYPE;
use crate::delete::{MAX_STATUS_BODY_BYTES, path_part};
use crate::edit::{refusal_status, status_answer};
use crate::live::{ApiRequest, ApiTransport, HasCode, ResourceSpec, code_for_status, params_of};
use crate::watch::media::is_metadata_object_kind;

/// Each request has this deadline.
pub const REQUEST_DEADLINE: Duration = Duration::from_secs(30);

/// The most bytes of the object read (an object is at most 1.5 MiB in etcd).
pub(crate) const MAX_OBJECT_BYTES: usize = 3 * 1024 * 1024;

/// The media type asked for, and of a whole object sent.
pub(crate) const JSON_MEDIA_TYPE: &str = "application/json";

/// The media type of a JSON merge patch (RFC 7386).
pub(crate) const MERGE_PATCH_MEDIA_TYPE: &str = "application/merge-patch+json";

/// The media type of a JSON patch (RFC 6902).
pub(crate) const JSON_PATCH_MEDIA_TYPE: &str = "application/json-patch+json";

/// Which request of a confirmed write failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteStep {
    /// The read of the object: nothing was changed.
    Read,
    /// The list of the objects it controls (its ReplicaSets, its AnalysisRuns): nothing was
    /// changed.
    List,
    /// The request that changes it.
    Write,
}

/// Which object a write is about, and the uid its popup showed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteObject {
    /// API group (`argoproj.io`), empty for the core group.
    pub group: String,
    /// API version.
    pub version: String,
    /// Plural resource name in URLs.
    pub plural: String,
    /// Namespace of the object; `None` for a cluster-scoped one.
    pub namespace: Option<String>,
    /// Name of the object.
    pub name: String,
    /// The uid the popup showed: the object must still have it.
    pub uid: String,
    /// The real kind name (`Application`), for the parameters.
    pub kind_name: String,
}

impl WriteObject {
    /// The parameters of every failure: kind, namespace (when it has one) and name.
    pub fn params(&self) -> Params {
        params_of([
            (param::KIND, Some(self.kind_name.clone())),
            (param::NAMESPACE, self.namespace.clone()),
            (param::NAME, Some(self.name.clone())),
        ])
    }

    /// The path of the object; `None` when a part of it cannot go in a path as one
    /// segment (nothing is sent then).
    pub fn path(&self) -> Option<String> {
        let parts_fit = path_part(&self.group, true)
            && path_part(&self.version, false)
            && path_part(&self.plural, false);
        if !parts_fit {
            return None;
        }
        ResourceSpec {
            // Only the group, version, plural and scope make the path.
            kind: Kind::Owner,
            group: self.group.clone(),
            version: self.version.clone(),
            plural: self.plural.clone(),
            namespaced: self.namespace.is_some(),
            metadata_only: false,
        }
        .object_path(self.namespace.as_deref(), &self.name)
        .ok()
    }

    /// Whether `object`, as read, is still the one the popup showed.
    pub(crate) fn is(&self, object: &Value) -> bool {
        object.pointer("/metadata/uid").and_then(Value::as_str) == Some(self.uid.as_str())
    }
}

/// Why a request was refused, or why its answer is unknown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    /// The code (`read.*`, `write.*`, a transport code, the re-login code of a 401).
    pub code: Code,
    /// Its parameters: the kind, the namespace and the name of the object, the message
    /// and the status of the server.
    pub params: Params,
    /// The HTTP status, when an answer came.
    pub status: Option<u16>,
    /// The causes of a 400 or a 422, in the server's order.
    pub causes: Vec<EditCause>,
    /// The request that failed.
    pub step: WriteStep,
}

impl Refused {
    /// A refusal of `object` with a code and nothing else.
    pub(crate) fn of(object: &WriteObject, code: Code, step: WriteStep) -> Self {
        Self {
            code,
            params: object.params(),
            status: None,
            causes: Vec::new(),
            step,
        }
    }

    /// The same, about the list of the `kind` that the object controls ("ReplicaSets"): the
    /// object itself was read.
    pub(crate) fn of_the_list(mut self, kind: &str) -> Self {
        self.step = WriteStep::List;
        self.params
            .insert(param::KIND.to_string(), kind.to_string());
        self.params.remove(param::NAME);
        self
    }
}

/// A request with a JSON body, on `path`.
pub(crate) fn json_request(
    method: Method,
    path: &str,
    media_type: &str,
    body: &Value,
) -> Option<ApiRequest> {
    http::Request::builder()
        .method(method)
        .uri(path)
        .header(header::ACCEPT, JSON_MEDIA_TYPE)
        .header(header::CONTENT_TYPE, media_type)
        .body(serde_json::to_vec(body).ok()?)
        .ok()
}

/// Reads `path` once (`Accept: application/json`): the JSON of the answer. Its failures
/// carry the parameters of `object`.
pub(crate) async fn read_json(
    transport: &dyn ApiTransport,
    object: &WriteObject,
    path: &str,
    limit: usize,
) -> Result<Value, Refused> {
    read_as(transport, object, path, limit, JSON_MEDIA_TYPE).await
}

/// Reads the metadata of `object` once, and nothing else of it, and checks it is still the
/// one its popup showed (`write.conflict` otherwise): for a change of the metadata of any
/// object, a Secret too.
pub(crate) async fn read_metadata(
    transport: &dyn ApiTransport,
    object: &WriteObject,
) -> Result<Value, Refused> {
    let refused = |code: Code| Refused::of(object, code, WriteStep::Read);
    let path = object
        .path()
        .ok_or_else(|| refused(Code::ProtectedInvalidTarget))?;
    let accept = METADATA_OBJECT_MEDIA_TYPE;
    let read = read_as(transport, object, &path, MAX_OBJECT_BYTES, accept).await?;
    // A server that does not know the form sends the whole object: it is dropped.
    if !is_metadata_object_kind(read.get("kind").and_then(Value::as_str)) {
        return Err(refused(Code::WatchMetadataUnsupported));
    }
    if !object.is(&read) {
        return Err(refused(Code::WriteConflict));
    }
    Ok(read)
}

/// [`read_json`], in the form `accept`.
async fn read_as(
    transport: &dyn ApiTransport,
    object: &WriteObject,
    path: &str,
    limit: usize,
    accept: &'static str,
) -> Result<Value, Refused> {
    let refused = |code: Code| Refused::of(object, code, WriteStep::Read);
    let request = http::Request::builder()
        .method(Method::GET)
        .uri(path)
        .header(header::ACCEPT, accept)
        .body(Vec::new())
        .map_err(|_| refused(Code::ProtectedInvalidTarget))?;
    let read = async {
        let response = transport
            .send(request)
            .await
            .map_err(|error| refused(error.code()))?;
        let status = response.status();
        if !status.is_success() {
            let body = response
                .into_body()
                .collect_limited(MAX_STATUS_BODY_BYTES)
                .await
                .unwrap_or_default();
            return Err(refusal(object, status, &body, WriteStep::Read));
        }
        let body = response
            .into_body()
            .collect_limited(limit)
            .await
            .map_err(|error| refused(error.code()))?;
        serde_json::from_slice::<Value>(&body).map_err(|_| refused(Code::ReadFailed))
    };
    match tokio::time::timeout(REQUEST_DEADLINE, read).await {
        Ok(answer) => answer,
        // As when the transport gives up first (its own delay is the same): the cluster
        // refused nothing.
        Err(_) => Err(refused(Code::WatchUnreachable)),
    }
}

/// Reads `object` once, and checks it is still the one its popup showed
/// (`write.conflict` otherwise).
pub(crate) async fn read_object(
    transport: &dyn ApiTransport,
    object: &WriteObject,
) -> Result<Value, Refused> {
    let Some(path) = object.path() else {
        return Err(Refused::of(
            object,
            Code::ProtectedInvalidTarget,
            WriteStep::Read,
        ));
    };
    let read = read_json(transport, object, &path, MAX_OBJECT_BYTES).await?;
    if !object.is(&read) {
        return Err(Refused::of(object, Code::WriteConflict, WriteStep::Read));
    }
    Ok(read)
}

/// Sends the change `request` once: the status of a 2xx answer, whose body is dropped
/// unread.
pub(crate) async fn send_change(
    transport: &dyn ApiTransport,
    object: &WriteObject,
    request: ApiRequest,
) -> Result<u16, Refused> {
    let refused = |code: Code| Refused::of(object, code, WriteStep::Write);
    let send = async {
        let response = match transport.send(request).await {
            Ok(response) => response,
            // A connection lost once made may have carried the change: "may have been
            // applied", never "unreachable".
            Err(error) if error.may_have_reached_server() => {
                return Err(refused(Code::WriteNoAnswer));
            }
            Err(error) => return Err(refused(error.code_of_change(Code::WriteFailed))),
        };
        let status = response.status();
        if status.is_success() {
            drop(response);
            return Ok(status.as_u16());
        }
        let body = response
            .into_body()
            .collect_limited(MAX_STATUS_BODY_BYTES)
            .await
            .unwrap_or_default();
        Err(refusal(object, status, &body, WriteStep::Write))
    };
    match tokio::time::timeout(REQUEST_DEADLINE, send).await {
        Ok(answer) => answer,
        Err(_) => Err(refused(Code::WriteNoAnswer)),
    }
}

/// The refusal of an error answer: its code, the message and the causes of its `Status`.
pub(crate) fn refusal(
    object: &WriteObject,
    status: StatusCode,
    body: &[u8],
    step: WriteStep,
) -> Refused {
    let (forbidden, failed) = match step {
        WriteStep::Read | WriteStep::List => (Code::ReadForbidden, Code::ReadFailed),
        WriteStep::Write => (Code::WriteForbidden, Code::WriteFailed),
    };
    let mut refused = Refused::of(object, failed, step);
    refused.status = Some(status.as_u16());
    let mut causes = Vec::new();
    if let Some(answer) = status_answer(body, false) {
        if let Some(message) = answer.message {
            refused.params.insert(param::MESSAGE.to_string(), message);
        }
        causes = answer.causes;
    }
    refused.code = match refusal_status(status, body) {
        StatusCode::FORBIDDEN => forbidden,
        StatusCode::NOT_FOUND => Code::WriteNotFound,
        StatusCode::CONFLICT => Code::WriteConflict,
        // The uid sent is not the object's: it was replaced since the popup showed it.
        StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY
            if causes
                .iter()
                .any(|cause| cause.field.as_deref() == Some("metadata.uid")) =>
        {
            Code::WriteConflict
        }
        StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY if step == WriteStep::Write => {
            Code::WriteInvalid
        }
        StatusCode::UNAUTHORIZED => code_for_status(status).unwrap_or(failed),
        _ => {
            refused
                .params
                .insert(param::STATUS.to_string(), status.as_u16().to_string());
            failed
        }
    };
    if refused.code == Code::WriteInvalid {
        refused.causes = causes;
    }
    refused
}
