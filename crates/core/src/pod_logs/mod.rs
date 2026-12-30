//! The logs of one container.
//!
//! # Use
//!
//! ```no_run
//! # async fn run(transport: std::sync::Arc<dyn kd_core::live::ApiTransport>) {
//! use kd_core::pod_logs::{LogOpen, LogRequest, LogStart, open_logs};
//!
//! let request = LogRequest {
//!     namespace: "payments".to_string(),
//!     pod: "api-0".to_string(),
//!     container: "app".to_string(),
//!     previous: false,
//!     follow: true,
//!     start: LogStart::Tail(1_000),
//! };
//! if let LogOpen::Streaming(mut reader) = open_logs(&*transport, &request).await {
//!     while let Some(Ok(lines)) = reader.next_batch().await {
//!         // each line: its kubelet timestamp, its cleaned text, whether it was cut
//! #       let _ = lines;
//!     }
//! }
//! # }
//! ```
//!
//! # Rules
//!
//! - **Request**: `GET /api/v1/namespaces/{ns}/pods/{name}/log`, built with
//!   `kube::core::Request::logs`, with `container`, `timestamps=true` always,
//!   `follow` and `previous` when asked, `tailLines` on the first open and `sinceTime`
//!   (floored to the second, as client-go does) on a resume. `Accept: */*`: the server
//!   answers in `text/plain`.
//! - **Answers**: 403 is `rbac.forbidden` with the verb `get` and the resource
//!   `pods/log`; 404 is `detail.not_found`; a 400 whose message says the
//!   previous terminated container is not found is `logs.no_previous_container`; a 400
//!   whose message says the container is waiting to start is
//!   [`LogOpen::WaitingToStart`] (the caller asks again later). A transport error, a
//!   429 or a server error (a kubelet that does not answer) is [`LogOpen::Interrupted`]: the
//!   caller offers "Reprendre". Any other 4xx is `read.failed` (what the kubelet says of a
//!   container it does not have). Both have the status and the `message` of the `Status`,
//!   cleaned. Nothing else of the body leaves this module, and nothing of it is logged.
//! - **Lines** are read as they arrive, one batch per chunk. A line longer than
//!   [`MAX_LOG_LINE_BYTES`] is cut (marked `truncated`) and the rest of it is skipped
//!   without being kept: memory stays bounded whatever the server sends. The kubelet
//!   timestamp is split off and parsed (nanoseconds); the text is cleaned by
//!   [`kd_api::text::log_safe`] (no control character, no bidi control, no escape
//!   sequence, SGR included).
//! - **Resume without duplicates**: the server answers `sinceTime` from the
//!   start of that second, so a resumed stream repeats lines. [`ResumeFilter`] drops
//!   every line older than the last line received, and as many lines at exactly that
//!   time as were already received.
//!
//! No idle deadline: a followed container may stay silent for hours, which cannot be
//! told apart from a half-open connection without a heartbeat (the log endpoint has
//! none). The stream ends when the server closes it, or when its future is dropped.
//!
//! Depends only on [`crate::live`], [`crate::delete::status_message`] and `kd-api`.

use bytes::Bytes;
use http::{HeaderValue, StatusCode, header};
use kd_api::codes::param;
use kd_api::detail::MAX_LOG_LINE_BYTES;
use kd_api::text::{display_safe, log_safe};
use kd_api::{Code, Kind, Params, UnixMillis};
use kube_core::Request;
use kube_core::subresource::LogParams;

use crate::delete::status_message;
use crate::live::{
    ApiRequest, ApiTransport, BodyStream, HasCode, TransportError, code_for_status, params_of,
};

/// Largest error body read to say what a refusal is.
const MAX_ERROR_BODY_BYTES: usize = 64 * 1024;

/// Longest waiting reason kept from a 400 message (`CreateContainerConfigError`).
const MAX_REASON_CHARS: usize = 64;

/// Where a stream starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogStart {
    /// The last lines (`tailLines`), on the first open.
    Tail(u32),
    /// From a time, in nanoseconds since the Unix epoch (`sinceTime`, floored to the
    /// second), on a resume.
    Since {
        /// The time of the last line received.
        at_nanos: i128,
    },
}

/// One log request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogRequest {
    /// Namespace of the Pod.
    pub namespace: String,
    /// Name of the Pod.
    pub pod: String,
    /// The container.
    pub container: String,
    /// The previous instance of the container.
    pub previous: bool,
    /// Keep the stream open for new lines.
    pub follow: bool,
    /// Where the stream starts.
    pub start: LogStart,
}

impl LogRequest {
    /// The request, built with `kube::core::Request::logs`. `None` when a
    /// name cannot go in a URL.
    pub fn build(&self) -> Option<ApiRequest> {
        let collection = crate::live::ResourceSpec::pods()
            .object_path(Some(&self.namespace), &self.pod)
            .ok()
            .and_then(|path| path.rsplit_once('/').map(|(parent, _)| parent.to_string()))?;
        if !is_container_name(&self.container) {
            return None;
        }
        let (tail_lines, since_time) = match self.start {
            LogStart::Tail(lines) => (Some(i64::from(lines)), None),
            LogStart::Since { at_nanos } => (None, jiff::Timestamp::from_nanosecond(at_nanos).ok()),
        };
        let params = LogParams {
            container: Some(self.container.clone()),
            follow: self.follow,
            previous: self.previous,
            tail_lines,
            since_time,
            timestamps: true,
            ..LogParams::default()
        };
        let mut built = Request::new(collection).logs(&self.pod, &params).ok()?;
        built
            .headers_mut()
            .insert(header::ACCEPT, HeaderValue::from_static("*/*"));
        // kube-core writes `log?&container=…`: drop the empty pairs.
        let uri = built.uri();
        let query: Vec<&str> = uri
            .query()
            .unwrap_or_default()
            .split('&')
            .filter(|pair| !pair.is_empty())
            .collect();
        let tidy = format!("{}?{}", uri.path(), query.join("&"));
        *built.uri_mut() = tidy.parse().ok()?;
        Some(built)
    }

    /// The parameters of the codes about this Pod (`kind`, `namespace`, `name`).
    fn pod_params(&self) -> Params {
        params_of([
            (param::KIND, Some(Kind::Pod.as_str().to_string())),
            (param::NAMESPACE, Some(self.namespace.clone())),
            (param::NAME, Some(self.pod.clone())),
        ])
    }
}

/// A container name: lower-case letters, digits and `-`, 1 to 63 bytes (a DNS label).
fn is_container_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 63
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

/// What opening a stream gave.
#[derive(Debug)]
pub enum LogOpen {
    /// The stream is open: read its lines.
    Streaming(LogReader),
    /// The container has not started yet (a 400 "is waiting to start"); ask again later.
    WaitingToStart {
        /// The waiting reason of the message (`ContainerCreating`), if any.
        reason: Option<String>,
    },
    /// The logs cannot be read (403, 404, no previous container, another 4xx).
    Failed {
        /// The code.
        code: Code,
        /// Its parameters.
        params: Params,
    },
    /// The request did not get through (network, timeout, 429, server error): "Reprendre".
    Interrupted {
        /// The code.
        code: Code,
        /// What the server answered, when it did: its status and its sentence.
        params: Params,
    },
}

/// Opens the stream of `request`.
pub async fn open_logs(transport: &dyn ApiTransport, request: &LogRequest) -> LogOpen {
    let Some(built) = request.build() else {
        return LogOpen::Failed {
            code: Code::ReadFailed,
            params: Params::new(),
        };
    };
    let response = match transport.send(built).await {
        Ok(response) => response,
        Err(error) => {
            return LogOpen::Interrupted {
                code: error.code(),
                params: Params::new(),
            };
        }
    };
    let status = response.status();
    if status.is_success() {
        return LogOpen::Streaming(LogReader::new(response.into_body()));
    }
    match status {
        StatusCode::FORBIDDEN => LogOpen::Failed {
            code: Code::RbacForbidden,
            params: params_of([
                (param::KIND, Some(Kind::Pod.as_str().to_string())),
                (param::NAMESPACE, Some(request.namespace.clone())),
                (param::VERB, Some("get".to_string())),
                (param::RESOURCE, Some("pods/log".to_string())),
            ]),
        },
        StatusCode::NOT_FOUND => LogOpen::Failed {
            code: Code::DetailNotFound,
            params: request.pod_params(),
        },
        _ => {
            let body = response.into_body().collect_limited(MAX_ERROR_BODY_BYTES);
            let body = body.await.unwrap_or_default();
            match status {
                StatusCode::BAD_REQUEST => classify_bad_request(&body, request),
                StatusCode::TOO_MANY_REQUESTS => LogOpen::Interrupted {
                    code: Code::WatchThrottled,
                    params: said(status, &body),
                },
                _ if status.is_server_error() => LogOpen::Interrupted {
                    code: Code::ReadFailed,
                    params: said(status, &body),
                },
                _ => refused(status, &body, request),
            }
        }
    }
}

/// The `message` of a `Status` body (or the body itself when it is not JSON).
fn error_message(body: &[u8]) -> String {
    let message = serde_json::from_slice::<serde_json::Value>(body)
        .ok()
        .and_then(|status| status.get("message")?.as_str().map(str::to_string))
        .unwrap_or_else(|| String::from_utf8_lossy(body).into_owned());
    display_safe(&message).into_owned()
}

/// The status of an answer and its sentence. A body that is no `Status` is not said: it may hold
/// anything, lines of the log too.
fn said(status: StatusCode, body: &[u8]) -> Params {
    params_of([
        (param::STATUS, Some(status.as_u16().to_string())),
        (param::MESSAGE, status_message(body)),
    ])
}

/// A refusal that has no meaning of its own here.
fn refused(status: StatusCode, body: &[u8], request: &LogRequest) -> LogOpen {
    match code_for_status(status) {
        Some(code) if code != Code::ReadFailed => LogOpen::Failed {
            code,
            params: request.pod_params(),
        },
        _ => LogOpen::Failed {
            code: Code::ReadFailed,
            params: said(status, body),
        },
    }
}

/// The meaning of a 400 answer: no previous container, a container not started yet,
/// or another error.
fn classify_bad_request(body: &[u8], request: &LogRequest) -> LogOpen {
    let message = error_message(body);
    let lower = message.to_lowercase();
    if lower.contains("previous terminated container") {
        return LogOpen::Failed {
            code: Code::LogsNoPreviousContainer,
            params: params_of([(param::CONTAINER, Some(request.container.clone()))]),
        };
    }
    if let Some(position) = lower.find("waiting to start") {
        // `position` comes from the lower-case copy: read the original safely.
        let rest = message
            .get(position + "waiting to start".len()..)
            .unwrap_or_default();
        let reason: String = rest
            .trim_start_matches([':', ' '])
            .chars()
            .take_while(char::is_ascii_alphanumeric)
            .take(MAX_REASON_CHARS)
            .collect();
        return LogOpen::WaitingToStart {
            reason: (!reason.is_empty()).then_some(reason),
        };
    }
    refused(StatusCode::BAD_REQUEST, body, request)
}

/// One line of a log stream.
#[derive(Clone, PartialEq, Eq)]
pub struct RawLogLine {
    /// The kubelet timestamp in nanoseconds since the Unix epoch, `None` when the line
    /// had none that could be read.
    pub at_nanos: Option<i128>,
    /// The text after the timestamp, cleaned by [`kd_api::text::log_safe`].
    pub text: String,
    /// The line was longer than [`MAX_LOG_LINE_BYTES`] and was cut.
    pub truncated: bool,
}

impl RawLogLine {
    /// The timestamp in milliseconds.
    pub fn at_millis(&self) -> Option<UnixMillis> {
        let millis = self.at_nanos? / 1_000_000;
        i64::try_from(millis).ok()
    }
}

impl std::fmt::Debug for RawLogLine {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Log text never reaches a log file.
        formatter
            .debug_struct("RawLogLine")
            .field("at_nanos", &self.at_nanos)
            .field("bytes", &self.text.len())
            .field("truncated", &self.truncated)
            .finish()
    }
}

/// Splits one raw line (without its `\n`) into its timestamp and its cleaned text.
pub fn parse_line(raw: &[u8], truncated: bool) -> RawLogLine {
    let mut text = String::from_utf8_lossy(raw).into_owned();
    if truncated && text.ends_with('\u{fffd}') {
        // A character cut in the middle by the length limit.
        text.pop();
    }
    if text.ends_with('\r') {
        text.pop();
    }
    let (at_nanos, message) = match text.split_once(' ') {
        Some((head, rest)) => match parse_timestamp(head) {
            Some(at) => (Some(at), rest),
            None => (None, text.as_str()),
        },
        None => match parse_timestamp(&text) {
            Some(at) => (Some(at), ""),
            None => (None, text.as_str()),
        },
    };
    RawLogLine {
        at_nanos,
        text: log_safe(message).into_owned(),
        truncated,
    }
}

/// An RFC 3339 timestamp in nanoseconds.
fn parse_timestamp(text: &str) -> Option<i128> {
    let timestamp: jiff::Timestamp = text.parse().ok()?;
    Some(timestamp.as_nanosecond())
}

/// Reads the lines of an open stream.
pub struct LogReader {
    body: BodyStream,
    /// The bytes of the line in progress, at most [`MAX_LOG_LINE_BYTES`].
    current: Vec<u8>,
    /// The line in progress went over the limit: the rest of it is skipped.
    truncated: bool,
    finished: bool,
}

impl std::fmt::Debug for LogReader {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LogReader")
            .field("buffered_len", &self.current.len())
            .field("finished", &self.finished)
            .finish()
    }
}

impl LogReader {
    /// A reader of `body` (tests build one over a fake body).
    pub fn new(body: BodyStream) -> Self {
        LogReader {
            body,
            current: Vec::new(),
            truncated: false,
            finished: false,
        }
    }

    /// The complete lines of the next chunk (possibly none), oldest first; at the end
    /// of the body, the last line without `\n`, then `None`. An error cuts the stream.
    pub async fn next_batch(&mut self) -> Option<Result<Vec<RawLogLine>, TransportError>> {
        if self.finished {
            return None;
        }
        match self.body.next_chunk().await {
            Some(Ok(chunk)) => Some(Ok(self.split(&chunk))),
            Some(Err(error)) => {
                self.finished = true;
                Some(Err(error))
            }
            None => {
                self.finished = true;
                if self.current.is_empty() && !self.truncated {
                    return None;
                }
                let last = self.take_line();
                Some(Ok(vec![last]))
            }
        }
    }

    /// The lines completed by `chunk`.
    fn split(&mut self, chunk: &Bytes) -> Vec<RawLogLine> {
        let mut lines = Vec::new();
        for piece in chunk.split_inclusive(|byte| *byte == b'\n') {
            let (content, ends_line) = match piece.split_last() {
                Some((&b'\n', content)) => (content, true),
                _ => (piece, false),
            };
            let room = MAX_LOG_LINE_BYTES.saturating_sub(self.current.len());
            if content.len() > room {
                self.current.extend_from_slice(&content[..room]);
                self.truncated = true;
            } else {
                self.current.extend_from_slice(content);
            }
            if ends_line {
                lines.push(self.take_line());
            }
        }
        lines
    }

    /// The line in progress, parsed; starts a new one.
    fn take_line(&mut self) -> RawLogLine {
        let line = parse_line(&self.current, self.truncated);
        self.current.clear();
        self.truncated = false;
        line
    }
}

/// Where a session stands: the time of its last line, and how many lines it received at
/// exactly that time (several lines can share a timestamp).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResumePoint {
    /// Time of the last line received, in nanoseconds.
    pub at_nanos: i128,
    /// Lines received at exactly `at_nanos`.
    pub lines_at_that_time: usize,
}

impl ResumePoint {
    /// Moves the point past `line` (a line without timestamp leaves it as it is).
    pub fn advance(point: &mut Option<ResumePoint>, line: &RawLogLine) {
        let Some(at) = line.at_nanos else {
            return;
        };
        match point {
            Some(current) if current.at_nanos == at => current.lines_at_that_time += 1,
            Some(current) if current.at_nanos > at => {}
            _ => {
                *point = Some(ResumePoint {
                    at_nanos: at,
                    lines_at_that_time: 1,
                });
            }
        }
    }
}

/// Drops the lines of a resumed stream that were already received.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResumeFilter {
    point: ResumePoint,
    /// Lines at exactly the time of the point seen so far in the resumed stream.
    seen_at_point: usize,
    /// A line newer than the point went through: everything after it is new.
    past: bool,
}

impl ResumeFilter {
    /// A filter for a stream resumed at `point`.
    pub fn new(point: ResumePoint) -> Self {
        ResumeFilter {
            point,
            seen_at_point: 0,
            past: false,
        }
    }

    /// Whether `line` is new.
    pub fn keep(&mut self, line: &RawLogLine) -> bool {
        if self.past {
            return true;
        }
        let Some(at) = line.at_nanos else {
            // Without a timestamp, nothing tells: keep the line.
            return true;
        };
        if at < self.point.at_nanos {
            return false;
        }
        if at == self.point.at_nanos {
            self.seen_at_point += 1;
            return self.seen_at_point > self.point.lines_at_that_time;
        }
        self.past = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: i128 = 1_000_000_000;

    fn request(start: LogStart) -> LogRequest {
        LogRequest {
            namespace: "payments".to_string(),
            pod: "api-0".to_string(),
            container: "app".to_string(),
            previous: false,
            follow: true,
            start,
        }
    }

    #[test]
    fn the_first_open_tails_and_a_resume_starts_at_the_second() {
        let first = request(LogStart::Tail(1_000)).build().unwrap_or_default();
        assert_eq!(
            first.uri().path(),
            "/api/v1/namespaces/payments/pods/api-0/log"
        );
        assert_eq!(
            first.uri().query(),
            Some("container=app&follow=true&tailLines=1000&timestamps=true")
        );
        assert_eq!(first.headers()[header::ACCEPT], "*/*");
        // 2026-11-14T08:00:05.700Z
        let at_nanos = 1_794_643_205_700 * 1_000_000;
        let mut previous = request(LogStart::Since { at_nanos });
        previous.previous = true;
        previous.follow = false;
        let resumed = previous.build().unwrap_or_default();
        assert_eq!(
            resumed.uri().query(),
            Some("container=app&previous=true&sinceTime=2026-11-14T08%3A00%3A05Z&timestamps=true")
        );
        let mut odd = request(LogStart::Tail(10));
        odd.container = "App/../x".to_string();
        assert!(odd.build().is_none());
    }

    #[test]
    fn lines_split_their_timestamp_and_lose_escapes() {
        let line = parse_line(
            b"2026-11-14T08:00:05.123456789Z \x1b[31mERROR\x1b[0m db down\r",
            false,
        );
        assert_eq!(line.text, "ERROR db down");
        assert_eq!(line.at_nanos, Some(1_794_643_205 * SECOND + 123_456_789));
        assert_eq!(line.at_millis(), Some(1_794_643_205_123));
        let plain = parse_line(b"no timestamp here", false);
        assert_eq!(
            (plain.at_nanos, plain.text.as_str()),
            (None, "no timestamp here")
        );
        let empty = parse_line(b"2026-11-14T08:00:05Z", false);
        assert_eq!(empty.text, "");
    }

    #[tokio::test]
    async fn long_lines_are_cut_and_the_rest_skipped() {
        let long = "x".repeat(MAX_LOG_LINE_BYTES + 500);
        let body = format!("2026-11-14T08:00:05Z {long}\n2026-11-14T08:00:06Z next\ntail");
        let chunks: Vec<Result<Bytes, TransportError>> = body
            .as_bytes()
            .chunks(1_000)
            .map(|chunk| Ok(Bytes::copy_from_slice(chunk)))
            .collect();
        let mut reader = LogReader::new(BodyStream::new(futures_util::stream::iter(chunks)));
        let mut lines = Vec::new();
        while let Some(batch) = reader.next_batch().await {
            lines.extend(batch.unwrap_or_default());
        }
        assert_eq!(lines.len(), 3);
        assert!(lines[0].truncated);
        assert!(lines[0].text.len() < MAX_LOG_LINE_BYTES);
        assert_eq!(lines[1].text, "next");
        assert!(!lines[1].truncated);
        assert_eq!(lines[2].text, "tail");
    }

    #[test]
    fn a_resume_drops_the_lines_already_received() {
        let line = |second: i128, text: &str| RawLogLine {
            at_nanos: Some(second * SECOND),
            text: text.to_string(),
            truncated: false,
        };
        let received = [line(4, "a"), line(5, "b"), line(5, "c")];
        let mut point = None;
        for received in &received {
            ResumePoint::advance(&mut point, received);
        }
        let point = point.unwrap_or(ResumePoint {
            at_nanos: 0,
            lines_at_that_time: 0,
        });
        assert_eq!(point.lines_at_that_time, 2);
        // The server sends again from the start of second 4.
        let again = [
            line(4, "a"),
            line(5, "b"),
            line(5, "c"),
            line(5, "d"),
            line(6, "e"),
            line(5, "late"),
        ];
        let mut filter = ResumeFilter::new(point);
        let kept: Vec<&str> = again
            .iter()
            .filter(|line| filter.keep(line))
            .map(|line| line.text.as_str())
            .collect();
        assert_eq!(kept, ["d", "e", "late"]);
    }

    #[test]
    fn bad_requests_tell_waiting_and_previous_apart() {
        let request = request(LogStart::Tail(10));
        let waiting = classify_bad_request(
            b"container \"app\" in pod \"api-0\" is waiting to start: CreateContainerConfigError",
            &request,
        );
        assert!(matches!(
            waiting,
            LogOpen::WaitingToStart { reason: Some(ref reason) } if reason == "CreateContainerConfigError"
        ));
        let previous = classify_bad_request(
            b"previous terminated container \"app\" in pod \"api-0\" not found",
            &request,
        );
        assert!(matches!(
            previous,
            LogOpen::Failed {
                code: Code::LogsNoPreviousContainer,
                ..
            }
        ));
        let other = classify_bad_request(b"something else", &request);
        assert!(matches!(
            other,
            LogOpen::Failed {
                code: Code::ReadFailed,
                ..
            }
        ));
    }
}
