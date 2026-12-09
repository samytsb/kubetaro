//! Initial lists: paginated LIST with `continue`, streaming list with
//! `sendInitialEvents`, the fallback when a server refuses streaming lists, the LIST
//! scheduler, and the order of events per object.

mod watch_support;

use std::sync::Arc;
use std::time::Duration;

use kd_api::Code;
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use kd_core::live::{ResourceSpec, WatchEvent};
use kd_core::watch::{
    ListPriority, ListScheduler, MIN_PAGE_SIZE, StreamingList, WatchConfig, WatchedObject,
};
use watch_support::{
    PODS, bookmark, failure, label, labels, list_body, next, paginated, pod, start, start_with,
};

#[tokio::test(start_paused = true)]
async fn a_paginated_list_follows_continue_then_watches_from_its_version() {
    let server = FakeApiServer::new();
    // The more specific route first: a route matches every request with its pairs.
    server.on(
        RouteMatch::get(PODS).query("continue", "page-2"),
        FakeResponse::json(200, &list_body("PodList", "12", "", &[pod("c", "9")])),
    );
    server.on(
        RouteMatch::get(PODS).query("limit", "500"),
        FakeResponse::json(
            200,
            &list_body("PodList", "11", "page-2", &[pod("a", "7"), pod("b", "8")]),
        ),
    );
    server.on(
        RouteMatch::get(PODS)
            .query("watch", "true")
            .query("resourceVersion", "12"),
        FakeResponse::watch()
            .event("ADDED", &pod("d", "13"))
            .then_hang(),
    );

    let mut events = start(&server, ResourceSpec::pods(), paginated());
    assert_eq!(
        labels(&mut events, 6).await,
        [
            "InitStarted",
            "InitApplied(a)",
            "InitApplied(b)",
            "InitApplied(c)",
            "InitDone",
            "Added(d)"
        ]
    );

    let requests = server.requests_to(PODS);
    assert_eq!(requests.len(), 3);
    // Never a resourceVersion on a LIST (quorum read), never resourceVersion=0.
    assert_eq!(requests[0].query.as_deref(), Some("limit=500"));
    assert_eq!(
        requests[1].query.as_deref(),
        Some("limit=500&continue=page-2")
    );
    for list in &requests[..2] {
        assert_eq!(list.query_value("resourceVersion"), None);
        assert_eq!(list.accept(), Some("application/json"));
    }
    let watch = &requests[2];
    assert_eq!(watch.query_value("timeoutSeconds").as_deref(), Some("120"));
    assert_eq!(
        watch.query_value("allowWatchBookmarks").as_deref(),
        Some("true")
    );
    assert_eq!(watch.query_value("sendInitialEvents"), None);
    server.assert_accept(PODS, "application/json");
    assert!(server.unmatched().is_empty(), "{:?}", server.unmatched());
}

#[tokio::test(start_paused = true)]
async fn a_streaming_list_ends_at_its_bookmark_and_goes_live() {
    let server = FakeApiServer::new();
    server.on(
        RouteMatch::get(PODS).query("sendInitialEvents", "true"),
        FakeResponse::watch()
            .event("ADDED", &pod("a", "18"))
            .event("ADDED", &pod("b", "19"))
            .event("BOOKMARK", &bookmark("Pod", "19", false))
            .event("BOOKMARK", &bookmark("Pod", "20", true))
            .event_after(Duration::from_secs(5), "MODIFIED", &pod("a", "21"))
            .then_hang(),
    );
    let scheduler = Arc::new(ListScheduler::new(2));
    let config = WatchConfig {
        priority: ListPriority::Visible,
        ..WatchConfig::default()
    };
    let mut events = start_with(
        &server,
        ResourceSpec::pods(),
        config,
        Arc::clone(&scheduler),
    );

    assert_eq!(
        labels(&mut events, 3).await,
        ["InitStarted", "InitApplied(a)", "InitApplied(b)"]
    );
    // The permit is held during the initial events...
    assert_eq!(scheduler.in_flight(), 1);
    assert_eq!(labels(&mut events, 1).await, ["InitDone"]);
    // ...and given back at the end-of-initial-events bookmark.
    assert_eq!(scheduler.in_flight(), 0);
    match next(&mut events).await {
        WatchEvent::Modified(object) => {
            assert_eq!(object.resource_version().as_deref(), Some("21"));
            assert_eq!(object.uid().as_deref(), Some("uid-a"));
        }
        other => panic!("expected Modified, got {}", label(&other)),
    }

    let requests = server.requests_to(PODS);
    assert_eq!(requests.len(), 1, "the live part uses the same connection");
    let request = &requests[0];
    assert_eq!(request.query_value("watch").as_deref(), Some("true"));
    assert_eq!(
        request.query_value("resourceVersionMatch").as_deref(),
        Some("NotOlderThan")
    );
    // A consistent read: no resourceVersion at all (never 0).
    assert!(
        request
            .query_pairs()
            .iter()
            .all(|(key, _)| key != "resourceVersion"),
        "{:?}",
        request.query
    );
    assert!(server.unmatched().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_refused_streaming_list_falls_back_to_pages_for_the_whole_context() {
    let server = FakeApiServer::new();
    server.on(
        RouteMatch::get(PODS).query("sendInitialEvents", "true"),
        FakeResponse::kube_status(422, "Invalid", "sendInitialEvents is forbidden"),
    );
    server.always(
        RouteMatch::get(PODS).query("limit", "500"),
        FakeResponse::json(200, &list_body("PodList", "5", "", &[pod("a", "4")])),
    );
    server.always(
        RouteMatch::get(PODS).query("watch", "true"),
        FakeResponse::watch().then_hang(),
    );
    let scheduler = Arc::new(ListScheduler::new(6));
    let config = WatchConfig {
        streaming_list: StreamingList::Auto,
        priority: ListPriority::Visible,
        ..WatchConfig::default()
    };

    let mut first = start_with(
        &server,
        ResourceSpec::pods(),
        config.clone(),
        Arc::clone(&scheduler),
    );
    assert_eq!(
        labels(&mut first, 3).await,
        ["InitStarted", "InitApplied(a)", "InitDone"]
    );
    // A second watch of the same context does not try a streaming list again.
    let mut second = start_with(&server, ResourceSpec::pods(), config, scheduler);
    assert_eq!(
        labels(&mut second, 3).await,
        ["InitStarted", "InitApplied(a)", "InitDone"]
    );
    let streaming = server
        .requests_to(PODS)
        .into_iter()
        .filter(|request| request.query_value("sendInitialEvents").is_some())
        .count();
    assert_eq!(streaming, 1);
    assert!(server.unmatched().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_streaming_list_without_its_final_bookmark_falls_back_to_pages() {
    let server = FakeApiServer::new();
    // A server (or proxy) that ignores sendInitialEvents: synthetic ADDED, no bookmark,
    // then the watch ends.
    server.on(
        RouteMatch::get(PODS).query("sendInitialEvents", "true"),
        FakeResponse::watch().event("ADDED", &pod("a", "4")),
    );
    server.on(
        RouteMatch::get(PODS).query("limit", "500"),
        FakeResponse::json(200, &list_body("PodList", "5", "", &[pod("a", "4")])),
    );
    server.always(
        RouteMatch::get(PODS).query("watch", "true"),
        FakeResponse::watch().then_hang(),
    );
    let config = WatchConfig {
        priority: ListPriority::Visible,
        ..WatchConfig::default()
    };
    let mut events = start(&server, ResourceSpec::pods(), config);
    assert_eq!(
        labels(&mut events, 5).await,
        [
            "InitStarted",
            "InitApplied(a)",
            "InitStarted",
            "InitApplied(a)",
            "InitDone"
        ]
    );
    assert!(server.unmatched().is_empty());
}

#[tokio::test(start_paused = true)]
async fn lists_wait_for_a_scheduler_permit() {
    let server = FakeApiServer::new();
    // The first list takes 10 s to answer; with one permit, the second waits.
    server.on(
        RouteMatch::get(PODS).query("limit", "500"),
        FakeResponse::json(200, &list_body("PodList", "5", "", &[pod("a", "4")]))
            .delay(Duration::from_secs(10)),
    );
    server.on(
        RouteMatch::get(PODS).query("limit", "500"),
        FakeResponse::json(200, &list_body("PodList", "6", "", &[pod("b", "5")])),
    );
    server.always(
        RouteMatch::get(PODS).query("watch", "true"),
        FakeResponse::watch().then_hang(),
    );
    let scheduler = Arc::new(ListScheduler::new(1));
    let started = tokio::time::Instant::now();
    let mut slow = start_with(
        &server,
        ResourceSpec::pods(),
        paginated(),
        Arc::clone(&scheduler),
    );
    let mut queued = start_with(
        &server,
        ResourceSpec::pods(),
        paginated(),
        Arc::clone(&scheduler),
    );

    let (slow_first, queued_first) = tokio::join!(next(&mut slow), next(&mut queued));
    assert_eq!(label(&slow_first), "InitStarted");
    assert_eq!(label(&queued_first), "InitStarted");
    assert!(started.elapsed() >= Duration::from_secs(10));
    assert_eq!(labels(&mut queued, 1).await, ["InitApplied(b)"]);
    assert_eq!(server.requests_to(PODS).len(), 2);
}

#[tokio::test(start_paused = true)]
async fn events_of_one_object_keep_their_order_and_the_watch_resumes_after_the_last() {
    let server = FakeApiServer::new();
    server.on(
        RouteMatch::get(PODS).query("limit", "500"),
        FakeResponse::json(200, &list_body("PodList", "1", "", &[])),
    );
    // A watch that ends (its timeoutSeconds) after five events.
    server.on(
        RouteMatch::get(PODS)
            .query("watch", "true")
            .query("resourceVersion", "1"),
        FakeResponse::watch()
            .event("ADDED", &pod("a", "2"))
            .event("MODIFIED", &pod("a", "3"))
            .event("ADDED", &pod("b", "4"))
            .event("MODIFIED", &pod("a", "5"))
            .event("DELETED", &pod("a", "6")),
    );
    server.on(
        RouteMatch::get(PODS)
            .query("watch", "true")
            .query("resourceVersion", "6"),
        FakeResponse::watch().then_hang(),
    );
    let mut events = start(&server, ResourceSpec::pods(), paginated());
    assert_eq!(
        labels(&mut events, 8).await,
        [
            "InitStarted",
            "InitDone",
            "Added(a)",
            "Modified(a)",
            "Added(b)",
            "Modified(a)",
            "Deleted(a)",
            "Heartbeat"
        ]
    );
    assert!(server.unmatched().is_empty(), "{:?}", server.unmatched());
}

#[tokio::test(start_paused = true)]
async fn a_page_too_large_is_asked_again_with_half_the_limit() {
    let big = list_body(
        "PodList",
        "11",
        "page-2",
        &[pod("a", "7"), pod("b", "8"), pod("x", "8")],
    );
    let first = list_body("PodList", "11", "page-2", &[pod("a", "7")]);
    let last = list_body("PodList", "12", "", &[pod("c", "9")]);
    let max_page_bytes = first.len().max(last.len()) + 1;
    assert!(big.len() > max_page_bytes);

    let server = FakeApiServer::new();
    server.on(
        RouteMatch::get(PODS)
            .query("continue", "page-2")
            .query("limit", "250"),
        FakeResponse::json(200, &last),
    );
    server.on(
        RouteMatch::get(PODS).query("limit", "500"),
        FakeResponse::json(200, &big),
    );
    server.on(
        RouteMatch::get(PODS).query("limit", "250"),
        FakeResponse::json(200, &first),
    );
    server.always(
        RouteMatch::get(PODS).query("watch", "true"),
        FakeResponse::watch().then_hang(),
    );
    let config = WatchConfig {
        max_page_bytes,
        ..paginated()
    };
    let mut events = start(&server, ResourceSpec::pods(), config);
    assert_eq!(
        labels(&mut events, 4).await,
        [
            "InitStarted",
            "InitApplied(a)",
            "InitApplied(c)",
            "InitDone"
        ]
    );
    let queries: Vec<Option<String>> = server
        .requests_to(PODS)
        .iter()
        .take(3)
        .map(|request| request.query.clone())
        .collect();
    assert_eq!(
        queries,
        [
            Some("limit=500".to_string()),
            Some("limit=250".to_string()),
            Some("limit=250&continue=page-2".to_string()),
        ]
    );
    assert!(server.unmatched().is_empty(), "{:?}", server.unmatched());
}

#[tokio::test(start_paused = true)]
async fn a_page_too_large_even_at_the_smallest_limit_is_an_error() {
    let server = FakeApiServer::new();
    server.always(
        RouteMatch::get(PODS),
        FakeResponse::json(200, &list_body("PodList", "11", "", &[pod("a", "7")])),
    );
    let config = WatchConfig {
        max_page_bytes: 16,
        ..paginated()
    };
    let mut events = start(&server, ResourceSpec::pods(), config);
    let event = next(&mut events).await;
    let failed = failure(&event);
    assert_eq!(failed.code, Code::WatchError);
    assert!(!failed.permanent);
    let limits: Vec<String> = server
        .requests_to(PODS)
        .iter()
        .filter_map(|request| request.query_value("limit"))
        .collect();
    assert_eq!(limits, ["500", "250", "125", "62", "31", "15", "10"]);
    assert_eq!(MIN_PAGE_SIZE, 10);
    // The retry starts a new list at the full page size.
    let _ = next(&mut events).await;
    let limits: Vec<String> = server
        .requests_to(PODS)
        .iter()
        .filter_map(|request| request.query_value("limit"))
        .collect();
    assert_eq!(limits[7], "500");
}
