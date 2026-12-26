//! The CPU and memory of the past, read from the Prometheus of the cluster (rules M6 to M10
//! of `docs/behaviour.md`), and the Services that look like one ([`find_prometheus`]).
//!
//! # Rules
//!
//! - **Through the API server only**: `GET /api/v1/namespaces/<ns>/services/<service>:<port>
//!   /proxy[/<prefix>]/api/v1/query_range`, over the transport of the session. No other host
//!   and no other credential: the API server takes the ones of the context off before it
//!   passes the request on.
//! - **Two requests for a period** ([`read_history`]): one for the CPU, one for the memory,
//!   on the cAdvisor metrics every stack keeps (`container_cpu_usage_seconds_total`,
//!   `container_memory_working_set_bytes`). They go together, and one that fails stops the
//!   other.
//! - **The volumes** ([`read_volumes`], M19 to M25) are one request more, for every claim of the
//!   namespaces shown, on what the kubelet measures (`kubelet_volume_stats_*`). In how long one
//!   is full is worked out from its answer ([`forecast()`]). Those nearly full have a light one of
//!   their own, for the issue list ([`read_full_volumes`], I3).
//! - **Bounded**: an answer is read up to [`MAX_ANSWER_BYTES`] within [`READ_DEADLINE`]. The
//!   Prometheus is told to give up a little before.
//! - **No retry** here: the host decides when to ask again.
//! - **A 403 of the API server** (`usage_history.forbidden`, a `Status`) is not one of what
//!   answers behind the Service (`usage_history.refused`).

mod answer;
mod find;
mod forecast;
mod query;
#[cfg(test)]
mod tests;
mod volumes;

use std::time::Duration;

use bytes::Bytes;
use http::{HeaderValue, StatusCode, header};
use kd_api::codes::{CodeFamily, param};
use kd_api::overview::OverviewRange;
use kd_api::usage_history::{PrometheusTarget, UsageHistory};
use kd_api::{Code, Params, UnixMillis};
use serde::Deserialize;

pub use self::find::find_prometheus;
pub use self::forecast::{HOUR_MS, forecast};
pub use self::query::{Grid, Subject, cpu_query, memory_query};
pub use self::volumes::{
    ClaimFacts, MAX_VOLUMES_BYTES, MeasuredVolume, MountedClaims, Volumes, VolumesSeen,
    read_full_volumes, read_volumes,
};

pub(crate) use self::answer::reason;
pub(crate) use self::query::{CONTAINERS, INVENTED, literal, string};

use self::answer::{Answer, Curve};
use crate::live::{ApiRequest, ApiTransport, HasCode, TransportError, params_of};
use crate::overview::probe::percent_encode;

/// The most bytes of an answer: a week is 169 points of about 30 bytes.
pub const MAX_ANSWER_BYTES: usize = 1024 * 1024;

/// The longest wait for a whole answer.
pub const READ_DEADLINE: Duration = Duration::from_secs(20);

/// How long the Prometheus may take.
const QUERY_TIMEOUT: &str = "15s";

/// Why the past, or the Services, cannot be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unreadable {
    /// `usage_history.*`, or the code of a connection that failed.
    pub code: Code,
    /// Its parameters. The host adds the `kubectl auth can-i` command of a 403.
    pub params: Params,
}

impl Unreadable {
    pub(crate) fn of(target: &PrometheusTarget, code: Code) -> Self {
        // The codes of a connection are about the API server, not about the Service.
        let named = code.family() == CodeFamily::UsageHistory;
        Unreadable {
            code,
            params: params_of([(param::NAME, named.then(|| target.to_string()))]),
        }
    }
}

/// Reads what `subject` used over `range`, which ends `now`, from the Prometheus `target`.
pub async fn read_history(
    transport: &dyn ApiTransport,
    target: &PrometheusTarget,
    subject: &Subject,
    range: OverviewRange,
    now: UnixMillis,
) -> Result<UsageHistory, Unreadable> {
    let grid = Grid::over(range, now);
    if let Subject::Claim { namespace, name } = subject {
        let used = volumes::used_query(namespace, name);
        let (used, _) = curve(transport, target, &used, grid).await?;
        return Ok(UsageHistory {
            volume: answer::volume_points(&used),
            step: grid.step,
            ..UsageHistory::default()
        });
    }
    let cpu = cpu_query(subject, range);
    let memory = memory_query(subject, range);
    let ((cpu, whole_cpu), (memory, whole_memory)) = tokio::try_join!(
        curve(transport, target, &cpu, grid),
        curve(transport, target, &memory, grid),
    )?;
    let points = answer::merge(&cpu, &memory);
    let whole = (whole_cpu || cpu.is_empty()) && (whole_memory || memory.is_empty());
    Ok(UsageHistory {
        containers_only: matches!(subject, Subject::Node { .. }) && !points.is_empty() && !whole,
        points,
        step: grid.step,
        volume: Vec::new(),
    })
}

/// One curve, and whether it is the one of a whole Node.
async fn curve(
    transport: &dyn ApiTransport,
    target: &PrometheusTarget,
    query: &str,
    grid: Grid,
) -> Result<(Curve, bool), Unreadable> {
    let failed = |code: Code| Unreadable::of(target, code);
    let request =
        range_request(target, query, grid).ok_or_else(|| failed(Code::UsageHistoryNotFound))?;
    let (status, body) = send(transport, request, MAX_ANSWER_BYTES, READ_DEADLINE, failed).await?;
    let answer = answer::read(&body);
    match (status, answer) {
        (status, Answer::Curve { curve, whole_node }) if status.is_success() => {
            Ok((curve, whole_node))
        }
        (status, Answer::SeveralClusters) if status.is_success() => {
            Err(failed(Code::UsageHistorySeveralClusters))
        }
        (_, Answer::Error(reason)) => {
            let mut refused = failed(Code::UsageHistoryQueryFailed);
            if !reason.is_empty() {
                refused.params.insert(param::MESSAGE.to_string(), reason);
            }
            Err(refused)
        }
        (status, _) => Err(failed(code_of(status, is_status(&body)))),
    }
}

/// What a failed answer means. `from_server`: the API server wrote it, not what answers
/// behind the Service.
pub(crate) fn code_of(status: StatusCode, from_server: bool) -> Code {
    match status {
        StatusCode::FORBIDDEN if from_server => Code::UsageHistoryForbidden,
        StatusCode::UNAUTHORIZED if from_server => Code::AuthUnauthorized,
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Code::UsageHistoryRefused,
        StatusCode::NOT_FOUND if from_server => Code::UsageHistoryNotFound,
        StatusCode::TOO_MANY_REQUESTS => Code::WatchThrottled,
        // The API server says a Pod it cannot reach with a 502, a 503 or a 504, in a `Status`
        // or not.
        StatusCode::BAD_GATEWAY | StatusCode::SERVICE_UNAVAILABLE | StatusCode::GATEWAY_TIMEOUT => {
            Code::UsageHistoryUnreachable
        }
        _ => Code::UsageHistoryNotPrometheus,
    }
}

/// Whether `body` is the `Status` of an API server.
pub(crate) fn is_status(body: &[u8]) -> bool {
    #[derive(Deserialize)]
    struct Kind {
        kind: String,
    }
    serde_json::from_slice::<Kind>(body).is_ok_and(|object| object.kind == "Status")
}

/// The request for one curve. `None` when the Service cannot be in a path.
fn range_request(target: &PrometheusTarget, query: &str, grid: Grid) -> Option<ApiRequest> {
    let root = proxy_path(target)?;
    get(
        &format!(
            "{root}/api/v1/query_range?query={}&start={}&end={}&step={}&timeout={QUERY_TIMEOUT}",
            percent_encode(query),
            grid.start.div_euclid(1_000),
            grid.end.div_euclid(1_000),
            grid.step / 1_000,
        ),
        "application/json",
    )
}

/// The request for the numbers of one instant. `None` when the Service cannot be in a path.
pub(crate) fn instant_request(
    target: &PrometheusTarget,
    query: &str,
    at: UnixMillis,
) -> Option<ApiRequest> {
    let root = proxy_path(target)?;
    get(
        &format!(
            "{root}/api/v1/query?query={}&time={}&timeout={QUERY_TIMEOUT}",
            percent_encode(query),
            at.div_euclid(1_000),
        ),
        "application/json",
    )
}

/// The path of the Prometheus behind the API server.
fn proxy_path(target: &PrometheusTarget) -> Option<String> {
    if !target.is_valid() {
        return None;
    }
    let prefix = match target.path.as_str() {
        "" => String::new(),
        path => format!("/{path}"),
    };
    Some(format!(
        "/api/v1/namespaces/{}/services/{}:{}/proxy{prefix}",
        target.namespace, target.service, target.port,
    ))
}

fn get(path: &str, accept: &'static str) -> Option<ApiRequest> {
    let mut request = http::Request::get(path).body(Vec::new()).ok()?;
    request
        .headers_mut()
        .insert(header::ACCEPT, HeaderValue::from_static(accept));
    Some(request)
}

/// Sends `request` once and reads its answer, whatever its status, up to `limit` bytes and
/// within `deadline`. `failed` names what was asked.
pub(crate) async fn send(
    transport: &dyn ApiTransport,
    request: ApiRequest,
    limit: usize,
    deadline: Duration,
    failed: impl Fn(Code) -> Unreadable,
) -> Result<(StatusCode, Bytes), Unreadable> {
    let read = async {
        let below = |error: TransportError| match error {
            TransportError::Timeout { .. }
            | TransportError::BodyInterrupted
            | TransportError::Cancelled => failed(Code::UsageHistoryTimeout),
            TransportError::BodyTooLarge { .. } => failed(Code::UsageHistoryTooLarge),
            error => {
                let mut below = failed(error.code());
                below.params.extend(error.params());
                below
            }
        };
        let response = transport.send(request).await.map_err(below)?;
        let status = response.status();
        let body = response
            .into_body()
            .collect_limited(limit)
            .await
            .map_err(below)?;
        Ok((status, body))
    };
    match tokio::time::timeout(deadline, read).await {
        Ok(answer) => answer,
        Err(_) => Err(failed(Code::UsageHistoryTimeout)),
    }
}
