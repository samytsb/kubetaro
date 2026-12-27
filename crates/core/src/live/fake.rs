//! An in-memory API server for tests: implements [`ApiTransport`] without any socket.
//!
//! Compiled for kd-core's own unit tests and with the `testkit` feature (kd-core's
//! integration tests enable it through the self dev-dependency in `Cargo.toml`).
//!
//! # Use
//!
//! ```
//! # #[tokio::main(flavor = "current_thread")] async fn main() {
//! use std::sync::Arc;
//! use std::time::Duration;
//! use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
//! use kd_core::live::ApiTransport;
//!
//! let server = FakeApiServer::new();
//! // A paginated list, then a watch that sends one event and stays open.
//! server.on(
//!     RouteMatch::get("/api/v1/pods").query("limit", "500"),
//!     FakeResponse::json(200, r#"{"kind":"PodList","metadata":{"resourceVersion":"7"},"items":[]}"#),
//! );
//! server.on(
//!     RouteMatch::get("/api/v1/pods").query("watch", "true"),
//!     FakeResponse::watch()
//!         .event_after(Duration::from_secs(1), "ADDED", r#"{"metadata":{"name":"p"}}"#)
//!         .then_hang(),
//! );
//! let transport: Arc<dyn ApiTransport> = Arc::new(server.clone());
//! let request = http::Request::get("/api/v1/pods?limit=500").body(Vec::new()).unwrap();
//! let response = transport.send(request).await.unwrap();
//! assert_eq!(response.status(), 200);
//! assert_eq!(server.requests().len(), 1);
//! # }
//! ```
//!
//! # Rules
//!
//! - A route matches the method, the exact path (without query) and every query pair it
//!   names. Routes are tried in the order they were first added.
//! - Each [`FakeApiServer::on`] call queues one response on its route;
//!   responses are served in order. [`FakeApiServer::always`] sets a response served
//!   every time once the queue is empty.
//! - A request without a matching route (or with an empty queue) gets a 404 `Status`
//!   body and is listed by [`FakeApiServer::unmatched`]: tests should assert it is
//!   empty.
//! - Delays use `tokio::time`, so tests run with `#[tokio::test(start_paused = true)]`.
//! - Every request is recorded with its headers. The `Authorization` value is kept as
//!   a secret apart from the other headers: check it with
//!   [`RecordedRequest::bearer_is`], never print it.
//! - The fake does not add `Authorization` itself: it is the server side. To test a
//!   module that needs an authenticated transport, the test sets the header itself or
//!   uses the real transport's auth layer over this fake.

use std::collections::VecDeque;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use bytes::Bytes;
use futures_util::{StreamExt, stream};
use http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
use kd_api::UnixMillis;
use secrecy::{ExposeSecret, SecretString};
use tokio::sync::watch;

use super::BoxFuture;
use super::api::{ApiRequest, ApiResponse, ApiTransport, BodyStream, TransportError};
use crate::exec_stream::fake::FakeProgram;

/// Which requests a route answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteMatch {
    method: Method,
    path: String,
    query: Vec<(String, String)>,
    accept: Option<String>,
}

impl RouteMatch {
    /// `GET path`.
    pub fn get(path: &str) -> Self {
        RouteMatch::new(Method::GET, path)
    }

    /// `POST path` (SelfSubjectReview, SelfSubjectRulesReview).
    pub fn post(path: &str) -> Self {
        RouteMatch::new(Method::POST, path)
    }

    /// Any method and path.
    pub fn new(method: Method, path: &str) -> Self {
        RouteMatch {
            method,
            path: path.to_string(),
            query: Vec::new(),
            accept: None,
        }
    }

    /// Also requires the query pair `key=value` (decoded form).
    pub fn query(mut self, key: &str, value: &str) -> Self {
        self.query.push((key.to_string(), value.to_string()));
        self
    }

    /// Also requires exactly this `Accept` header (the full read of a Secret sends
    /// `application/json` alone; a metadata GET never does). Routes are tried in order
    /// and the first match wins, so a route with `accept` goes before the same path
    /// without it.
    pub fn accept(mut self, media_type: &str) -> Self {
        self.accept = Some(media_type.to_string());
        self
    }

    fn matches(&self, request: &RecordedRequest) -> bool {
        self.method == request.method
            && self.path == request.path
            && self.query.iter().all(|(key, value)| {
                request
                    .query_pairs()
                    .iter()
                    .any(|(k, v)| k == key && v == value)
            })
            && self
                .accept
                .as_deref()
                .is_none_or(|wanted| request.accept() == Some(wanted))
    }
}

/// One timed step of a response body.
#[derive(Debug, Clone)]
enum BodyStep {
    Data {
        after: Duration,
        bytes: Bytes,
    },
    Fail {
        after: Duration,
        error: TransportError,
    },
    /// Fails once `cut` says `true`.
    FailOn {
        cut: watch::Receiver<bool>,
        error: TransportError,
    },
}

/// How [`ApiTransport::send`] ends for a response.
#[derive(Debug, Clone)]
enum Outcome {
    /// Headers then the body steps.
    Respond,
    /// `send` fails with this error.
    Fail(TransportError),
    /// `send` never resolves (no response headers).
    Hang,
    /// The connection becomes the terminal of this program.
    Exec(FakeProgram),
    /// The response is made from the body of the request.
    Computed(Compute),
}

/// Makes a response from the body of a request.
type Answer = dyn Fn(&[u8]) -> FakeResponse + Send + Sync;

/// An [`Answer`] a scripted response keeps.
#[derive(Clone)]
struct Compute(Arc<Answer>);

impl fmt::Debug for Compute {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Compute")
    }
}

/// A scripted response.
#[derive(Debug, Clone)]
pub struct FakeResponse {
    status: StatusCode,
    headers: HeaderMap,
    delay: Duration,
    steps: Vec<BodyStep>,
    hang_after_body: bool,
    outcome: Outcome,
}

impl FakeResponse {
    /// A response with `status`, no header and an empty body.
    pub fn status(status: u16) -> Self {
        FakeResponse {
            status: StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            headers: HeaderMap::new(),
            delay: Duration::ZERO,
            steps: Vec::new(),
            hang_after_body: false,
            outcome: Outcome::Respond,
        }
    }

    /// `status` with a JSON body and `Content-Type: application/json`.
    pub fn json(status: u16, body: &str) -> Self {
        FakeResponse::status(status)
            .content_type("application/json")
            .chunk(body.to_string())
    }

    /// A Kubernetes `Status` error body, as the API server sends for 403, 404, 410, 429.
    pub fn kube_status(status: u16, reason: &str, message: &str) -> Self {
        let body = serde_json::json!({
            "kind": "Status",
            "apiVersion": "v1",
            "metadata": {},
            "status": "Failure",
            "message": message,
            "reason": reason,
            "code": status,
        });
        FakeResponse::json(status, &body.to_string())
    }

    /// A 200 watch response (`application/json`) without events yet: add them with
    /// [`FakeResponse::event`]. The body ends after the last event unless
    /// [`FakeResponse::then_hang`] is called.
    pub fn watch() -> Self {
        FakeResponse::status(200).content_type("application/json")
    }

    /// `send` fails with `error` (after the delay).
    pub fn fail(error: TransportError) -> Self {
        let mut response = FakeResponse::status(200);
        response.outcome = Outcome::Fail(error);
        response
    }

    /// `send` never answers: no response headers ever (a half-open connection).
    pub fn hang() -> Self {
        let mut response = FakeResponse::status(200);
        response.outcome = Outcome::Hang;
        response
    }

    /// The answer to an exec: `101`, then `program` at the other end.
    pub fn exec(program: FakeProgram) -> Self {
        let mut response = FakeResponse::status(101);
        response.outcome = Outcome::Exec(program);
        response
    }

    /// The response `answer` makes from the body of the request, at each request: a server that
    /// remembers what it was sent.
    pub fn computed(answer: impl Fn(&[u8]) -> FakeResponse + Send + Sync + 'static) -> Self {
        let mut response = FakeResponse::status(200);
        response.outcome = Outcome::Computed(Compute(Arc::new(answer)));
        response
    }

    /// Adds a header. Invalid names or values are ignored.
    pub fn header(mut self, name: &str, value: &str) -> Self {
        if let (Ok(name), Ok(value)) = (
            HeaderName::from_bytes(name.as_bytes()),
            HeaderValue::from_str(value),
        ) {
            self.headers.append(name, value);
        }
        self
    }

    /// Sets `Content-Type` (for example the metadata media type, or a wrong one to test
    /// the metadata-only checks).
    pub fn content_type(mut self, value: &str) -> Self {
        if let Ok(value) = HeaderValue::from_str(value) {
            self.headers.insert(header::CONTENT_TYPE, value);
        }
        self
    }

    /// Sets `Date` to `at` (the server clock).
    pub fn date(mut self, at: UnixMillis) -> Self {
        let text = jiff::Timestamp::from_millisecond(at)
            .ok()
            .and_then(|timestamp| {
                jiff::fmt::rfc2822::DateTimePrinter::new()
                    .timestamp_to_rfc9110_string(&timestamp)
                    .ok()
            });
        if let Some(value) = text.and_then(|text| HeaderValue::from_str(&text).ok()) {
            self.headers.insert(header::DATE, value);
        }
        self
    }

    /// Sets `Retry-After` to a number of seconds (429).
    pub fn retry_after_seconds(self, seconds: u64) -> Self {
        let value = seconds.to_string();
        self.header("retry-after", &value)
    }

    /// Waits `delay` before the response headers.
    pub fn delay(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }

    /// Appends a body chunk sent at once.
    pub fn chunk(self, bytes: impl Into<Bytes>) -> Self {
        self.chunk_after(Duration::ZERO, bytes)
    }

    /// Appends a body chunk sent `after` the previous step.
    pub fn chunk_after(mut self, after: Duration, bytes: impl Into<Bytes>) -> Self {
        self.steps.push(BodyStep::Data {
            after,
            bytes: bytes.into(),
        });
        self
    }

    /// Appends one watch event line: `{"type":<event_type>,"object":<object_json>}\n`.
    /// `object_json` must be valid JSON (a `Status` for `ERROR` events).
    pub fn event(self, event_type: &str, object_json: &str) -> Self {
        self.event_after(Duration::ZERO, event_type, object_json)
    }

    /// Like [`FakeResponse::event`], sent `after` the previous step.
    pub fn event_after(self, after: Duration, event_type: &str, object_json: &str) -> Self {
        let line = format!("{{\"type\":\"{event_type}\",\"object\":{object_json}}}\n");
        self.chunk_after(after, line)
    }

    /// After the body steps, the body fails with `error` (a cut connection).
    pub fn then_fail(mut self, error: TransportError) -> Self {
        self.steps.push(BodyStep::Fail {
            after: Duration::ZERO,
            error,
        });
        self
    }

    /// After the body steps, the body stays open until `cut` says `true`, then fails with
    /// `error`: a connection that the test cuts when it wants.
    pub fn then_fail_on(mut self, cut: watch::Receiver<bool>, error: TransportError) -> Self {
        self.steps.push(BodyStep::FailOn { cut, error });
        self
    }

    /// After the body steps, the body stays open forever without data (a quiet watch,
    /// or a half-open connection once headers were sent).
    pub fn then_hang(mut self) -> Self {
        self.hang_after_body = true;
        self
    }

    fn into_response(self) -> ApiResponse {
        let steps = stream::iter(self.steps).then(|step| async move {
            match step {
                BodyStep::Data { after, bytes } => {
                    tokio::time::sleep(after).await;
                    Ok(bytes)
                }
                BodyStep::Fail { after, error } => {
                    tokio::time::sleep(after).await;
                    Err(error)
                }
                BodyStep::FailOn { mut cut, error } => {
                    // A test that ended cuts it too.
                    let _ = cut.wait_for(|cut| *cut).await;
                    Err(error)
                }
            }
        });
        let body = if self.hang_after_body {
            BodyStream::new(steps.chain(stream::pending()))
        } else {
            BodyStream::new(steps)
        };
        let mut response = http::Response::new(body);
        *response.status_mut() = self.status;
        *response.headers_mut() = self.headers;
        response
    }
}

/// A request as the fake received it.
#[derive(Clone)]
pub struct RecordedRequest {
    /// The method.
    pub method: Method,
    /// The path, without query.
    pub path: String,
    /// The raw query, without `?`.
    pub query: Option<String>,
    /// Every header except `Authorization`.
    pub headers: HeaderMap,
    /// The `Authorization` value, kept as a secret.
    authorization: Option<SecretString>,
    /// The body (JSON of a review request).
    pub body: Vec<u8>,
}

impl RecordedRequest {
    fn from_request(request: &ApiRequest) -> Self {
        let mut headers = request.headers().clone();
        let authorization = headers.remove(header::AUTHORIZATION).and_then(|value| {
            value
                .to_str()
                .ok()
                .map(|text| SecretString::from(text.to_string()))
        });
        RecordedRequest {
            method: request.method().clone(),
            path: request.uri().path().to_string(),
            query: request.uri().query().map(str::to_string),
            headers,
            authorization,
            body: request.body().clone(),
        }
    }

    /// The decoded query pairs, in order.
    pub fn query_pairs(&self) -> Vec<(String, String)> {
        let Some(query) = &self.query else {
            return Vec::new();
        };
        query
            .split('&')
            .filter(|pair| !pair.is_empty())
            .map(|pair| {
                let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
                (decode_component(key), decode_component(value))
            })
            .collect()
    }

    /// The value of the query parameter `key`, if present.
    pub fn query_value(&self, key: &str) -> Option<String> {
        self.query_pairs()
            .into_iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value)
    }

    /// The `Accept` header.
    pub fn accept(&self) -> Option<&str> {
        self.headers
            .get(header::ACCEPT)
            .and_then(|value| value.to_str().ok())
    }

    /// Whether an `Authorization` header was sent.
    pub fn has_authorization(&self) -> bool {
        self.authorization.is_some()
    }

    /// Whether `Authorization` is exactly `Bearer <token>`.
    pub fn bearer_is(&self, token: &str) -> bool {
        self.authorization
            .as_ref()
            .is_some_and(|value| value.expose_secret() == format!("Bearer {token}"))
    }
}

impl fmt::Debug for RecordedRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RecordedRequest")
            .field("method", &self.method)
            .field("path", &self.path)
            .field("query", &self.query)
            .field("accept", &self.accept())
            .field("has_authorization", &self.has_authorization())
            .field("body_len", &self.body.len())
            .finish()
    }
}

/// Decodes `%XX` and `+` of a query component (enough for the requests kube-core builds).
fn decode_component(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => decoded.push(b' '),
            b'%' if index + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).unwrap_or("");
                match u8::from_str_radix(hex, 16) {
                    Ok(byte) => {
                        decoded.push(byte);
                        index += 2;
                    }
                    Err(_) => decoded.push(b'%'),
                }
            }
            byte => decoded.push(byte),
        }
        index += 1;
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

/// One route and its queued responses.
#[derive(Debug)]
struct Route {
    matcher: RouteMatch,
    queue: VecDeque<FakeResponse>,
    always: Option<FakeResponse>,
}

/// The shared state of a fake server.
#[derive(Debug, Default)]
struct State {
    routes: Vec<Route>,
    requests: Vec<RecordedRequest>,
    unmatched: Vec<RecordedRequest>,
}

/// The in-memory API server. Cheap to clone: clones share routes and records.
#[derive(Debug, Clone, Default)]
pub struct FakeApiServer {
    state: Arc<Mutex<State>>,
}

impl FakeApiServer {
    /// A server without routes: every request gets a 404.
    pub fn new() -> Self {
        FakeApiServer::default()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // A test that panicked while holding the lock already failed; keep going.
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn route_mut<'a>(state: &'a mut State, matcher: &RouteMatch) -> &'a mut Route {
        let position = state
            .routes
            .iter()
            .position(|route| &route.matcher == matcher)
            .unwrap_or_else(|| {
                state.routes.push(Route {
                    matcher: matcher.clone(),
                    queue: VecDeque::new(),
                    always: None,
                });
                state.routes.len() - 1
            });
        &mut state.routes[position]
    }

    /// Queues `response` for the next request matching `matcher`.
    pub fn on(&self, matcher: RouteMatch, response: FakeResponse) -> &Self {
        let mut state = self.lock();
        FakeApiServer::route_mut(&mut state, &matcher)
            .queue
            .push_back(response);
        self
    }

    /// Serves `response` for every request matching `matcher` once its queue is empty.
    pub fn always(&self, matcher: RouteMatch, response: FakeResponse) -> &Self {
        let mut state = self.lock();
        FakeApiServer::route_mut(&mut state, &matcher).always = Some(response);
        self
    }

    /// Every request received, in order.
    pub fn requests(&self) -> Vec<RecordedRequest> {
        self.lock().requests.clone()
    }

    /// The requests received for `path` (any method and query).
    pub fn requests_to(&self, path: &str) -> Vec<RecordedRequest> {
        self.lock()
            .requests
            .iter()
            .filter(|request| request.path == path)
            .cloned()
            .collect()
    }

    /// The requests that matched no route, or whose route had no response left.
    pub fn unmatched(&self) -> Vec<RecordedRequest> {
        self.lock().unmatched.clone()
    }

    /// Panics unless every request carried `Authorization`.
    pub fn assert_all_authorized(&self) {
        for request in self.requests() {
            assert!(
                request.has_authorization(),
                "no Authorization on {request:?}"
            );
        }
    }

    /// Panics unless every request to `path` asked for exactly `media_type` in `Accept`
    /// (one media type, no fallback).
    pub fn assert_accept(&self, path: &str, media_type: &str) {
        for request in self.requests_to(path) {
            assert_eq!(request.accept(), Some(media_type), "Accept of {request:?}");
        }
    }

    /// The response for `recorded`, recording it as unmatched when none is scripted.
    fn next_response(&self, recorded: RecordedRequest) -> FakeResponse {
        let mut state = self.lock();
        state.requests.push(recorded.clone());
        let scripted = state
            .routes
            .iter_mut()
            .find(|route| route.matcher.matches(&recorded))
            .and_then(|route| route.queue.pop_front().or_else(|| route.always.clone()));
        match scripted {
            Some(response) => response,
            None => {
                state.unmatched.push(recorded);
                FakeResponse::kube_status(404, "NotFound", "no scripted response")
            }
        }
    }
}

impl ApiTransport for FakeApiServer {
    fn send(&self, request: ApiRequest) -> BoxFuture<'_, Result<ApiResponse, TransportError>> {
        let recorded = RecordedRequest::from_request(&request);
        let mut response = self.next_response(recorded);
        if let Outcome::Computed(answer) = &response.outcome {
            response = (answer.0)(request.body());
        }
        Box::pin(async move {
            tokio::time::sleep(response.delay).await;
            match response.outcome.clone() {
                Outcome::Respond => Ok(response.into_response()),
                Outcome::Fail(error) => Err(error),
                // A computed response is never another one to compute.
                Outcome::Hang | Outcome::Computed(_) => std::future::pending().await,
                Outcome::Exec(program) => Ok(program.answer(&request)),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get(uri: &str) -> ApiRequest {
        http::Request::get(uri)
            .header(header::AUTHORIZATION, "Bearer witness-token")
            .header(header::ACCEPT, "application/json")
            .body(Vec::new())
            .unwrap()
    }

    #[tokio::test(start_paused = true)]
    async fn scripted_watch_streams_lines_with_delays() {
        let server = FakeApiServer::new();
        server.on(
            RouteMatch::get("/api/v1/pods").query("watch", "true"),
            FakeResponse::watch()
                .date(784_111_777_000)
                .event("ADDED", r#"{"a":1}"#)
                .event_after(Duration::from_secs(60), "MODIFIED", r#"{"a":2}"#)
                .then_hang(),
        );
        let started = tokio::time::Instant::now();
        let mut response = server
            .send(get("/api/v1/pods?watch=true&timeoutSeconds=120"))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            super::super::api::date_header(response.headers()),
            Some(784_111_777_000)
        );
        let body = response.body_mut();
        assert!(
            body.next_line(1024)
                .await
                .unwrap()
                .unwrap()
                .starts_with(b"{\"type\":\"ADDED\"")
        );
        assert!(
            body.next_line(1024)
                .await
                .unwrap()
                .unwrap()
                .starts_with(b"{\"type\":\"MODIFIED\"")
        );
        assert_eq!(started.elapsed(), Duration::from_secs(60));
        let quiet = tokio::time::timeout(Duration::from_secs(600), body.next_line(1024)).await;
        assert!(quiet.is_err(), "a hanging body never ends");

        let recorded = server.requests();
        assert_eq!(recorded.len(), 1);
        assert!(recorded[0].bearer_is("witness-token"));
        assert_eq!(
            recorded[0].query_value("timeoutSeconds").as_deref(),
            Some("120")
        );
        assert!(!format!("{recorded:?}").contains("witness"));
        server.assert_all_authorized();
        server.assert_accept("/api/v1/pods", "application/json");
        assert!(server.unmatched().is_empty());
    }

    #[tokio::test]
    async fn a_route_can_require_its_accept_header() {
        let server = FakeApiServer::new();
        let path = "/api/v1/namespaces/payments/secrets/db";
        server.always(
            RouteMatch::get(path).accept("application/json"),
            FakeResponse::json(200, r#"{"kind":"Secret"}"#),
        );
        server.always(
            RouteMatch::get(path),
            FakeResponse::json(200, r#"{"kind":"PartialObjectMetadata"}"#),
        );
        let read = |accept: &'static str| {
            http::Request::get(path)
                .header(header::ACCEPT, accept)
                .body(Vec::new())
                .unwrap()
        };
        let full = server.send(read("application/json")).await.unwrap();
        assert_eq!(full.headers()[header::CONTENT_TYPE], "application/json");
        let mut full = full;
        let body = full.body_mut().next_chunk().await.unwrap().unwrap();
        assert_eq!(&body[..], br#"{"kind":"Secret"}"#);
        let metadata = "application/json;as=PartialObjectMetadata;g=meta.k8s.io;v=v1";
        let mut other = server.send(read(metadata)).await.unwrap();
        let body = other.body_mut().next_chunk().await.unwrap().unwrap();
        assert_eq!(&body[..], br#"{"kind":"PartialObjectMetadata"}"#);
        // No Accept at all does not match the route that wants one.
        let mut bare = server
            .send(http::Request::get(path).body(Vec::new()).unwrap())
            .await
            .unwrap();
        let body = bare.body_mut().next_chunk().await.unwrap().unwrap();
        assert_eq!(&body[..], br#"{"kind":"PartialObjectMetadata"}"#);
        assert!(server.unmatched().is_empty());
    }

    #[tokio::test]
    async fn a_response_can_be_made_from_the_request() {
        let server = FakeApiServer::new();
        server.always(
            RouteMatch::post("/echo"),
            FakeResponse::computed(|body| FakeResponse::json(201, &String::from_utf8_lossy(body))),
        );
        let request = http::Request::post("/echo")
            .body(b"[1]".to_vec())
            .expect("a request");
        let mut response = server.send(request).await.expect("an answer");
        assert_eq!(response.status(), StatusCode::CREATED);
        let body = response
            .body_mut()
            .next_chunk()
            .await
            .expect("a read")
            .expect("a body");
        assert_eq!(&body[..], b"[1]");
    }

    #[tokio::test]
    async fn responses_are_served_in_order_then_always_then_404() {
        let server = FakeApiServer::new();
        let route = RouteMatch::get("/version");
        server.on(route.clone(), FakeResponse::status(500));
        server.on(
            route.clone(),
            FakeResponse::kube_status(429, "TooManyRequests", "slow").retry_after_seconds(3),
        );
        let first = server.send(get("/version")).await.unwrap();
        assert_eq!(first.status(), 500);
        let second = server.send(get("/version")).await.unwrap();
        assert_eq!(second.status(), 429);
        assert_eq!(
            super::super::api::retry_after(second.headers(), 0),
            Some(Duration::from_secs(3))
        );
        let third = server.send(get("/version")).await.unwrap();
        assert_eq!(third.status(), 404);
        assert_eq!(server.unmatched().len(), 1);
        server.always(
            route,
            FakeResponse::json(200, r#"{"gitVersion":"v1.34.0"}"#),
        );
        let fourth = server.send(get("/version")).await.unwrap();
        assert_eq!(fourth.status(), 200);
    }

    #[tokio::test]
    async fn transport_failures_are_scripted() {
        let server = FakeApiServer::new();
        server.on(
            RouteMatch::get("/api/v1/pods"),
            FakeResponse::fail(TransportError::Timeout {
                server: "https://k8s.test".to_string(),
            }),
        );
        server.on(
            RouteMatch::get("/api/v1/pods"),
            FakeResponse::watch()
                .event("ADDED", "{}")
                .then_fail(TransportError::BodyInterrupted),
        );
        assert!(server.send(get("/api/v1/pods")).await.is_err());
        let mut response = server.send(get("/api/v1/pods")).await.unwrap();
        assert!(response.body_mut().next_line(64).await.unwrap().is_ok());
        assert_eq!(
            response.body_mut().next_line(64).await,
            Some(Err(TransportError::BodyInterrupted))
        );
    }

    #[test]
    fn query_components_are_decoded() {
        assert_eq!(decode_component("type%3DWarning"), "type=Warning");
        assert_eq!(decode_component("a+b"), "a b");
        assert_eq!(decode_component("100%"), "100%");
    }
}
