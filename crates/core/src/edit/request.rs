//! The two `PATCH` requests of an edit: the dry run, then the one confirmed in the popup.
//!
//! - **One request each**: `PATCH {object path}?[dryRun=All&]fieldValidation=Strict`,
//!   the path of that one object from [`ResourceSpec`] (the name, the namespace, and the
//!   group, version and plural checked first: an invalid one sends nothing and answers
//!   `protected.invalid_target`), with `Content-Type: application/merge-patch+json`,
//!   `Accept: application/json`, and the body the JSON of the patch. Never a PUT, a
//!   strategic merge patch or an apply patch; no `fieldManager`, no `force`.
//! - **No retry**, and a deadline of [`EDIT_DEADLINE`]. The transport's own single
//!   resend after a 401 credential refresh is unchanged: the server refused before it
//!   acted.
//! - **A 2xx answer** is [`EditOutcome::Accepted`]; its body (the object, with the data
//!   of a Secret) is dropped unread.
//! - **Another answer**: the body is read up to [`MAX_STATUS_BODY_BYTES`]; only `kind`
//!   (`Status`), `message` and `details.causes` (`field`, `reason`, `message`) are
//!   parsed, cleaned ([`clean_message`]) and cut at [`MAX_MESSAGE_CHARS`] characters, at
//!   most [`MAX_EDIT_CAUSES`] causes. For a Secret no message is kept (the API server may
//!   quote the value it refused), only the fields and reasons. 403 is `edit.forbidden`
//!   (the host adds the `kubectl auth can-i patch` command and the user), 404
//!   `edit.not_found`, 409 `edit.conflict`, 400 and 422 `edit.invalid`, 401 (after the
//!   refresh) the re-login code, any other status `edit.failed` with `param::STATUS`.
//! - **No answer**: for the real `PATCH`, a transport timeout, the connection lost once
//!   made, the body cut or the deadline is `edit.no_answer` (it may have been applied);
//!   for the dry run (nothing can change) the transport code, and `watch.unreachable`
//!   after the deadline. A failure before anything reached the server keeps its code.
//! - The parameters always carry the real kind name, the name, and the namespace when
//!   there is one: never a body, a patch or Secret data.

use std::fmt;
use std::time::Duration;

use http::{Method, StatusCode, header};
use kd_api::Params;
use kd_api::codes::param;
use kd_api::edit::{EditCause, MAX_EDIT_CAUSES};
use kd_api::text::display_safe;
use kd_api::{Code, Kind};
use serde::Deserialize;
use serde_json::Value;

use crate::delete::{MAX_MESSAGE_CHARS, MAX_STATUS_BODY_BYTES, path_part};
use crate::live::{ApiTransport, ResourceSpec, code_for_status, params_of};
use crate::model::text::clean_message;

/// The whole request has this deadline.
pub const EDIT_DEADLINE: Duration = Duration::from_secs(30);

/// The one media type asked for (a single `Accept` value).
const JSON_MEDIA_TYPE: &str = "application/json";

/// The media type of a JSON merge patch (RFC 7386).
const MERGE_PATCH_MEDIA_TYPE: &str = "application/merge-patch+json";

/// One `PATCH` of one object. `Debug` prints the target only, never the patch.
#[derive(Clone, PartialEq, Eq)]
pub struct EditRequest {
    /// API group, empty for the core group.
    pub group: String,
    /// API version (the one the YAML was read with).
    pub version: String,
    /// Plural resource name in URLs.
    pub plural: String,
    /// Namespace, `None` for a cluster-scoped object.
    pub namespace: Option<String>,
    /// Name of the object.
    pub name: String,
    /// The real kind name (`Deployment`), for the parameters.
    pub kind_name: String,
    /// Whether the object is a Secret: the answers keep no message.
    pub secret: bool,
    /// `dryRun=All`: the API server checks the patch and changes nothing.
    pub dry_run: bool,
    /// The JSON merge patch ([`super::EditPlan::patch`]).
    pub patch: Value,
}

impl fmt::Debug for EditRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("EditRequest")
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

impl EditRequest {
    /// The parameters of every failure: kind, namespace and name.
    pub fn params(&self) -> Params {
        params_of([
            (param::KIND, Some(self.kind_name.clone())),
            (param::NAMESPACE, self.namespace.clone()),
            (param::NAME, Some(self.name.clone())),
        ])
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
        let query = if self.dry_run {
            "dryRun=All&fieldValidation=Strict"
        } else {
            "fieldValidation=Strict"
        };
        let body = serde_json::to_vec(&self.patch).ok()?;
        http::Request::builder()
            .method(Method::PATCH)
            .uri(format!("{path}?{query}"))
            .header(header::ACCEPT, JSON_MEDIA_TYPE)
            .header(header::CONTENT_TYPE, MERGE_PATCH_MEDIA_TYPE)
            .body(body)
            .ok()
    }
}

/// What one `PATCH` gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditOutcome {
    /// The API server accepted it (2xx): for a dry run the patch is valid, for the real
    /// one it is applied.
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
        /// The causes of a 400 or a 422, in the server's order.
        causes: Vec<EditCause>,
    },
}

/// Sends the `PATCH` of `request` once, at most [`EDIT_DEADLINE`].
pub async fn send_edit(transport: &dyn ApiTransport, request: &EditRequest) -> EditOutcome {
    match tokio::time::timeout(EDIT_DEADLINE, send_unbounded(transport, request)).await {
        Ok(outcome) => outcome,
        Err(_) => {
            let code = if request.dry_run {
                Code::WatchUnreachable
            } else {
                Code::EditNoAnswer
            };
            failed(code, request, None, Params::new(), Vec::new())
        }
    }
}

/// [`send_edit`] without its deadline.
async fn send_unbounded(transport: &dyn ApiTransport, request: &EditRequest) -> EditOutcome {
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
            // A connection lost once made may have carried the real PATCH: "may have
            // been applied", never "unreachable". A dry run changes nothing.
            let code = if !request.dry_run && error.may_have_reached_server() {
                Code::EditNoAnswer
            } else {
                error.code_of_change(Code::EditFailed)
            };
            return failed(code, request, None, Params::new(), Vec::new());
        }
    };
    let status = response.status();
    if status.is_success() {
        // Dropped unread: the answer holds the object (the data of a Secret).
        drop(response);
        return EditOutcome::Accepted {
            status: status.as_u16(),
        };
    }
    let mut extra = Params::new();
    let mut causes = Vec::new();
    let body = response.into_body().collect_limited(MAX_STATUS_BODY_BYTES);
    let body = body.await.unwrap_or_default();
    if let Some(answer) = status_answer(&body, request.secret) {
        if let Some(message) = answer.message {
            extra.insert(param::MESSAGE.to_string(), message);
        }
        causes = answer.causes;
    }
    let code = match refusal_status(status, &body) {
        StatusCode::FORBIDDEN => Code::EditForbidden,
        StatusCode::NOT_FOUND => Code::EditNotFound,
        StatusCode::CONFLICT => Code::EditConflict,
        StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY => Code::EditInvalid,
        StatusCode::UNAUTHORIZED => code_for_status(status).unwrap_or(Code::EditFailed),
        _ => {
            extra.insert(param::STATUS.to_string(), status.as_u16().to_string());
            Code::EditFailed
        }
    };
    failed(code, request, Some(status.as_u16()), extra, causes)
}

/// A failure with the parameters of `request`, and `extra`.
fn failed(
    code: Code,
    request: &EditRequest,
    status: Option<u16>,
    extra: Params,
    causes: Vec<EditCause>,
) -> EditOutcome {
    let mut params = request.params();
    params.extend(extra);
    EditOutcome::Failed {
        code,
        params,
        status,
        causes,
    }
}

/// The fields read from an error answer.
#[derive(Deserialize)]
struct StatusBody {
    #[serde(default)]
    kind: String,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    details: Option<StatusDetails>,
}

#[derive(Deserialize)]
struct StatusDetails {
    #[serde(default)]
    causes: Vec<StatusCause>,
}

#[derive(Deserialize)]
struct StatusCause {
    #[serde(default)]
    field: Option<String>,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    message: Option<String>,
}

/// What an error answer says, display-safe and cut.
pub(crate) struct StatusAnswer {
    pub(crate) message: Option<String>,
    /// The `reason` of the status (`AlreadyExists`), one word of Kubernetes.
    pub(crate) reason: Option<String>,
    pub(crate) causes: Vec<EditCause>,
}

/// Whether the words of a 403 say that a rule of the cluster refuses, not a missing right: a
/// quota, the security of the Pods, an admission policy or a webhook. The API server says a
/// missing right as `… is forbidden: User … cannot …`. A 403 that gives no reason counts as a
/// missing right.
pub(crate) fn refused_by_a_rule(message: &str) -> bool {
    let by_webhook = |text: &str| text.contains("admission webhook \"");
    match message.split_once("forbidden: ") {
        Some((before, why)) => {
            by_webhook(before) || !(why.starts_with("User ") && why.contains(" cannot "))
        }
        None => by_webhook(message),
    }
}

/// The status to read the refusal of a write by: a 403 that is no missing right
/// ([`refused_by_a_rule`]) is read like the 400 of the webhooks that answer one.
pub(crate) fn refusal_status(status: StatusCode, body: &[u8]) -> StatusCode {
    let by_a_rule = || {
        serde_json::from_slice::<StatusBody>(body)
            .ok()
            .filter(|answer| answer.kind == "Status")
            .and_then(|answer| answer.message)
            .is_some_and(|message| refused_by_a_rule(&message))
    };
    if status == StatusCode::FORBIDDEN && by_a_rule() {
        StatusCode::BAD_REQUEST
    } else {
        status
    }
}

/// The message and causes of a Kubernetes `Status` body; `None` for anything else.
/// For a Secret (`secret`) the messages are dropped: only fields and reasons stay.
pub(crate) fn status_answer(body: &[u8], secret: bool) -> Option<StatusAnswer> {
    let status: StatusBody = serde_json::from_slice(body).ok()?;
    if status.kind != "Status" {
        return None;
    }
    let keep = |text: Option<String>| text.as_deref().and_then(safe_text);
    let message = if secret { None } else { keep(status.message) };
    let causes = status
        .details
        .map(|details| details.causes)
        .unwrap_or_default()
        .into_iter()
        .take(MAX_EDIT_CAUSES)
        .map(|cause| EditCause {
            field: keep(cause.field),
            reason: keep(cause.reason),
            message: if secret { None } else { keep(cause.message) },
        })
        .filter(|cause| cause.field.is_some() || cause.reason.is_some() || cause.message.is_some())
        .collect();
    Some(StatusAnswer {
        message,
        reason: keep(status.reason),
        causes,
    })
}

/// `text` without its secrets, display-safe, trimmed and cut at [`MAX_MESSAGE_CHARS`]
/// characters with "…"; `None` when empty.
fn safe_text(text: &str) -> Option<String> {
    let clean = clean_message(text.trim());
    let safe = display_safe(&clean);
    if safe.is_empty() {
        return None;
    }
    if safe.chars().count() <= MAX_MESSAGE_CHARS {
        return Some(safe.into_owned());
    }
    let mut short: String = safe.chars().take(MAX_MESSAGE_CHARS).collect();
    short.push('…');
    Some(short)
}
