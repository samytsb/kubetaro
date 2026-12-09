//! The small HTTP part shared by the reviews and `/version`: build a JSON request, send
//! it, read a bounded JSON body, all within [`REQUEST_TIMEOUT`].

use std::time::Duration;

use bytes::Bytes;
use http::{HeaderValue, StatusCode, header};
use kd_api::Code;
use kube_core::params::PostParams;

use super::IdentityError;
use crate::live::{ApiRequest, ApiTransport, TransportError, code_for_status};

/// The only media type the identity requests accept.
const JSON_MEDIA_TYPE: &str = "application/json";

/// The largest review or version body read (a rules review of a large cluster is a few
/// hundred kilobytes).
pub(super) const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;

/// The deadline of one identity request, from sending it to the end of its body.
///
/// The transport only bounds the wait for the headers (watches need a body that stays
/// open), so a server or proxy that sends the headers then stalls would otherwise keep
/// the identity "en cours" forever.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// What the server answered, once the status was checked.
pub(super) enum Reply {
    /// A 2xx status and its whole body.
    Body(Bytes),
    /// A 404: the API is not served (for example SelfSubjectReview before 1.28).
    NotFound,
}

/// A `POST` of the JSON `body` to the collection `path` (a review "create"), built with
/// `kube_core::Request`, with `Accept: application/json`.
pub(super) fn post_json(path: &str, body: &serde_json::Value) -> Result<ApiRequest, IdentityError> {
    let bytes = serde_json::to_vec(body).map_err(|_| invalid_request())?;
    let mut request = kube_core::Request::new(path)
        .create(&PostParams::default(), bytes)
        .map_err(|_| invalid_request())?;
    request
        .headers_mut()
        .insert(header::ACCEPT, HeaderValue::from_static(JSON_MEDIA_TYPE));
    Ok(request)
}

/// A `GET` of `path` with `Accept: application/json`.
pub(super) fn get_json(path: &str) -> Result<ApiRequest, IdentityError> {
    http::Request::get(path)
        .header(header::ACCEPT, JSON_MEDIA_TYPE)
        .body(Vec::new())
        .map_err(|_| invalid_request())
}

/// Sends `request` and reads the body of a success, within [`REQUEST_TIMEOUT`].
///
/// A 404 is [`Reply::NotFound`]; any other non-success status is
/// [`IdentityError::Status`] and its body is not read (a Kubernetes `Status` message is
/// never needed here). A request that does not finish in time is
/// [`IdentityError::Timeout`].
pub(super) async fn exchange(
    transport: &dyn ApiTransport,
    request: ApiRequest,
) -> Result<Reply, IdentityError> {
    match tokio::time::timeout(REQUEST_TIMEOUT, send_and_read(transport, request)).await {
        Ok(reply) => reply,
        Err(_elapsed) => Err(IdentityError::Timeout {
            seconds: REQUEST_TIMEOUT.as_secs(),
        }),
    }
}

/// [`exchange`] without its deadline.
async fn send_and_read(
    transport: &dyn ApiTransport,
    request: ApiRequest,
) -> Result<Reply, IdentityError> {
    let response = transport.send(request).await?;
    let status = response.status();
    if status == StatusCode::NOT_FOUND {
        return Ok(Reply::NotFound);
    }
    if !status.is_success() {
        return Err(IdentityError::Status {
            code: code_for_status(status).unwrap_or(Code::WatchError),
            http_status: status.as_u16(),
        });
    }
    let body = response.into_body().collect_limited(MAX_BODY_BYTES).await?;
    Ok(Reply::Body(body))
}

/// Decodes a JSON body into `T`; any mismatch is [`IdentityError::InvalidResponse`]
/// (the serde text is never kept: it could quote the body).
pub(super) fn decode<T: serde::de::DeserializeOwned>(body: &[u8]) -> Result<T, IdentityError> {
    serde_json::from_slice(body).map_err(|_| IdentityError::InvalidResponse)
}

/// The error of a request that cannot be built.
fn invalid_request() -> IdentityError {
    IdentityError::Transport(TransportError::InvalidRequest {
        reason: "cannot build the identity request".to_string(),
    })
}
