//! The counter of the calls to the deprecated APIs, read in the metrics of the API server.
//!
//! `apiserver_requested_deprecated_apis` has one line for each version of an API somebody
//! called since that API server started. It does not say who: only its audit log does.
//!
//! `/metrics` can weigh tens of megabytes. It is read as a stream, line after line, and only
//! the lines of this counter are kept. The lines of one metric come together in the text
//! format of Prometheus, so the reading stops where they end.

use std::collections::BTreeSet;
use std::time::Duration;

use http::{HeaderValue, header};
use kd_api::upgrade::GapWhy;

use super::read::{why_of, why_of_status};
use super::table::Removal;
use crate::live::ApiTransport;

/// The path of the metrics of the API server.
pub const METRICS: &str = "/metrics";

/// The most bytes read of the metrics.
const MAX_BYTES: usize = 128 * 1024 * 1024;

/// The longest line: one of an unknown metric only has to be skipped.
const MAX_LINE: usize = 1024 * 1024;

/// The longest wait for them.
const DEADLINE: Duration = Duration::from_secs(60);

/// The counter.
const COUNTER: &str = "apiserver_requested_deprecated_apis";

/// The versions of the APIs somebody called.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Calls(BTreeSet<(String, String, String)>);

impl Calls {
    /// Whether somebody called this version.
    pub(super) fn has(&self, removal: &Removal) -> bool {
        self.0.iter().any(|(group, version, resource)| {
            group == removal.group && version == removal.version && resource == removal.plural
        })
    }
}

/// Reads the counter.
pub async fn read_calls(transport: &dyn ApiTransport) -> Result<Calls, GapWhy> {
    tokio::time::timeout(DEADLINE, stream(transport, MAX_BYTES))
        .await
        .unwrap_or(Err(GapWhy::Timeout))
}

async fn stream(transport: &dyn ApiTransport, limit: usize) -> Result<Calls, GapWhy> {
    let request = http::Request::get(METRICS)
        .header(header::ACCEPT, HeaderValue::from_static("text/plain"))
        .body(Vec::new())
        .map_err(|_| GapWhy::Failed)?;
    let mut response = transport.send(request).await.map_err(why_of)?;
    if let Some(why) = why_of_status(response.status()) {
        return Err(why);
    }
    let body = response.body_mut();
    let mut calls = Calls::default();
    let mut inside = false;
    let mut read = 0;
    while let Some(line) = body.next_line(MAX_LINE).await {
        let line = line.map_err(why_of)?;
        read += line.len() + 1;
        if read > limit {
            return Err(GapWhy::TooMuch);
        }
        if is_of_counter(&line) {
            inside = true;
            calls
                .0
                .extend(std::str::from_utf8(&line).ok().and_then(call_of));
        } else if inside {
            // Dropping the response closes its stream: the rest is not sent.
            return Ok(calls);
        }
    }
    // The end of the body: the counter was never set, or it was the last one.
    Ok(calls)
}

/// Whether a line is a sample of the counter, or its `# HELP` or `# TYPE`.
fn is_of_counter(line: &[u8]) -> bool {
    let name = line
        .strip_prefix(b"# HELP ")
        .or_else(|| line.strip_prefix(b"# TYPE "))
        .unwrap_or(line);
    name.strip_prefix(COUNTER.as_bytes())
        .is_some_and(|rest| matches!(rest.first(), None | Some(b'{' | b' ')))
}

/// The group, the version and the resource of a sample that is not zero.
fn call_of(line: &str) -> Option<(String, String, String)> {
    let labels = line.strip_prefix(COUNTER)?.strip_prefix('{')?;
    let (labels, value) = labels.rsplit_once('}')?;
    let value: f64 = value.split_whitespace().next()?.parse().ok()?;
    if value <= 0.0 {
        return None;
    }
    // The names of an API hold no quote, no comma and no backslash.
    let label = |name: &str| {
        labels.split(',').find_map(|label| {
            let value = label.trim().strip_prefix(name)?.strip_prefix("=\"")?;
            Some(value.strip_suffix('"')?.to_string())
        })
    };
    Some((label("group")?, label("version")?, label("resource")?))
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use kd_api::upgrade::Minor;

    use super::*;
    use crate::live::TransportError;
    use crate::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
    use crate::upgrade::table::leaving;

    const FLOW: &str = r#"# HELP apiserver_requested_deprecated_apis [STABLE] Gauge of deprecated APIs that have been requested, broken out by API group, version, resource, subresource, and removed_release.
# TYPE apiserver_requested_deprecated_apis gauge
apiserver_requested_deprecated_apis{group="flowcontrol.apiserver.k8s.io",removed_release="1.32",resource="flowschemas",subresource="",version="v1beta3"} 1
apiserver_requested_deprecated_apis{group="",removed_release="",resource="componentstatuses",subresource="",version="v1"} 1
"#;

    fn server(answer: FakeResponse) -> FakeApiServer {
        let server = FakeApiServer::new();
        server.always(RouteMatch::get(METRICS), answer);
        server
    }

    fn text(body: impl Into<bytes::Bytes>) -> FakeResponse {
        FakeResponse::status(200)
            .content_type("text/plain; version=0.0.4")
            .chunk(body)
    }

    /// The kinds of 1.32 that were called.
    fn called(calls: &Calls) -> Vec<&'static str> {
        leaving(Minor(31), Minor(32))
            .filter(|removal| calls.has(removal))
            .map(|removal| removal.kind)
            .collect()
    }

    #[tokio::test(start_paused = true)]
    async fn the_lines_of_the_counter_and_nothing_after_them() {
        // The body never ends: the reading stops by itself where the counter does.
        let server = server(
            text(format!(
                "# TYPE apiserver_request_total counter\n\
                 apiserver_request_total{{resource=\"flowschemas\"}} 12\n{FLOW}"
            ))
            .chunk("apiserver_response_sizes_sum 4\n")
            .then_hang(),
        );
        let calls = read_calls(&server).await.expect("read");
        assert_eq!(called(&calls), ["FlowSchema"]);
        assert_eq!(calls.0.len(), 2);
        assert_eq!(server.requests().len(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_line_cut_between_two_chunks_is_one_line() {
        let (first, second) = FLOW.split_at(420);
        let server = server(text(first.to_string()).chunk(second.to_string()));
        assert_eq!(
            called(&read_calls(&server).await.expect("read")),
            ["FlowSchema"]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn without_the_counter_nobody_called() {
        let server = server(text("go_goroutines 4\n"));
        assert_eq!(read_calls(&server).await, Ok(Calls::default()));
    }

    #[tokio::test(start_paused = true)]
    async fn what_stops_the_reading_is_never_an_empty_counter() {
        for (answer, why) in [
            (
                FakeResponse::kube_status(403, "Forbidden", "no"),
                GapWhy::Forbidden,
            ),
            (
                FakeResponse::kube_status(500, "InternalError", "no"),
                GapWhy::Failed,
            ),
            (FakeResponse::hang(), GapWhy::Timeout),
            (text("go_goroutines 4\n").then_hang(), GapWhy::Timeout),
            (
                text("go_goroutines 4\n").then_fail(TransportError::BodyInterrupted),
                GapWhy::Unreachable,
            ),
            (
                FakeResponse::fail(TransportError::ConnectionLost {
                    server: "https://k8s".to_string(),
                    reason: "reset".to_string(),
                }),
                GapWhy::Unreachable,
            ),
        ] {
            assert_eq!(read_calls(&server(answer)).await, Err(why));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn too_many_metrics_stop_at_the_limit() {
        let mut lines = String::new();
        for index in 0..200 {
            writeln!(lines, "apiserver_request_total{{code=\"{index}\"}} 1").expect("a string");
        }
        let server = server(text(lines + FLOW));
        assert_eq!(stream(&server, 2_000).await, Err(GapWhy::TooMuch));
        assert!(stream(&server, MAX_BYTES).await.is_ok());
    }

    #[test]
    fn one_sample() {
        for line in [
            "apiserver_requested_deprecated_apis",
            "apiserver_requested_deprecated_apis{} 1",
            r#"apiserver_requested_deprecated_apis{group="a",version="v1",resource="b"} 0"#,
            r#"apiserver_requested_deprecated_apis{group="a",version="v1",resource="b"} x"#,
            r#"apiserver_requested_deprecated_apis_total{group="a",version="v1",resource="b"} 1"#,
        ] {
            assert_eq!(call_of(line), None, "{line}");
        }
        assert!(!is_of_counter(
            b"apiserver_requested_deprecated_apis_total 1"
        ));
    }
}
