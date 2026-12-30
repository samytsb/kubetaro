//! The [`ApiTransport`] trait: send one request to the API server and get a streaming
//! response. Implemented by the `transport` module (hyper + rustls) and by
//! `crate::live::fake::FakeApiServer` in tests.
//!
//! # Request rules
//!
//! - The URI of an [`ApiRequest`] is a **path and query only** (`/api/v1/pods?limit=500`),
//!   as built by `kube::core::Request`. The transport appends it to
//!   [`crate::live::ClusterTarget::server`].
//! - The caller sets `Accept` (one media type, never a fallback list) and, for a
//!   body, `Content-Type`. The caller never sets `Authorization`: the transport adds it
//!   from the [`crate::live::CredentialSource`].
//! - Every HTTP status is a response, not an error: a 403 or a 410 comes back as an
//!   [`ApiResponse`]. [`TransportError`] is for what happens below HTTP (connection, TLS,
//!   proxy, credentials, body interrupted). [`code_for_status`] maps statuses to codes.
//! - The transport handles a 401 itself: it refreshes the credentials once
//!   ([`crate::live::credentials::RefreshReason::Unauthorized`]) and sends the request
//!   again; a second 401 is returned as is.
//! - A request with an `Upgrade` header asks for the connection itself (the shell in a
//!   container): the transport sends it alone over HTTP/1.1, and a `101` response carries
//!   the bytes in its extensions ([`crate::live::UpgradedIo`]).

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use bytes::{Bytes, BytesMut};
use futures_util::{Stream, StreamExt};
use http::{HeaderMap, StatusCode, header};
use kd_api::codes::param;
use kd_api::{Code, Params, UnixMillis};
use thiserror::Error;

use super::credentials::AuthError;
use super::{BoxFuture, HasCode, params_of};

/// A request to the API server: method, path-and-query URI, headers and a (usually
/// empty) body. This is what `kube::core::Request` builds.
pub type ApiRequest = http::Request<Vec<u8>>;

/// A response: status, headers (`Content-Type`, `Date`, `Retry-After`, ...) and a body
/// read chunk by chunk.
pub type ApiResponse = http::Response<BodyStream>;

/// Sends requests to one API server.
///
/// Used as `Arc<dyn ApiTransport>` by the `watch` and `identity` modules. Each call is
/// independent; implementations may run many at once (HTTP/2 or a connection pool).
pub trait ApiTransport: Send + Sync + 'static {
    /// Sends `request` and resolves once the response headers arrived; the body is then
    /// read from [`ApiResponse::body_mut`] (a watch body never ends by itself).
    fn send(&self, request: ApiRequest) -> BoxFuture<'_, Result<ApiResponse, TransportError>>;
}

impl<T: ApiTransport + ?Sized> ApiTransport for Arc<T> {
    fn send(&self, request: ApiRequest) -> BoxFuture<'_, Result<ApiResponse, TransportError>> {
        (**self).send(request)
    }
}

/// What went wrong below HTTP.
///
/// The `reason` texts are built from the error kind and the host only, never from a
/// header value, a body, a token or plugin output: they are safe in logs.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TransportError {
    /// Name resolution, connection refused or reset, no route, while the connection
    /// was made: nothing was sent (`watch.unreachable`).
    #[error("cannot reach {server}: {reason}")]
    Unreachable {
        /// [`crate::live::ClusterTarget::server_for_display`].
        server: String,
        /// Short English reason.
        reason: String,
    },
    /// The connection was reset or closed once it was made, before the response
    /// headers (an HTTP/2 GOAWAY or RST_STREAM too): the request may have reached the
    /// server (`watch.unreachable`).
    #[error("connection to {server} lost: {reason}")]
    ConnectionLost {
        /// [`crate::live::ClusterTarget::server_for_display`].
        server: String,
        /// Short English reason.
        reason: String,
    },
    /// No response headers within the transport timeout (`watch.unreachable`).
    #[error("{server} did not answer in time")]
    Timeout {
        /// [`crate::live::ClusterTarget::server_for_display`].
        server: String,
    },
    /// TLS handshake failed: untrusted or expired certificate, name mismatch, refused
    /// client certificate (`auth.tls_failed`).
    #[error("TLS with {server} failed: {reason}")]
    Tls {
        /// [`crate::live::ClusterTarget::server_for_display`].
        server: String,
        /// Short English reason.
        reason: String,
    },
    /// The proxy refused or failed the CONNECT (`watch.proxy_failed`). Never includes
    /// the proxy URL (it may hold credentials).
    #[error("proxy failed for {server}: {reason}")]
    Proxy {
        /// [`crate::live::ClusterTarget::server_for_display`].
        server: String,
        /// Short English reason.
        reason: String,
    },
    /// The connection closed while the body was read (`read.failed`).
    #[error("connection closed while reading the response body")]
    BodyInterrupted,
    /// [`BodyStream::collect_limited`] went over its limit (`read.failed`).
    #[error("response body larger than {limit} bytes")]
    BodyTooLarge {
        /// The limit in bytes.
        limit: usize,
    },
    /// [`BodyStream::next_line`] found a line over its limit (`read.failed`).
    #[error("streamed line longer than {limit} bytes")]
    LineTooLong {
        /// The limit in bytes.
        limit: usize,
    },
    /// The request could not be sent as built (bad URI, bad header) (`read.failed`).
    #[error("invalid request: {reason}")]
    InvalidRequest {
        /// Short English reason.
        reason: String,
    },
    /// The request was dropped because the context closed (`read.failed`).
    #[error("request cancelled")]
    Cancelled,
    /// Credentials could not be obtained (the code of the [`AuthError`]).
    #[error(transparent)]
    Credentials(#[from] AuthError),
}

impl TransportError {
    /// Whether the request may have reached the API server before this failure: the
    /// connection was lost once made, no answer came in time, the body was cut, or
    /// the request was dropped. `false` only for a failure before anything was sent
    /// (connecting, TLS, proxy, credentials, a request that could not be built).
    pub fn may_have_reached_server(&self) -> bool {
        match self {
            TransportError::ConnectionLost { .. }
            | TransportError::Timeout { .. }
            | TransportError::BodyInterrupted
            | TransportError::BodyTooLarge { .. }
            | TransportError::LineTooLong { .. }
            | TransportError::Cancelled => true,
            TransportError::Unreachable { .. }
            | TransportError::Tls { .. }
            | TransportError::Proxy { .. }
            | TransportError::InvalidRequest { .. }
            | TransportError::Credentials(_) => false,
        }
    }

    /// The code of a change that this failure kept from being sent: `failed`, the one of the
    /// change, where [`HasCode::code`] only knows of a read.
    pub fn code_of_change(&self, failed: Code) -> Code {
        match self.code() {
            Code::ReadFailed => failed,
            code => code,
        }
    }
}

impl HasCode for TransportError {
    fn code(&self) -> Code {
        match self {
            TransportError::Unreachable { .. }
            | TransportError::ConnectionLost { .. }
            | TransportError::Timeout { .. } => Code::WatchUnreachable,
            TransportError::Tls { .. } => Code::AuthTlsFailed,
            TransportError::Proxy { .. } => Code::WatchProxyFailed,
            TransportError::BodyInterrupted
            | TransportError::BodyTooLarge { .. }
            | TransportError::LineTooLong { .. }
            | TransportError::InvalidRequest { .. }
            | TransportError::Cancelled => Code::ReadFailed,
            TransportError::Credentials(error) => error.code(),
        }
    }

    fn params(&self) -> Params {
        match self {
            TransportError::Unreachable { server, .. }
            | TransportError::ConnectionLost { server, .. }
            | TransportError::Timeout { server }
            | TransportError::Tls { server, .. }
            | TransportError::Proxy { server, .. } => {
                params_of([(param::SERVER, Some(server.clone()))])
            }
            TransportError::Credentials(error) => error.params(),
            _ => Params::new(),
        }
    }
}

/// The code of a non-success HTTP status, or `None` for a success (2xx) and for 404
/// (an absence is data: "absent (404) · vérifié HH:MM").
///
/// 401 gives `auth.unauthorized`, 403 `rbac.forbidden`, 410 `watch.relist` (relist),
/// 429 `watch.throttled` (see [`retry_after`]), anything else `read.failed` (a watch says
/// [`asked_again`]). Callers that expect a specific status (406 for `as=Table`) check it first.
pub fn code_for_status(status: StatusCode) -> Option<Code> {
    match status.as_u16() {
        200..=299 | 404 => None,
        401 => Some(Code::AuthUnauthorized),
        403 => Some(Code::RbacForbidden),
        410 => Some(Code::WatchRelist),
        429 => Some(Code::WatchThrottled),
        _ => Some(Code::ReadFailed),
    }
}

/// `code`, of a watch or of a list that the app asks again by itself: `watch.error` says so,
/// `read.failed` is of what is read once.
pub fn asked_again(code: Code) -> Code {
    match code {
        Code::ReadFailed => Code::WatchError,
        code => code,
    }
}

/// The delay asked by a `Retry-After` header: either
/// a number of seconds or an HTTP date (compared with `now`). `None` when absent or
/// unreadable; a date in the past gives zero.
pub fn retry_after(headers: &HeaderMap, now: UnixMillis) -> Option<Duration> {
    let value = headers.get(header::RETRY_AFTER)?.to_str().ok()?.trim();
    if let Ok(seconds) = value.parse::<u64>() {
        return Some(Duration::from_secs(seconds));
    }
    let at = http_date_millis(value)?;
    let delay = u64::try_from(at.saturating_sub(now)).unwrap_or(0);
    Some(Duration::from_millis(delay))
}

/// The `Date` header of a response, as wall-clock milliseconds.
pub fn date_header(headers: &HeaderMap) -> Option<UnixMillis> {
    http_date_millis(headers.get(header::DATE)?.to_str().ok()?.trim())
}

/// Parses an HTTP date (`Sun, 06 Nov 1994 08:49:37 GMT`, the RFC 2822 form).
fn http_date_millis(text: &str) -> Option<UnixMillis> {
    let zoned = jiff::fmt::rfc2822::parse(text).ok()?;
    Some(zoned.timestamp().as_millisecond())
}

/// The body of an [`ApiResponse`], read chunk by chunk or line by line.
///
/// A watch body is a stream of JSON objects, one per line, that never ends by itself;
/// a list or GET body ends. The `transport` module wraps the hyper body; tests build
/// one with [`BodyStream::new`].
pub struct BodyStream {
    chunks: std::pin::Pin<Box<dyn Stream<Item = Result<Bytes, TransportError>> + Send>>,
    /// Bytes read but not yet returned by [`BodyStream::next_line`].
    pending: BytesMut,
    /// The chunk stream ended.
    finished: bool,
}

impl BodyStream {
    /// A body that yields the chunks of `chunks`.
    pub fn new(chunks: impl Stream<Item = Result<Bytes, TransportError>> + Send + 'static) -> Self {
        BodyStream {
            chunks: Box::pin(chunks),
            pending: BytesMut::new(),
            finished: false,
        }
    }

    /// The next chunk, `None` at the end. Do not mix with [`BodyStream::next_line`]
    /// after the first line was read (bytes already buffered come first).
    pub async fn next_chunk(&mut self) -> Option<Result<Bytes, TransportError>> {
        if !self.pending.is_empty() {
            return Some(Ok(self.pending.split().freeze()));
        }
        if self.finished {
            return None;
        }
        let next = self.chunks.next().await;
        if next.is_none() {
            self.finished = true;
        }
        next
    }

    /// The whole body, or [`TransportError::BodyTooLarge`] beyond `limit` bytes.
    pub async fn collect_limited(mut self, limit: usize) -> Result<Bytes, TransportError> {
        let mut all = BytesMut::new();
        while let Some(chunk) = self.next_chunk().await {
            let chunk = chunk?;
            if all.len() + chunk.len() > limit {
                return Err(TransportError::BodyTooLarge { limit });
            }
            all.extend_from_slice(&chunk);
        }
        Ok(all.freeze())
    }

    /// The next non-empty line, without its `\n` (and `\r`): one watch event. At the end
    /// of the body, the last bytes without `\n` are returned as a line; then `None`.
    /// A line over `max_line` bytes is an error ([`TransportError::LineTooLong`]).
    pub async fn next_line(&mut self, max_line: usize) -> Option<Result<Bytes, TransportError>> {
        loop {
            if let Some(position) = self.pending.iter().position(|byte| *byte == b'\n') {
                let mut line = self.pending.split_to(position + 1);
                line.truncate(position);
                if line.last() == Some(&b'\r') {
                    line.truncate(line.len() - 1);
                }
                if line.is_empty() {
                    continue;
                }
                if line.len() > max_line {
                    return Some(Err(TransportError::LineTooLong { limit: max_line }));
                }
                return Some(Ok(line.freeze()));
            }
            if self.pending.len() > max_line {
                return Some(Err(TransportError::LineTooLong { limit: max_line }));
            }
            if self.finished {
                if self.pending.iter().all(u8::is_ascii_whitespace) {
                    self.pending.clear();
                    return None;
                }
                return Some(Ok(self.pending.split().freeze()));
            }
            match self.chunks.next().await {
                Some(Ok(chunk)) => self.pending.extend_from_slice(&chunk),
                Some(Err(error)) => return Some(Err(error)),
                None => self.finished = true,
            }
        }
    }
}

impl fmt::Debug for BodyStream {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("BodyStream")
            .field("buffered_len", &self.pending.len())
            .field("finished", &self.finished)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use futures_util::stream;
    use http::HeaderValue;

    use super::*;

    #[tokio::test]
    async fn lines_are_split_across_chunks() {
        let chunks = ["{\"a\":", "1}\n\n{\"b\"", ":2}\r\n{\"c\":3}"]
            .map(|text| Ok(Bytes::from_static(text.as_bytes())));
        let mut body = BodyStream::new(stream::iter(chunks));
        let mut lines = Vec::new();
        while let Some(line) = body.next_line(64).await {
            lines.push(String::from_utf8(line.unwrap().to_vec()).unwrap());
        }
        assert_eq!(lines, ["{\"a\":1}", "{\"b\":2}", "{\"c\":3}"]);
    }

    #[tokio::test]
    async fn long_lines_and_large_bodies_are_refused() {
        let mut body = BodyStream::new(stream::iter([Ok(Bytes::from_static(b"0123456789\n"))]));
        assert_eq!(
            body.next_line(4).await,
            Some(Err(TransportError::LineTooLong { limit: 4 }))
        );
        let body = BodyStream::new(stream::iter([Ok(Bytes::from_static(b"0123456789"))]));
        assert_eq!(
            body.collect_limited(4).await,
            Err(TransportError::BodyTooLarge { limit: 4 })
        );
    }

    #[test]
    fn statuses_map_to_codes() {
        assert_eq!(code_for_status(StatusCode::OK), None);
        assert_eq!(code_for_status(StatusCode::NOT_FOUND), None);
        assert_eq!(
            code_for_status(StatusCode::FORBIDDEN),
            Some(Code::RbacForbidden)
        );
        assert_eq!(code_for_status(StatusCode::GONE), Some(Code::WatchRelist));
        assert_eq!(
            code_for_status(StatusCode::TOO_MANY_REQUESTS),
            Some(Code::WatchThrottled)
        );
        assert_eq!(
            code_for_status(StatusCode::SERVICE_UNAVAILABLE),
            Some(Code::ReadFailed)
        );
    }

    #[test]
    fn retry_after_reads_seconds_and_dates() {
        let mut headers = HeaderMap::new();
        headers.insert(header::RETRY_AFTER, HeaderValue::from_static("7"));
        assert_eq!(retry_after(&headers, 0), Some(Duration::from_secs(7)));

        headers.insert(
            header::RETRY_AFTER,
            HeaderValue::from_static("Sun, 06 Nov 1994 08:49:37 GMT"),
        );
        let at = 784_111_777_000;
        assert_eq!(
            retry_after(&headers, at - 3_000),
            Some(Duration::from_secs(3))
        );
        assert_eq!(retry_after(&headers, at + 3_000), Some(Duration::ZERO));

        headers.insert(
            header::DATE,
            HeaderValue::from_static("Sun, 06 Nov 1994 08:49:37 GMT"),
        );
        assert_eq!(date_header(&headers), Some(at));
    }
}
