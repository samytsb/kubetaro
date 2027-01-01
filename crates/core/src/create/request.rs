//! The two `POST` requests of one object: the dry run, then the one confirmed in the popup.
//!
//! - **One request each**: `POST {collection}?[dryRun=All&]fieldValidation=Strict`, the
//!   collection of the kind from [`ResourceSpec`], in the version the manifest names (the
//!   namespace, the group, the version and the plural checked first: an invalid one sends
//!   nothing and answers `protected.invalid_target`). Never a PUT nor an apply: an object
//!   that exists is refused, never changed.
//! - **No retry**, and a deadline of [`CREATE_DEADLINE`]. The transport's own single resend
//!   after a 401 credential refresh is unchanged: the server refused before it acted.
//! - **A 2xx answer** is [`CreateOutcome::Accepted`]; its body (the object, with the data of
//!   a Secret) is dropped unread.
//! - **Another answer** is read as the one of an edit ([`crate::edit`]): the message and the
//!   causes, display-safe and cut; for a Secret, the fields and reasons only. 403 is
//!   `create.forbidden` (the host adds the `kubectl auth can-i create` command and the
//!   user), 404 `create.not_found`, 409 `create.exists` when the reason is `AlreadyExists`,
//!   400 and 422 `create.invalid`, 401 (after the refresh) the re-login code, any other
//!   status `create.failed` with `param::STATUS`.
//! - **No answer**: for the real `POST`, a transport timeout, the connection lost once made
//!   or the deadline is `create.no_answer` (it may have been created); for the dry run the
//!   transport code, and `watch.unreachable` after the deadline. A failure before anything
//!   reached the server keeps its code.

use std::fmt;
use std::time::Duration;

use http::{Method, StatusCode, header};
use kd_api::codes::param;
use kd_api::edit::EditCause;
use kd_api::{Code, Kind, Params};
use serde_json::{Map, Value};

use crate::delete::{MAX_STATUS_BODY_BYTES, path_part};
use crate::edit::{refusal_status, status_answer};
use crate::live::{ApiRequest, ApiTransport, ResourceSpec, code_for_status, params_of};

/// The whole request has this deadline.
pub const CREATE_DEADLINE: Duration = Duration::from_secs(30);

/// The media type sent and asked for.
const JSON_MEDIA_TYPE: &str = "application/json";

/// The `reason` of the `Status` of a name that is taken. Another 409 is not one.
const ALREADY_EXISTS: &str = "AlreadyExists";

/// One `POST` of one object. `Debug` prints the target only, never the object.
#[derive(Clone, PartialEq, Eq)]
pub struct CreateRequest {
    /// API group, empty for the core group.
    pub group: String,
    /// API version, the one of the manifest.
    pub version: String,
    /// Plural resource name in URLs.
    pub plural: String,
    /// Namespace, `None` for a cluster-scoped kind.
    pub namespace: Option<String>,
    /// Name of the object, or the start of it (`generateName`).
    pub name: String,
    /// The real kind name (`Deployment`), for the parameters.
    pub kind_name: String,
    /// Whether the object is a Secret: the answers keep no message.
    pub secret: bool,
    /// `dryRun=All`: the API server checks the object and creates nothing.
    pub dry_run: bool,
    /// The object of the manifest.
    pub object: Value,
}

impl fmt::Debug for CreateRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CreateRequest")
            .field("group", &self.group)
            .field("version", &self.version)
            .field("plural", &self.plural)
            .field("namespace", &self.namespace)
            .field("name", &self.name)
            .field("kind_name", &self.kind_name)
            .field("dry_run", &self.dry_run)
            .finish_non_exhaustive()
    }
}

impl CreateRequest {
    /// The parameters of every failure: kind, namespace and name.
    pub fn params(&self) -> Params {
        params_of([
            (param::KIND, Some(self.kind_name.clone())),
            (param::NAMESPACE, self.namespace.clone()),
            (param::NAME, Some(self.name.clone())),
        ])
    }

    /// The one `POST`; `None` when the namespace, the group, the version or the plural
    /// cannot go in the path as one segment.
    pub fn build(&self) -> Option<ApiRequest> {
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
        let path = spec.collection_path(self.namespace.as_deref()).ok()?;
        let query = if self.dry_run {
            "dryRun=All&fieldValidation=Strict"
        } else {
            "fieldValidation=Strict"
        };
        let body = serde_json::to_vec(&self.object_sent()).ok()?;
        http::Request::builder()
            .method(Method::POST)
            .uri(format!("{path}?{query}"))
            .header(header::ACCEPT, JSON_MEDIA_TYPE)
            .header(header::CONTENT_TYPE, JSON_MEDIA_TYPE)
            .body(body)
            .ok()
    }

    /// The object, with the namespace of the path written in it: what the popup says is
    /// what the server reads.
    fn object_sent(&self) -> Value {
        let mut object = self.object.clone();
        if let Some(namespace) = &self.namespace
            && let Value::Object(object) = &mut object
            && let Value::Object(metadata) = object
                .entry("metadata")
                .or_insert_with(|| Value::Object(Map::new()))
        {
            metadata.insert("namespace".to_string(), Value::from(namespace.as_str()));
        }
        object
    }
}

/// What one `POST` gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CreateOutcome {
    /// The API server accepted it (2xx): for a dry run the object is valid, for the real
    /// one it is created.
    Accepted {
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
        /// The causes, in the server's order.
        causes: Vec<EditCause>,
    },
}

/// Sends the `POST` of `request` once, at most [`CREATE_DEADLINE`].
pub async fn send_create(transport: &dyn ApiTransport, request: &CreateRequest) -> CreateOutcome {
    match tokio::time::timeout(CREATE_DEADLINE, send_unbounded(transport, request)).await {
        Ok(outcome) => outcome,
        Err(_) => {
            let code = if request.dry_run {
                Code::WatchUnreachable
            } else {
                Code::CreateNoAnswer
            };
            failed(code, request, None, Params::new(), Vec::new())
        }
    }
}

/// [`send_create`] without its deadline.
async fn send_unbounded(transport: &dyn ApiTransport, request: &CreateRequest) -> CreateOutcome {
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
            // A connection lost once made may have carried the real POST: "may have been
            // created", never "unreachable". A dry run changes nothing.
            let code = if !request.dry_run && error.may_have_reached_server() {
                Code::CreateNoAnswer
            } else {
                error.code_of_change(Code::CreateFailed)
            };
            return failed(code, request, None, Params::new(), Vec::new());
        }
    };
    let status = response.status();
    if status.is_success() {
        // Dropped unread: the answer holds the object (the data of a Secret).
        drop(response);
        return CreateOutcome::Accepted {
            status: status.as_u16(),
        };
    }
    let mut extra = Params::new();
    let mut causes = Vec::new();
    let mut reason = None;
    let body = response.into_body().collect_limited(MAX_STATUS_BODY_BYTES);
    let body = body.await.unwrap_or_default();
    if let Some(answer) = status_answer(&body, request.secret) {
        if let Some(message) = answer.message {
            extra.insert(param::MESSAGE.to_string(), message);
        }
        causes = answer.causes;
        reason = answer.reason;
    }
    let code = match refusal_status(status, &body) {
        StatusCode::FORBIDDEN => Code::CreateForbidden,
        StatusCode::NOT_FOUND => Code::CreateNotFound,
        StatusCode::CONFLICT if reason.as_deref() == Some(ALREADY_EXISTS) => Code::CreateExists,
        StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY => Code::CreateInvalid,
        StatusCode::UNAUTHORIZED => code_for_status(status).unwrap_or(Code::CreateFailed),
        _ => {
            extra.insert(param::STATUS.to_string(), status.as_u16().to_string());
            Code::CreateFailed
        }
    };
    failed(code, request, Some(status.as_u16()), extra, causes)
}

/// A failure with the parameters of `request`, and `extra`.
fn failed(
    code: Code,
    request: &CreateRequest,
    status: Option<u16>,
    extra: Params,
    causes: Vec<EditCause>,
) -> CreateOutcome {
    let mut params = request.params();
    params.extend(extra);
    CreateOutcome::Failed {
        code,
        params,
        status,
        causes,
    }
}
