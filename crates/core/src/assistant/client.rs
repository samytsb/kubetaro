//! The client of the assistant server: one streamed round, the test request, and the
//! transports.
//!
//! `POST {base_path}/chat/completions`: the transport target is `scheme://authority` only,
//! so that the in-process fake and the network see the same path. The bearer is added by
//! the auth layer of the transport, from [`LlmCredentials`], whose refresh fails: a 401 is
//! final (one request, never two). No `Accept-Encoding`.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http::{Method, Request, header};
use kd_api::Code;
use kd_api::codes::param;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use super::sse::{SseDecoder, StreamAssembler};
use super::wire::{
    AnswerEnd, Assembled, ToolCall, WireMessage, chat_body, check_test_answer, error_message,
    failure_for_status, parse_json_answer, test_body,
};
use super::{AssistantFailure, Caps};
use crate::live::{
    ApiRequest, ApiResponse, ApiTransport, AuthError, AuthProgress, BodyStream, BoxFuture,
    ClusterTarget, CredentialSource, Credentials, ProxyEnv, RefreshReason, TransportError,
};
use crate::transport::{AuthorizedTransport, HyperTransport, TransportOptions};

/// Where the assistant server is.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Endpoint {
    /// `scheme://authority`: the transport target, and the `server` of messages.
    pub origin: String,
    /// The path of the base URL, without a trailing `/` (`/v1`, or empty).
    pub base_path: String,
}

impl Endpoint {
    /// Splits a base URL already checked by the settings (`https://host[:port][/path]`);
    /// `None` when it is not one.
    pub fn parse(base_url: &str) -> Option<Endpoint> {
        let (scheme, rest) = base_url.split_once("://")?;
        if scheme != "https" && scheme != "http" {
            return None;
        }
        let (authority, path) = match rest.find('/') {
            Some(slash) => rest.split_at(slash),
            None => (rest, ""),
        };
        if authority.is_empty() || authority.contains(['@', '?', '#']) {
            return None;
        }
        Some(Endpoint {
            origin: format!("{scheme}://{authority}"),
            base_path: path.trim_end_matches('/').to_string(),
        })
    }

    /// `{base_path}/chat/completions`.
    fn completions_path(&self) -> String {
        format!("{}/chat/completions", self.base_path)
    }
}

/// The bearer of the assistant server. Its refresh fails with
/// [`AuthError::Unauthorized`], so a 401 is final. Its `Debug` form never shows the key.
pub struct LlmCredentials {
    credentials: Credentials,
    progress: watch::Sender<AuthProgress>,
}

impl LlmCredentials {
    /// The source of `Authorization: Bearer <key>`.
    pub fn new(key: &str) -> Arc<LlmCredentials> {
        let (progress, _) = watch::channel(AuthProgress::Idle);
        Arc::new(LlmCredentials {
            credentials: Credentials::bearer(key),
            progress,
        })
    }
}

impl fmt::Debug for LlmCredentials {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("LlmCredentials")
    }
}

impl CredentialSource for LlmCredentials {
    fn current(&self) -> BoxFuture<'_, Result<Credentials, AuthError>> {
        let credentials = self.credentials.clone();
        Box::pin(async move { Ok(credentials) })
    }

    fn refresh(&self, _reason: RefreshReason) -> BoxFuture<'_, Result<Credentials, AuthError>> {
        Box::pin(async { Err(AuthError::Unauthorized) })
    }

    fn cancel(&self) {}

    fn progress(&self) -> watch::Receiver<AuthProgress> {
        self.progress.subscribe()
    }
}

/// The network transport to the assistant server: hyper + rustls with the system roots
/// (TLS verified), the proxy of `proxy_env` (loopback is never proxied), connect 10 s,
/// response headers 60 s.
pub fn network_transport(
    endpoint: &Endpoint,
    key: &str,
    proxy_env: ProxyEnv,
) -> Result<Arc<dyn ApiTransport>, AssistantFailure> {
    let options = TransportOptions {
        proxy_env,
        connect_timeout: Caps::CONNECT_TIMEOUT,
        header_timeout: Caps::HEADER_TIMEOUT,
        ..TransportOptions::default()
    };
    let credentials: Arc<dyn CredentialSource> = LlmCredentials::new(key);
    HyperTransport::new(
        ClusterTarget::new(endpoint.origin.clone()),
        credentials,
        options,
    )
    .map(|transport| Arc::new(transport) as Arc<dyn ApiTransport>)
    .map_err(|error| failure_for_transport(&error, &endpoint.origin))
}

/// The auth layer of the network transport over an in-process server (tests): the same
/// bearer path, no socket.
pub fn in_process_transport(server: Arc<dyn ApiTransport>, key: &str) -> Arc<dyn ApiTransport> {
    let credentials: Arc<dyn CredentialSource> = LlmCredentials::new(key);
    Arc::new(AuthorizedTransport::new(server, credentials))
}

/// The failure of a transport error (`Cancelled` is a stop, handled by the caller).
fn failure_for_transport(error: &TransportError, server: &str) -> AssistantFailure {
    let server_param = || [(param::SERVER, server.to_string())];
    match error {
        TransportError::Timeout { .. } => AssistantFailure::with(
            Code::AssistantTimeout,
            &[(param::SECONDS, Caps::HEADER_TIMEOUT.as_secs().to_string())],
        ),
        TransportError::Unreachable { .. }
        | TransportError::ConnectionLost { .. }
        | TransportError::BodyInterrupted
        | TransportError::Cancelled => {
            AssistantFailure::with(Code::AssistantUnreachable, &server_param())
        }
        TransportError::Tls { .. } => {
            AssistantFailure::with(Code::AssistantTlsFailed, &server_param())
        }
        TransportError::Proxy { .. } => AssistantFailure::new(Code::AssistantProxyFailed),
        TransportError::BodyTooLarge { .. } | TransportError::LineTooLong { .. } => {
            AssistantFailure::new(Code::AssistantBadAnswer)
        }
        TransportError::InvalidRequest { .. } => AssistantFailure::new(Code::AssistantInvalidUrl),
        TransportError::Credentials(_) => AssistantFailure::new(Code::AssistantUnauthorized),
    }
}

/// `timeout` after `duration` of silence.
fn idle_timeout(duration: Duration) -> AssistantFailure {
    AssistantFailure::with(
        Code::AssistantTimeout,
        &[(param::SECONDS, duration.as_secs().to_string())],
    )
}

/// How one round ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoundOutcome {
    /// The model asked for tools; `text` is what the round said before.
    Tools {
        /// The text of the round.
        text: String,
        /// The calls, in order.
        calls: Vec<ToolCall>,
    },
    /// The final answer.
    Answer {
        /// The text.
        text: String,
    },
    /// The answer stopped early; the text is kept.
    Cut {
        /// The text received.
        text: String,
    },
    /// The user stopped the turn.
    Stopped {
        /// The text received before the stop.
        text: String,
    },
    /// The round failed.
    Failed {
        /// The text received before the failure.
        text: String,
        /// Why.
        failure: AssistantFailure,
    },
}

impl RoundOutcome {
    /// The text received in the round.
    pub fn text(&self) -> &str {
        match self {
            RoundOutcome::Tools { text, .. }
            | RoundOutcome::Answer { text }
            | RoundOutcome::Cut { text }
            | RoundOutcome::Stopped { text }
            | RoundOutcome::Failed { text, .. } => text,
        }
    }

    fn failed(text: &str, failure: AssistantFailure) -> RoundOutcome {
        RoundOutcome::Failed {
            text: text.to_string(),
            failure,
        }
    }
}

/// One round, its last HTTP status (0 without an answer) and its duration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoundReport {
    /// How it ended.
    pub outcome: RoundOutcome,
    /// The HTTP status of the answer, 0 when none came.
    pub status: u16,
    /// From the request to the end of the answer.
    pub duration: Duration,
}

/// The client of one assistant server and model.
pub struct LlmClient {
    transport: Arc<dyn ApiTransport>,
    endpoint: Endpoint,
    model: String,
}

impl fmt::Debug for LlmClient {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("LlmClient").finish_non_exhaustive()
    }
}

impl LlmClient {
    /// A client sending through `transport` (built for `endpoint`).
    pub fn new(transport: Arc<dyn ApiTransport>, endpoint: Endpoint, model: String) -> Self {
        LlmClient {
            transport,
            endpoint,
            model,
        }
    }

    /// `scheme://authority` of the server.
    pub fn server(&self) -> &str {
        &self.endpoint.origin
    }

    /// The POST of `body`.
    fn request(&self, body: Vec<u8>, accept: &'static str) -> Result<ApiRequest, AssistantFailure> {
        Request::builder()
            .method(Method::POST)
            .uri(self.endpoint.completions_path())
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ACCEPT, accept)
            .body(body)
            .map_err(|_| AssistantFailure::new(Code::AssistantInvalidUrl))
    }

    /// Sends `request`; `Err` holds the outcome when no answer came.
    async fn send(
        &self,
        request: ApiRequest,
        cancel: &CancellationToken,
    ) -> Result<ApiResponse, (RoundOutcome, u16)> {
        let sent = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err((RoundOutcome::Stopped { text: String::new() }, 0)),
            sent = self.transport.send(request) => sent,
        };
        match sent {
            Ok(response) => Ok(response),
            Err(TransportError::Cancelled) => Err((
                RoundOutcome::Stopped {
                    text: String::new(),
                },
                0,
            )),
            // The refresh of `LlmCredentials` fails only after a 401.
            Err(TransportError::Credentials(_)) => Err((
                RoundOutcome::failed("", AssistantFailure::new(Code::AssistantUnauthorized)),
                401,
            )),
            Err(error) => Err((
                RoundOutcome::failed("", failure_for_transport(&error, self.server())),
                0,
            )),
        }
    }

    /// One round: sends the conversation and reads the answer, calling `on_delta` with each
    /// piece of text. `cancel` stops the request and the read.
    pub async fn stream_round(
        &self,
        system: &str,
        messages: &[WireMessage],
        round: u8,
        cancel: &CancellationToken,
        on_delta: &mut (dyn FnMut(&str) + Send),
    ) -> RoundReport {
        let started = tokio::time::Instant::now();
        let body = chat_body(&self.model, system, messages);
        // A conversation that grew past the hard cap is not sent: the turn ends cut.
        let (outcome, status) = if body.len() > Caps::REQUEST_BYTES {
            (
                RoundOutcome::Cut {
                    text: String::new(),
                },
                0,
            )
        } else {
            self.round(body, round, cancel, on_delta).await
        };
        RoundReport {
            outcome,
            status,
            duration: started.elapsed(),
        }
    }

    async fn round(
        &self,
        body: Vec<u8>,
        round: u8,
        cancel: &CancellationToken,
        on_delta: &mut (dyn FnMut(&str) + Send),
    ) -> (RoundOutcome, u16) {
        let request = match self.request(body, "text/event-stream") {
            Ok(request) => request,
            Err(failure) => return (RoundOutcome::failed("", failure), 0),
        };
        let response = match self.send(request, cancel).await {
            Ok(response) => response,
            Err(answer) => return answer,
        };
        let status = response.status().as_u16();
        if !response.status().is_success() {
            let outcome = match read_body(
                response.into_body(),
                Caps::ERROR_BODY_BYTES,
                cancel,
                self.server(),
            )
            .await
            {
                BodyRead::Stopped => RoundOutcome::Stopped {
                    text: String::new(),
                },
                read => {
                    let message = match read {
                        BodyRead::Bytes(bytes) => error_message(&bytes),
                        _ => None,
                    };
                    RoundOutcome::failed("", failure_for_status(status, message, self.server()))
                }
            };
            return (outcome, status);
        }
        if is_json(&response) {
            let outcome = match read_body(
                response.into_body(),
                Caps::ANSWER_BODY_BYTES,
                cancel,
                self.server(),
            )
            .await
            {
                BodyRead::Bytes(bytes) => match parse_json_answer(&bytes, round) {
                    Ok(assembled) => match pass_on(&assembled.text, &assembled.text, on_delta) {
                        Some(kept) => RoundOutcome::Cut { text: kept },
                        None => outcome_of(assembled),
                    },
                    Err(failure) => RoundOutcome::failed("", failure),
                },
                BodyRead::Stopped => RoundOutcome::Stopped {
                    text: String::new(),
                },
                BodyRead::Failed(failure) => RoundOutcome::failed("", failure),
            };
            return (outcome, status);
        }
        (
            self.read_stream(response, round, cancel, on_delta).await,
            status,
        )
    }

    /// Reads a streamed answer.
    async fn read_stream(
        &self,
        mut response: ApiResponse,
        round: u8,
        cancel: &CancellationToken,
        on_delta: &mut (dyn FnMut(&str) + Send),
    ) -> RoundOutcome {
        let body = response.body_mut();
        let mut decoder = SseDecoder::new();
        let mut assembler = StreamAssembler::new();
        'read: loop {
            let next = tokio::select! {
                biased;
                () = cancel.cancelled() => {
                    return RoundOutcome::Stopped { text: assembler.text().to_string() };
                }
                next = tokio::time::timeout(Caps::IDLE, body.next_chunk()) => next,
            };
            let chunk = match next {
                Err(_) => return RoundOutcome::failed(assembler.text(), idle_timeout(Caps::IDLE)),
                Ok(None) => break 'read,
                Ok(Some(Ok(chunk))) => chunk,
                Ok(Some(Err(TransportError::Cancelled))) => {
                    return RoundOutcome::Stopped {
                        text: assembler.text().to_string(),
                    };
                }
                Ok(Some(Err(TransportError::BodyInterrupted))) if !assembler.text().is_empty() => {
                    return RoundOutcome::Cut {
                        text: assembler.text().to_string(),
                    };
                }
                Ok(Some(Err(error))) => {
                    return RoundOutcome::failed(
                        assembler.text(),
                        failure_for_transport(&error, self.server()),
                    );
                }
            };
            let payloads = match decoder.push(&chunk) {
                Ok(payloads) => payloads,
                Err(failure) => return RoundOutcome::failed(assembler.text(), failure),
            };
            for payload in payloads {
                let delta = match assembler.feed(&payload) {
                    Ok(delta) => delta,
                    Err(failure) => return RoundOutcome::failed(assembler.text(), failure),
                };
                if let Some(kept) = pass_on(assembler.text(), &delta, on_delta) {
                    return RoundOutcome::Cut { text: kept };
                }
                if assembler.is_done() {
                    break 'read;
                }
            }
        }
        if !assembler.is_done()
            && let Ok(Some(payload)) = decoder.finish()
        {
            match assembler.feed(&payload) {
                Ok(delta) => {
                    if let Some(kept) = pass_on(assembler.text(), &delta, on_delta) {
                        return RoundOutcome::Cut { text: kept };
                    }
                }
                // A last payload cut by the end of the stream: the round is cut.
                Err(failure) if failure.code == Code::AssistantBadAnswer => {}
                Err(failure) => return RoundOutcome::failed(assembler.text(), failure),
            }
        }
        outcome_of(assembler.finish(round))
    }

    /// The "Save and test" request: one tiny non-streamed request with one tool. Returns
    /// the result and the HTTP status (0 without an answer).
    pub async fn test(&self) -> (Result<(), AssistantFailure>, u16) {
        let cancel = CancellationToken::new();
        let attempt = async {
            let request = self
                .request(test_body(&self.model), "application/json")
                .map_err(|failure| (failure, 0))?;
            let response = match self.send(request, &cancel).await {
                Ok(response) => response,
                Err((RoundOutcome::Failed { failure, .. }, status)) => {
                    return Err((failure, status));
                }
                Err((_, status)) => {
                    return Err((AssistantFailure::new(Code::AssistantUnreachable), status));
                }
            };
            let status = response.status().as_u16();
            let limit = if response.status().is_success() {
                Caps::ANSWER_BODY_BYTES
            } else {
                Caps::ERROR_BODY_BYTES
            };
            let read = read_body(response.into_body(), limit, &cancel, self.server()).await;
            if !(200..300).contains(&status) {
                let message = match read {
                    BodyRead::Bytes(bytes) => error_message(&bytes),
                    _ => None,
                };
                return Err((failure_for_status(status, message, self.server()), status));
            }
            match read {
                BodyRead::Bytes(bytes) => {
                    check_test_answer(&bytes).map_err(|failure| (failure, status))
                }
                BodyRead::Failed(failure) => Err((failure, status)),
                BodyRead::Stopped => {
                    Err((AssistantFailure::new(Code::AssistantUnreachable), status))
                }
            }
            .map(|()| status)
        };
        let attempt = async {
            match attempt.await {
                Ok(status) => (Ok(()), status),
                Err((failure, status)) => (Err(failure), status),
            }
        };
        match tokio::time::timeout(Caps::IDLE, attempt).await {
            Ok(result) => result,
            Err(_) => (Err(idle_timeout(Caps::IDLE)), 0),
        }
    }
}

/// Whether the answer is a JSON body (`application/json`, any parameters).
fn is_json(response: &ApiResponse) -> bool {
    response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|media| media.trim().eq_ignore_ascii_case("application/json"))
}

/// Passes on `delta`, the end of the round's `text`. Past [`Caps::ANSWER_BYTES`] of text,
/// passes on only what fits and returns the text the round keeps (it ends cut there).
fn pass_on(text: &str, delta: &str, on_delta: &mut (dyn FnMut(&str) + Send)) -> Option<String> {
    if text.len() <= Caps::ANSWER_BYTES {
        if !delta.is_empty() {
            on_delta(delta);
        }
        return None;
    }
    let mut end = Caps::ANSWER_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let kept = &text[..end];
    let before = text.len().saturating_sub(delta.len());
    if kept.len() > before {
        on_delta(&kept[before..]);
    }
    Some(kept.to_string())
}

/// A whole body read.
enum BodyRead {
    Bytes(Bytes),
    Stopped,
    Failed(AssistantFailure),
}

/// Reads at most `limit` bytes of `body`, an answer of `server`, within [`Caps::IDLE`].
async fn read_body(
    body: BodyStream,
    limit: usize,
    cancel: &CancellationToken,
    server: &str,
) -> BodyRead {
    let read = tokio::select! {
        biased;
        () = cancel.cancelled() => return BodyRead::Stopped,
        read = tokio::time::timeout(Caps::IDLE, body.collect_limited(limit)) => read,
    };
    match read {
        Err(_) => BodyRead::Failed(idle_timeout(Caps::IDLE)),
        Ok(Ok(bytes)) => BodyRead::Bytes(bytes),
        Ok(Err(TransportError::Cancelled)) => BodyRead::Stopped,
        Ok(Err(error)) => BodyRead::Failed(failure_for_transport(&error, server)),
    }
}

/// The outcome of an assembled round.
fn outcome_of(assembled: Assembled) -> RoundOutcome {
    match assembled.end {
        AnswerEnd::Tools => RoundOutcome::Tools {
            text: assembled.text,
            calls: assembled.calls,
        },
        AnswerEnd::Done => RoundOutcome::Answer {
            text: assembled.text,
        },
        AnswerEnd::Cut => RoundOutcome::Cut {
            text: assembled.text,
        },
        AnswerEnd::Failed(failure) => RoundOutcome::Failed {
            text: assembled.text,
            failure,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::fake::{FakeApiServer, FakeResponse, RouteMatch};

    fn client(server: &FakeApiServer) -> LlmClient {
        let endpoint = Endpoint::parse("http://127.0.0.1:9/v1").unwrap_or(Endpoint {
            origin: String::new(),
            base_path: String::new(),
        });
        LlmClient::new(
            in_process_transport(Arc::new(server.clone()), "kd-witness-llm-key"),
            endpoint,
            "fake-model".to_string(),
        )
    }

    #[test]
    fn base_urls_split_into_origin_and_path() {
        assert_eq!(
            Endpoint::parse("https://llm.example:8443/v1"),
            Some(Endpoint {
                origin: "https://llm.example:8443".to_string(),
                base_path: "/v1".to_string(),
            })
        );
        assert_eq!(
            Endpoint::parse("http://127.0.0.1:4000").map(|endpoint| endpoint.base_path),
            Some(String::new())
        );
        assert_eq!(Endpoint::parse("ftp://h"), None);
    }

    #[tokio::test]
    async fn a_401_is_final_and_a_stream_is_read() {
        let server = FakeApiServer::new();
        server.on(
            RouteMatch::post("/v1/chat/completions"),
            FakeResponse::json(401, r#"{"error":{"message":"bad key"}}"#),
        );
        server.on(
            RouteMatch::post("/v1/chat/completions"),
            FakeResponse::status(200)
                .content_type("text/event-stream")
                .chunk("data: {\"choices\":[{\"delta\":{\"content\":\"O\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"K\"},\"finish_reason\":\"stop\"}]}\n\n")
                .chunk("data: [DONE]\n\n"),
        );
        let client = client(&server);
        let cancel = CancellationToken::new();
        let mut deltas = Vec::new();
        let mut on_delta = |delta: &str| deltas.push(delta.to_string());
        let refused = client
            .stream_round("system", &[], 0, &cancel, &mut on_delta)
            .await;
        assert_eq!(
            refused.outcome,
            RoundOutcome::failed("", AssistantFailure::new(Code::AssistantUnauthorized))
        );
        assert_eq!(server.requests().len(), 1, "a 401 is never resent");
        let answered = client
            .stream_round("system", &[], 0, &cancel, &mut on_delta)
            .await;
        assert_eq!(
            answered.outcome,
            RoundOutcome::Answer {
                text: "OK".to_string()
            }
        );
        assert_eq!(answered.status, 200);
        assert_eq!(deltas, ["O", "K"]);
        let requests = server.requests();
        assert_eq!(requests.len(), 2);
        assert!(
            requests
                .iter()
                .all(|request| request.bearer_is("kd-witness-llm-key"))
        );
        assert_eq!(requests[1].accept(), Some("text/event-stream"));
        assert!(server.unmatched().is_empty());
    }

    #[tokio::test]
    async fn a_long_answer_and_a_large_request_are_cut() {
        let server = FakeApiServer::new();
        let long = "é".repeat(Caps::ANSWER_BYTES);
        let answer = serde_json::json!({
            "choices": [{"message": {"content": long}, "finish_reason": "stop"}],
        });
        server.on(
            RouteMatch::post("/v1/chat/completions"),
            FakeResponse::json(200, &answer.to_string()),
        );
        let client = client(&server);
        let cancel = CancellationToken::new();
        let mut shown = String::new();
        let mut on_delta = |delta: &str| shown.push_str(delta);
        let report = client
            .stream_round("system", &[], 1, &cancel, &mut on_delta)
            .await;
        let RoundOutcome::Cut { text } = report.outcome else {
            panic!("{:?}", report.outcome);
        };
        assert!(text.len() <= Caps::ANSWER_BYTES && text.len() > Caps::ANSWER_BYTES - 4);
        assert_eq!(shown, text);

        let huge = [WireMessage::AssistantText("y".repeat(Caps::REQUEST_BYTES))];
        let report = client
            .stream_round("system", &huge, 2, &cancel, &mut |_: &str| {})
            .await;
        assert_eq!(
            (report.outcome, report.status),
            (
                RoundOutcome::Cut {
                    text: String::new()
                },
                0
            )
        );
        assert_eq!(server.requests().len(), 1, "the large request is not sent");
    }

    /// A connection cut in the middle of a body that is not streamed is the network, not a
    /// server that speaks another format.
    #[tokio::test]
    async fn a_body_cut_by_the_network_says_the_server_is_unreachable() {
        for error in [
            TransportError::BodyInterrupted,
            TransportError::ConnectionLost {
                server: String::new(),
                reason: String::new(),
            },
        ] {
            let server = FakeApiServer::new();
            server.always(
                RouteMatch::post("/v1/chat/completions"),
                FakeResponse::json(200, r#"{"choices":["#).then_fail(error),
            );
            let client = client(&server);
            let cut = AssistantFailure::with(
                Code::AssistantUnreachable,
                &[(param::SERVER, client.server().to_string())],
            );
            assert_eq!(client.test().await, (Err(cut.clone()), 200));
            let report = client
                .stream_round("system", &[], 0, &CancellationToken::new(), &mut |_| {})
                .await;
            assert_eq!(report.outcome, RoundOutcome::failed("", cut));
        }
    }

    #[tokio::test]
    async fn the_test_request_needs_choices() {
        let server = FakeApiServer::new();
        server.on(
            RouteMatch::post("/v1/chat/completions"),
            FakeResponse::json(200, r#"{"choices":[{"message":{"content":"OK"}}]}"#),
        );
        server.on(
            RouteMatch::post("/v1/chat/completions"),
            FakeResponse::json(
                400,
                r#"{"error":{"message":"tools are not supported by this model"}}"#,
            ),
        );
        let client = client(&server);
        assert_eq!(client.test().await, (Ok(()), 200));
        let (refused, status) = client.test().await;
        assert_eq!(status, 400);
        assert_eq!(
            refused.map_err(|failure| failure.code),
            Err(Code::AssistantToolsRefused)
        );
        let body: serde_json::Value =
            serde_json::from_slice(&server.requests()[0].body).unwrap_or_default();
        assert_eq!(body["stream"], serde_json::json!(false));
        assert_eq!(body["max_tokens"], serde_json::json!(16));
        assert_eq!(
            body["tools"][0]["function"]["name"],
            serde_json::json!("ping")
        );
    }
}
