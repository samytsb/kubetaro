//! Proofs of life, resumes and failures of a running watch: heartbeats on resume,
//! bookmarks, 410 relist, the client deadline on a half-open connection, 429 with
//! `Retry-After`, 403, and cut connections.

mod watch_support;

use std::time::Duration;

use kd_api::{Code, Kind};
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use kd_core::live::{ResourceSpec, TransportError, WatchEvent};
use kd_core::model::DeltaOp;
use kd_core::watch::{CLIENT_DEADLINE_MARGIN, WATCH_TIMEOUT_SECONDS, WatchConfig};
use tokio::time::Instant;
use watch_support::{
    NAMESPACE, PODS, bookmark, failure, label, labels, list_body, next, paginated, pod, start,
    status,
};

/// The client deadline of a watch request with the default configuration.
fn client_deadline() -> Duration {
    Duration::from_secs(u64::from(WATCH_TIMEOUT_SECONDS)) + CLIENT_DEADLINE_MARGIN
}

/// A server whose first LIST answers an empty Pod list at `resource_version`.
fn listed_at(resource_version: &str) -> FakeApiServer {
    let server = FakeApiServer::new();
    server.on(
        RouteMatch::get(PODS).query("limit", "500"),
        FakeResponse::json(200, &list_body("PodList", resource_version, "", &[])),
    );
    server
}

#[tokio::test(start_paused = true)]
async fn a_quiet_healthy_watch_proves_it_is_alive_past_three_minutes() {
    let server = listed_at("10");
    // Nothing happens on the cluster: each watch ends after its timeoutSeconds.
    server.always(
        RouteMatch::get(PODS)
            .query("watch", "true")
            .query("resourceVersion", "10"),
        FakeResponse::watch().chunk_after(Duration::from_secs(120), ""),
    );
    let mut events = start(&server, ResourceSpec::pods(), paginated());
    assert_eq!(labels(&mut events, 2).await, ["InitStarted", "InitDone"]);

    let mut last_proof = Instant::now();
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(7 * 60) {
        let event = next(&mut events).await;
        assert_eq!(label(&event), "Heartbeat");
        // The engine marks a scope "possibly stale" after 3 minutes without a proof.
        assert!(last_proof.elapsed() < Duration::from_secs(180));
        last_proof = Instant::now();
    }
    let watches = server
        .requests_to(PODS)
        .into_iter()
        .filter(|request| request.query_value("watch").is_some())
        .count();
    assert!(watches >= 4, "{watches} watch requests");
    assert!(server.unmatched().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_bookmark_is_a_proof_of_life_and_moves_the_resume_point() {
    let server = listed_at("10");
    server.on(
        RouteMatch::get(PODS)
            .query("watch", "true")
            .query("resourceVersion", "10"),
        FakeResponse::watch().event_after(
            Duration::from_secs(60),
            "BOOKMARK",
            &bookmark("Pod", "30", false),
        ),
    );
    server.on(
        RouteMatch::get(PODS)
            .query("watch", "true")
            .query("resourceVersion", "30"),
        FakeResponse::watch().then_hang(),
    );
    let mut events = start(&server, ResourceSpec::pods(), paginated());
    assert_eq!(
        labels(&mut events, 4).await,
        ["InitStarted", "InitDone", "Bookmark", "Heartbeat"]
    );
    assert_eq!(
        WatchEvent::Bookmark
            .into_delta(1, 0, Kind::Pod, Some(NAMESPACE.to_string()))
            .op,
        DeltaOp::Heartbeat
    );
    assert!(server.unmatched().is_empty(), "{:?}", server.unmatched());
}

#[tokio::test(start_paused = true)]
async fn gone_relists_whether_at_watch_start_or_in_the_stream() {
    let server = FakeApiServer::new();
    server.on(
        RouteMatch::get(PODS).query("limit", "500"),
        FakeResponse::json(200, &list_body("PodList", "10", "", &[pod("a", "9")])),
    );
    server.on(
        RouteMatch::get(PODS).query("limit", "500"),
        FakeResponse::json(200, &list_body("PodList", "50", "", &[pod("a", "49")])),
    );
    server.on(
        RouteMatch::get(PODS).query("limit", "500"),
        FakeResponse::json(200, &list_body("PodList", "90", "", &[pod("a", "89")])),
    );
    // The first watch start is too old; the second gets an ERROR event in the stream.
    server.on(
        RouteMatch::get(PODS)
            .query("watch", "true")
            .query("resourceVersion", "10"),
        FakeResponse::kube_status(410, "Expired", "too old resource version"),
    );
    server.on(
        RouteMatch::get(PODS)
            .query("watch", "true")
            .query("resourceVersion", "50"),
        FakeResponse::watch().event("ERROR", &status(410, "Expired")),
    );
    server.on(
        RouteMatch::get(PODS)
            .query("watch", "true")
            .query("resourceVersion", "90"),
        FakeResponse::watch().then_hang(),
    );
    let mut events = start(&server, ResourceSpec::pods(), paginated());
    let mut seen = labels(&mut events, 3).await;
    let relist = next(&mut events).await;
    assert_eq!(
        failure(&relist).code,
        Code::WatchRelist,
        "{}",
        label(&relist)
    );
    assert_eq!(failure(&relist).http_status, Some(410));
    assert_eq!(
        failure(&relist).retry_in,
        Some(Duration::ZERO),
        "first relist is immediate"
    );
    seen.push(label(&relist));
    seen.extend(labels(&mut events, 4).await);
    assert_eq!(
        seen,
        [
            "InitStarted",
            "InitApplied(a)",
            "InitDone",
            "Error(watch.relist)",
            "InitStarted",
            "InitApplied(a)",
            "InitDone",
            "Error(watch.relist)",
        ]
    );
    assert_eq!(
        labels(&mut events, 3).await,
        ["InitStarted", "InitApplied(a)", "InitDone"]
    );
    assert!(server.unmatched().is_empty(), "{:?}", server.unmatched());
}

#[tokio::test(start_paused = true)]
async fn a_half_open_watch_hits_the_client_deadline_then_resumes() {
    let server = listed_at("10");
    let watch_route = RouteMatch::get(PODS)
        .query("watch", "true")
        .query("resourceVersion", "10");
    // Headers, then nothing ever (the server stopped answering behind a proxy).
    server.on(watch_route.clone(), FakeResponse::watch().then_hang());
    // No response headers at all.
    server.on(watch_route.clone(), FakeResponse::hang());
    server.on(watch_route, FakeResponse::watch().then_hang());
    let mut events = start(&server, ResourceSpec::pods(), paginated());
    assert_eq!(labels(&mut events, 2).await, ["InitStarted", "InitDone"]);

    let watch_started = Instant::now();
    let timed_out = next(&mut events).await;
    assert_eq!(watch_started.elapsed(), client_deadline());
    let stale = failure(&timed_out);
    assert_eq!(stale.code, Code::WatchUnreachable);
    assert_eq!(stale.http_status, None);
    assert!(!stale.permanent);
    // The engine turns it into a watch error: the scope becomes "possibly stale".
    let delta = timed_out
        .clone()
        .into_delta(1, 0, Kind::Pod, Some(NAMESPACE.to_string()));
    assert_eq!(delta.op, DeltaOp::WatchError);
    assert_eq!(delta.error, Some(Code::WatchUnreachable));

    let retry_started = Instant::now();
    let no_headers = next(&mut events).await;
    assert_eq!(failure(&no_headers).code, Code::WatchUnreachable);
    assert!(retry_started.elapsed() >= client_deadline());

    // The third attempt answers: a successful resume is a proof of life.
    assert_eq!(labels(&mut events, 1).await, ["Heartbeat"]);
    assert!(server.unmatched().is_empty(), "{:?}", server.unmatched());
}

#[tokio::test(start_paused = true)]
async fn throttling_waits_at_least_retry_after() {
    let server = FakeApiServer::new();
    server.on(
        RouteMatch::get(PODS).query("limit", "500"),
        FakeResponse::kube_status(429, "TooManyRequests", "slow down").retry_after_seconds(7),
    );
    server.on(
        RouteMatch::get(PODS).query("limit", "500"),
        FakeResponse::json(200, &list_body("PodList", "10", "", &[])),
    );
    server.always(
        RouteMatch::get(PODS).query("watch", "true"),
        FakeResponse::watch().then_hang(),
    );
    let started = Instant::now();
    let mut events = start(&server, ResourceSpec::pods(), paginated());
    let throttled = next(&mut events).await;
    let throttled = failure(&throttled);
    assert_eq!(throttled.code, Code::WatchThrottled);
    assert_eq!(throttled.http_status, Some(429));
    assert!(
        throttled
            .retry_in
            .is_some_and(|delay| delay >= Duration::from_secs(7))
    );
    assert_eq!(labels(&mut events, 1).await, ["InitStarted"]);
    assert!(started.elapsed() >= Duration::from_secs(7));
}

#[tokio::test(start_paused = true)]
async fn an_absurd_retry_after_is_clamped_to_five_minutes() {
    let ceiling = Duration::from_secs(300);
    let server = FakeApiServer::new();
    server.on(
        RouteMatch::get(PODS).query("limit", "500"),
        FakeResponse::kube_status(429, "TooManyRequests", "slow down")
            .retry_after_seconds(u64::MAX),
    );
    server.on(
        RouteMatch::get(PODS).query("limit", "500"),
        FakeResponse::json(200, &list_body("PodList", "10", "", &[])),
    );
    server.always(
        RouteMatch::get(PODS).query("watch", "true"),
        FakeResponse::watch().then_hang(),
    );
    let started = Instant::now();
    let mut events = start(&server, ResourceSpec::pods(), paginated());
    let throttled = next(&mut events).await;
    let throttled = failure(&throttled);
    assert_eq!(throttled.code, Code::WatchThrottled);
    let retry_in = throttled.retry_in.expect("a retry delay");
    assert!(retry_in <= ceiling, "{retry_in:?}");
    // The watch comes back within the ceiling, not in decades.
    assert_eq!(labels(&mut events, 1).await, ["InitStarted"]);
    assert!(started.elapsed() <= ceiling + Duration::from_secs(1));
}

#[tokio::test(start_paused = true)]
async fn forbidden_is_reported_and_retried_slowly() {
    let server = FakeApiServer::new();
    server.on(
        RouteMatch::get(PODS).query("limit", "500"),
        FakeResponse::kube_status(403, "Forbidden", "pods is forbidden"),
    );
    server.on(
        RouteMatch::get(PODS).query("limit", "500"),
        FakeResponse::json(200, &list_body("PodList", "10", "", &[])),
    );
    server.always(
        RouteMatch::get(PODS).query("watch", "true"),
        FakeResponse::watch().then_hang(),
    );
    let started = Instant::now();
    let mut events = start(&server, ResourceSpec::pods(), paginated());
    let forbidden = next(&mut events).await;
    let forbidden = failure(&forbidden);
    assert_eq!(forbidden.code, Code::RbacForbidden);
    assert_eq!(forbidden.http_status, Some(403));
    assert!(!forbidden.permanent);
    assert!(
        forbidden
            .retry_in
            .is_some_and(|delay| delay >= Duration::from_secs(30))
    );
    // No InitStarted before a list answered.
    assert_eq!(labels(&mut events, 2).await, ["InitStarted", "InitDone"]);
    assert!(started.elapsed() >= Duration::from_secs(30));
}

#[tokio::test(start_paused = true)]
async fn a_cut_connection_is_reported_then_resumed_from_the_last_version() {
    let server = listed_at("10");
    server.on(
        RouteMatch::get(PODS)
            .query("watch", "true")
            .query("resourceVersion", "10"),
        FakeResponse::watch()
            .event("ADDED", &pod("a", "11"))
            .then_fail(TransportError::BodyInterrupted),
    );
    server.on(
        RouteMatch::get(PODS)
            .query("watch", "true")
            .query("resourceVersion", "11"),
        FakeResponse::watch().then_hang(),
    );
    let mut events = start(&server, ResourceSpec::pods(), paginated());
    assert_eq!(
        labels(&mut events, 5).await,
        [
            "InitStarted",
            "InitDone",
            "Added(a)",
            "Error(watch.error)",
            "Heartbeat"
        ]
    );
    assert!(server.unmatched().is_empty(), "{:?}", server.unmatched());
}

#[tokio::test(start_paused = true)]
async fn transport_failures_keep_their_code_and_back_off() {
    let server = FakeApiServer::new();
    server.on(
        RouteMatch::get(PODS).query("limit", "500"),
        FakeResponse::fail(TransportError::Unreachable {
            server: "https://k8s.test:6443".to_string(),
            reason: "connection refused".to_string(),
        }),
    );
    server.on(
        RouteMatch::get(PODS).query("limit", "500"),
        FakeResponse::json(200, &list_body("PodList", "10", "", &[])),
    );
    server.always(
        RouteMatch::get(PODS).query("watch", "true"),
        FakeResponse::watch().then_hang(),
    );
    let mut events = start(&server, ResourceSpec::pods(), paginated());
    let unreachable = next(&mut events).await;
    let unreachable = failure(&unreachable);
    assert_eq!(unreachable.code, Code::WatchUnreachable);
    assert!(unreachable.retry_in.is_some_and(|delay| {
        delay >= Duration::from_millis(400) && delay <= Duration::from_millis(800)
    }));
    assert_eq!(labels(&mut events, 2).await, ["InitStarted", "InitDone"]);
}

#[tokio::test(start_paused = true)]
async fn an_oversized_line_is_an_error_not_an_allocation() {
    let server = listed_at("10");
    server.on(
        RouteMatch::get(PODS)
            .query("watch", "true")
            .query("resourceVersion", "10"),
        FakeResponse::watch().event("ADDED", &pod(&"a".repeat(300), "11")),
    );
    // The resume starts from the same version (the long line was not applied).
    server.always(
        RouteMatch::get(PODS)
            .query("watch", "true")
            .query("resourceVersion", "10"),
        FakeResponse::watch().then_hang(),
    );
    let config = WatchConfig {
        max_line_bytes: 256,
        ..paginated()
    };
    let mut events = start(&server, ResourceSpec::pods(), config);
    assert_eq!(
        labels(&mut events, 4).await,
        ["InitStarted", "InitDone", "Error(watch.error)", "Heartbeat"]
    );
}
