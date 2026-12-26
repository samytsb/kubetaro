//! Proofs of life, resumes and failures of a running watch: heartbeats on resume,
//! bookmarks, 410 relist (at once after failed reconnections), the client deadline on a half-open connection, 429 with
//! `Retry-After`, 403 (a refusal lists again, but a refused watch after a list resumes
//! until accepted, even after another failure; a few fast tries after a connection loss on a watch that was
//! accepted, the slow pace otherwise), and cut connections.

mod watch_support;

use std::sync::Arc;
use std::time::Duration;

use kd_api::{Code, Kind};
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use kd_core::live::{ResourceSpec, TransportError, WatchEvent};
use kd_core::model::DeltaOp;
use kd_core::watch::{
    CLIENT_DEADLINE_MARGIN, ListScheduler, MAX_CONCURRENT_LISTS, StreamingList,
    WATCH_TIMEOUT_SECONDS, WatchConfig,
};
use tokio::time::Instant;
use watch_support::{
    NAMESPACE, PODS, bookmark, failure, label, labels, list_body, next, paginated, pod, start,
    start_with, status,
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

/// The requests to [`PODS`] after the first `skip`, as `list` or `watch`.
fn request_kinds(server: &FakeApiServer, skip: usize) -> Vec<&'static str> {
    server
        .requests_to(PODS)
        .iter()
        .skip(skip)
        .map(|request| {
            if request.query_value("watch").is_some() {
                "watch"
            } else {
                "list"
            }
        })
        .collect()
}

#[tokio::test(start_paused = true)]
async fn a_restarted_server_that_forgot_the_version_is_listed_at_once() {
    // The API server restarted: the reconnections failed for a while, then the old
    // version is gone. The relist does not wait for the backoff of the reconnections.
    let server = listed_at("10");
    server.on(
        RouteMatch::get(PODS).query("watch", "true"),
        FakeResponse::watch().then_fail(TransportError::BodyInterrupted),
    );
    for _ in 0..4 {
        server.on(
            RouteMatch::get(PODS).query("watch", "true"),
            FakeResponse::fail(TransportError::Unreachable {
                server: "https://k8s.test:6443".to_string(),
                reason: "connection refused".to_string(),
            }),
        );
    }
    server.on(
        RouteMatch::get(PODS).query("watch", "true"),
        FakeResponse::kube_status(410, "Expired", "too old resource version"),
    );
    server.on(
        RouteMatch::get(PODS).query("limit", "500"),
        FakeResponse::json(200, &list_body("PodList", "20", "", &[pod("a", "20")])),
    );
    server.always(
        RouteMatch::get(PODS).query("watch", "true"),
        FakeResponse::watch().then_hang(),
    );
    let mut events = start(&server, ResourceSpec::pods(), paginated());
    assert_eq!(
        labels(&mut events, 7).await,
        [
            "InitStarted",
            "InitDone",
            "Error(watch.error)",
            "Error(watch.unreachable)",
            "Error(watch.unreachable)",
            "Error(watch.unreachable)",
            "Error(watch.unreachable)",
        ]
    );
    let gone = next(&mut events).await;
    assert_eq!(failure(&gone).code, Code::WatchRelist);
    assert_eq!(failure(&gone).retry_in, Some(Duration::ZERO));
    assert_eq!(
        labels(&mut events, 3).await,
        ["InitStarted", "InitApplied(a)", "InitDone"]
    );
}

#[tokio::test(start_paused = true)]
async fn a_refused_resume_lists_again_at_the_slow_pace() {
    // The rights were taken away during the session: the resume is refused. Its scope
    // shows the refusal, and only a complete list makes it live again, never a resume.
    let server = listed_at("10");
    let resume = RouteMatch::get(PODS)
        .query("watch", "true")
        .query("resourceVersion", "10");
    // The first watch is accepted, then the server closes it.
    server.on(resume.clone(), FakeResponse::watch());
    server.on(
        resume,
        FakeResponse::kube_status(403, "Forbidden", "pods is forbidden"),
    );
    server.on(
        RouteMatch::get(PODS).query("limit", "500"),
        FakeResponse::json(200, &list_body("PodList", "20", "", &[pod("a", "20")])),
    );
    server.always(
        RouteMatch::get(PODS).query("watch", "true"),
        FakeResponse::watch().then_hang(),
    );
    let mut events = start(&server, ResourceSpec::pods(), paginated());
    assert_eq!(labels(&mut events, 2).await, ["InitStarted", "InitDone"]);
    let refused = next(&mut events).await;
    let refused = failure(&refused);
    assert_eq!(refused.code, Code::RbacForbidden);
    // No connection loss came first: the slow pace at once.
    assert!(
        refused
            .retry_in
            .is_some_and(|delay| delay >= Duration::from_secs(30)),
        "{refused:?}"
    );
    assert_eq!(
        labels(&mut events, 3).await,
        ["InitStarted", "InitApplied(a)", "InitDone"]
    );
    assert_eq!(
        request_kinds(&server, 0)[..4],
        ["list", "watch", "watch", "list"]
    );
    assert!(server.unmatched().is_empty(), "{:?}", server.unmatched());
}

#[tokio::test(start_paused = true)]
async fn a_watch_refused_after_its_list_resumes_until_accepted_then_lists_again() {
    // A user who may list Pods but not watch them: the list is not sent again at each
    // retry (no full list every 30 to 60 s), the retries resume from it at the slow
    // pace, and once watching is allowed the watch lists again (its scope comes back
    // live with a list).
    let server = listed_at("10");
    let resume = RouteMatch::get(PODS)
        .query("watch", "true")
        .query("resourceVersion", "10");
    let refused = || FakeResponse::kube_status(403, "Forbidden", "pods is forbidden");
    for _ in 0..3 {
        server.on(resume.clone(), refused());
    }
    // Allowed now: this resume is accepted, and the list that follows is at 20.
    server.on(resume, FakeResponse::watch().then_hang());
    server.on(
        RouteMatch::get(PODS).query("limit", "500"),
        FakeResponse::json(200, &list_body("PodList", "20", "", &[pod("a", "20")])),
    );
    server.always(
        RouteMatch::get(PODS).query("watch", "true"),
        FakeResponse::watch().then_hang(),
    );
    let mut events = start(&server, ResourceSpec::pods(), paginated());
    assert_eq!(labels(&mut events, 2).await, ["InitStarted", "InitDone"]);
    for _ in 0..3 {
        let event = next(&mut events).await;
        let refused = failure(&event);
        assert_eq!(refused.code, Code::RbacForbidden);
        assert!(
            refused
                .retry_in
                .is_some_and(|delay| delay >= Duration::from_secs(30)),
            "{refused:?}"
        );
    }
    assert_eq!(
        labels(&mut events, 3).await,
        ["InitStarted", "InitApplied(a)", "InitDone"]
    );
    assert_eq!(
        request_kinds(&server, 0)[..6],
        ["list", "watch", "watch", "watch", "watch", "list"]
    );
    assert!(server.unmatched().is_empty(), "{:?}", server.unmatched());
}

/// The configuration of the app: a streaming list is tried first.
fn streaming() -> WatchConfig {
    WatchConfig {
        streaming_list: StreamingList::Auto,
        ..paginated()
    }
}

#[tokio::test(start_paused = true)]
async fn a_user_who_may_list_but_not_watch_gets_its_list_when_streaming_lists_are_tried() {
    // A streaming list is a watch request: its refusal says nothing of the right to list.
    let server = FakeApiServer::new();
    server.always(
        RouteMatch::get(PODS).query("limit", "500"),
        FakeResponse::json(200, &list_body("PodList", "10", "", &[pod("a", "9")])),
    );
    server.always(
        RouteMatch::get(PODS).query("watch", "true"),
        FakeResponse::kube_status(403, "Forbidden", "pods is forbidden"),
    );
    let scheduler = Arc::new(ListScheduler::new(MAX_CONCURRENT_LISTS));
    let mut events = start_with(
        &server,
        ResourceSpec::pods(),
        streaming(),
        Arc::clone(&scheduler),
    );
    assert_eq!(
        labels(&mut events, 3).await,
        ["InitStarted", "InitApplied(a)", "InitDone"]
    );
    // The retries resume from that list, at the slow pace.
    for _ in 0..2 {
        let event = next(&mut events).await;
        let refused = failure(&event);
        assert_eq!(refused.code, Code::RbacForbidden);
        assert!(
            refused
                .retry_in
                .is_some_and(|delay| delay >= Duration::from_secs(30)),
            "{refused:?}"
        );
    }
    assert_eq!(
        request_kinds(&server, 0),
        ["watch", "list", "watch", "watch"]
    );
    // The server knows streaming lists: the other watches of the context still try them.
    let mut other = start_with(&server, ResourceSpec::pods(), streaming(), scheduler);
    assert_eq!(labels(&mut other, 1).await, ["InitStarted"]);
    assert_eq!(request_kinds(&server, 4), ["watch", "list"]);
}

#[tokio::test(start_paused = true)]
async fn a_user_who_may_neither_watch_nor_list_is_refused_at_the_slow_pace() {
    let server = FakeApiServer::new();
    server.always(
        RouteMatch::get(PODS),
        FakeResponse::kube_status(403, "Forbidden", "pods is forbidden"),
    );
    let mut events = start(&server, ResourceSpec::pods(), streaming());
    for _ in 0..2 {
        let event = next(&mut events).await;
        let refused = failure(&event);
        assert_eq!(refused.code, Code::RbacForbidden);
        assert!(
            refused
                .retry_in
                .is_some_and(|delay| delay >= Duration::from_secs(30)),
            "{refused:?}"
        );
    }
    assert_eq!(
        request_kinds(&server, 0),
        ["watch", "list", "watch", "list"]
    );
}

#[tokio::test(start_paused = true)]
async fn a_watch_refused_after_another_failure_still_resumes_from_its_list() {
    // The same user on a busy server: the first watch request after the list is
    // throttled (429), the next ones are refused. No watch request was accepted from
    // that list, so the refusal is of the watch, not of the list: the retries resume
    // from it (no second list), and the first one accepted lists again.
    let server = listed_at("10");
    let resume = RouteMatch::get(PODS)
        .query("watch", "true")
        .query("resourceVersion", "10");
    server.on(
        resume.clone(),
        FakeResponse::kube_status(429, "TooManyRequests", "slow down").retry_after_seconds(1),
    );
    let refused = || FakeResponse::kube_status(403, "Forbidden", "pods is forbidden");
    for _ in 0..2 {
        server.on(resume.clone(), refused());
    }
    // Allowed now: this resume is accepted, and the list that follows is at 20.
    server.on(resume, FakeResponse::watch().then_hang());
    server.on(
        RouteMatch::get(PODS).query("limit", "500"),
        FakeResponse::json(200, &list_body("PodList", "20", "", &[pod("a", "20")])),
    );
    server.always(
        RouteMatch::get(PODS).query("watch", "true"),
        FakeResponse::watch().then_hang(),
    );
    let mut events = start(&server, ResourceSpec::pods(), paginated());
    assert_eq!(labels(&mut events, 2).await, ["InitStarted", "InitDone"]);
    let throttled = next(&mut events).await;
    assert_eq!(failure(&throttled).code, Code::WatchThrottled);
    for _ in 0..2 {
        // A list in between would start with `InitStarted`.
        let event = next(&mut events).await;
        let refused = failure(&event);
        assert_eq!(refused.code, Code::RbacForbidden);
        assert!(
            refused
                .retry_in
                .is_some_and(|delay| delay >= Duration::from_secs(30)),
            "{refused:?}"
        );
    }
    assert_eq!(
        labels(&mut events, 3).await,
        ["InitStarted", "InitApplied(a)", "InitDone"]
    );
    assert_eq!(
        request_kinds(&server, 0)[..6],
        ["list", "watch", "watch", "watch", "watch", "list"]
    );
    assert!(server.unmatched().is_empty(), "{:?}", server.unmatched());
}

#[tokio::test(start_paused = true)]
async fn a_refusal_after_a_connection_loss_is_tried_fast_four_times_then_slowly() {
    // A starting API server refuses until its RBAC caches are synced: the watch that
    // lost its connection tries again fast, a bounded number of times.
    let server = listed_at("10");
    server.on(
        RouteMatch::get(PODS).query("watch", "true"),
        FakeResponse::watch().then_fail(TransportError::BodyInterrupted),
    );
    let refused = || FakeResponse::kube_status(403, "Forbidden", "pods is forbidden");
    server.always(RouteMatch::get(PODS).query("watch", "true"), refused());
    server.always(RouteMatch::get(PODS).query("limit", "500"), refused());
    let mut events = start(&server, ResourceSpec::pods(), paginated());
    assert_eq!(
        labels(&mut events, 3).await,
        ["InitStarted", "InitDone", "Error(watch.error)"]
    );
    let lost_at = Instant::now();
    let mut delays = Vec::new();
    for _ in 0..6 {
        let event = next(&mut events).await;
        let refused = failure(&event);
        assert_eq!(refused.code, Code::RbacForbidden);
        delays.push(refused.retry_in.expect("a retry delay"));
    }
    for (index, delay) in delays[..4].iter().enumerate() {
        let base = Duration::from_secs(1 << index);
        assert!(
            *delay >= base / 2 && *delay <= base,
            "try {index}: {delays:?}"
        );
    }
    for delay in &delays[4..] {
        assert!(*delay >= Duration::from_secs(30), "{delays:?}");
    }
    // Four fast tries take at most 15 s, and every try after the resume is a list.
    let fast: Duration = delays[..4].iter().sum();
    assert!(fast <= Duration::from_secs(15), "{fast:?}");
    assert!(lost_at.elapsed() >= fast);
    assert_eq!(
        request_kinds(&server, 2),
        ["watch", "list", "list", "list", "list", "list"]
    );
}

#[tokio::test(start_paused = true)]
async fn a_watch_that_never_listed_retries_a_refusal_slowly_even_after_a_connection_loss() {
    // A user who is really refused never gets the fast tries.
    let server = FakeApiServer::new();
    server.on(
        RouteMatch::get(PODS).query("limit", "500"),
        FakeResponse::fail(TransportError::Unreachable {
            server: "https://k8s.test:6443".to_string(),
            reason: "connection refused".to_string(),
        }),
    );
    server.always(
        RouteMatch::get(PODS).query("limit", "500"),
        FakeResponse::kube_status(403, "Forbidden", "pods is forbidden"),
    );
    let mut events = start(&server, ResourceSpec::pods(), paginated());
    assert_eq!(labels(&mut events, 1).await, ["Error(watch.unreachable)"]);
    for _ in 0..3 {
        let event = next(&mut events).await;
        let refused = failure(&event);
        assert_eq!(refused.code, Code::RbacForbidden);
        assert!(
            refused
                .retry_in
                .is_some_and(|delay| delay >= Duration::from_secs(30)),
            "{refused:?}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn the_refusal_retry_follows_the_configuration() {
    let server = FakeApiServer::new();
    server.always(
        RouteMatch::get(PODS).query("limit", "500"),
        FakeResponse::kube_status(403, "Forbidden", "pods is forbidden"),
    );
    let config = WatchConfig {
        refusal_retry: Duration::from_secs(2),
        ..paginated()
    };
    let mut events = start(&server, ResourceSpec::pods(), config);
    let event = next(&mut events).await;
    let delay = failure(&event).retry_in.expect("a retry delay");
    assert!(
        delay >= Duration::from_secs(1) && delay <= Duration::from_secs(2),
        "{delay:?}"
    );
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
