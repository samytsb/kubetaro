//! Metadata-only reads: one media type, the `Content-Type` and the
//! `kind` checked before anything is emitted, a permanent stop without any retry or
//! full read (also after a 406 or 415 answer), plain-JSON metadata answers accepted by
//! their `kind`, and targeted metadata GETs.

mod watch_support;

use std::sync::Arc;
use std::time::Duration;

use kd_api::Code;
use kd_core::decode_meta::{METADATA_MEDIA_TYPE, METADATA_OBJECT_MEDIA_TYPE};
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use kd_core::live::{ApiTransport, ResourceSpec, WatchEvent};
use kd_core::watch::{GetOutcome, ListPriority, WatchConfig, get_metadata};
use watch_support::{
    NAMESPACE, SECRETS, WITNESS, bookmark, ended, failure, full_secret, label, labels, list_body,
    next, paginated, secret_meta, start,
};

/// The metadata list form of a Secret list page.
fn secret_meta_list(resource_version: &str, names: &[&str]) -> String {
    let items: Vec<String> = names.iter().map(|name| secret_meta(name, "1")).collect();
    list_body("PartialObjectMetadataList", resource_version, "", &items)
}

/// Every event label and failure as text, to check that the witness never came out.
fn printed(events: &[WatchEvent]) -> String {
    format!("{events:?}")
}

#[tokio::test(start_paused = true)]
async fn metadata_watches_send_one_media_type_and_accept_metadata_objects() {
    let server = FakeApiServer::new();
    server.on(
        RouteMatch::get(SECRETS).query("limit", "500"),
        FakeResponse::json(200, &secret_meta_list("10", &["db-creds"]))
            .content_type(METADATA_MEDIA_TYPE),
    );
    // The API server answers a watch with plain `application/json`.
    server.on(
        RouteMatch::get(SECRETS).query("watch", "true"),
        FakeResponse::watch()
            .event("ADDED", &secret_meta("api-key", "11"))
            .event("BOOKMARK", &bookmark("PartialObjectMetadata", "12", false))
            .then_hang(),
    );
    let mut events = start(&server, ResourceSpec::secrets_metadata(), paginated());
    assert_eq!(
        labels(&mut events, 5).await,
        [
            "InitStarted",
            "InitApplied(db-creds)",
            "InitDone",
            "Added(api-key)",
            "Bookmark"
        ]
    );
    let requests = server.requests_to(SECRETS);
    assert_eq!(requests.len(), 2);
    for request in &requests {
        let accept: Vec<_> = request
            .headers
            .get_all(http::header::ACCEPT)
            .iter()
            .collect();
        assert_eq!(accept.len(), 1, "exactly one Accept value");
        assert!(request.headers.get(http::header::CONTENT_TYPE).is_none());
    }
    assert_eq!(requests[0].accept(), Some(METADATA_MEDIA_TYPE));
    assert_eq!(requests[1].accept(), Some(METADATA_OBJECT_MEDIA_TYPE));
    assert!(server.unmatched().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_full_secret_list_stops_the_watch_without_emitting_any_object() {
    for content_type in ["application/json", METADATA_MEDIA_TYPE] {
        let server = FakeApiServer::new();
        // A proxy that ignores the media type: a full SecretList with values.
        server.always(
            RouteMatch::get(SECRETS).query("limit", "500"),
            FakeResponse::json(
                200,
                &list_body("SecretList", "10", "", &[full_secret("db-creds", "9")]),
            )
            .content_type(content_type),
        );
        let mut stream = start(&server, ResourceSpec::secrets_metadata(), paginated());
        let event = next(&mut stream).await;
        let stopped = failure(&event);
        assert_eq!(
            stopped.code,
            Code::WatchMetadataUnsupported,
            "{content_type}"
        );
        assert!(stopped.permanent);
        assert_eq!(stopped.retry_in, None);
        assert!(!printed(std::slice::from_ref(&event)).contains(WITNESS));
        assert!(
            ended(&mut stream).await,
            "the stream ends after a permanent failure"
        );
        // Never retried, never a full read.
        assert_eq!(server.requests_to(SECRETS).len(), 1, "{content_type}");
        server.assert_accept(SECRETS, METADATA_MEDIA_TYPE);
    }
}

#[tokio::test(start_paused = true)]
async fn a_full_secret_in_a_metadata_watch_stops_it_before_it_is_emitted() {
    let server = FakeApiServer::new();
    server.on(
        RouteMatch::get(SECRETS).query("limit", "500"),
        FakeResponse::json(200, &secret_meta_list("10", &[])).content_type(METADATA_MEDIA_TYPE),
    );
    server.always(
        RouteMatch::get(SECRETS).query("watch", "true"),
        FakeResponse::watch()
            .event("ADDED", &full_secret("db-creds", "11"))
            .then_hang(),
    );
    let mut stream = start(&server, ResourceSpec::secrets_metadata(), paginated());
    let mut events = Vec::new();
    for _ in 0..3 {
        events.push(next(&mut stream).await);
    }
    let labels: Vec<String> = events.iter().map(label).collect();
    assert_eq!(
        labels,
        [
            "InitStarted",
            "InitDone",
            "Error(watch.metadata_unsupported)"
        ]
    );
    assert!(failure(&events[2]).permanent);
    assert!(!printed(&events).contains(WITNESS));
    assert!(ended(&mut stream).await);
    assert_eq!(server.requests_to(SECRETS).len(), 2);
}

#[tokio::test(start_paused = true)]
async fn a_metadata_watch_in_another_media_type_stops() {
    for content_type in [
        "application/yaml",
        "application/vnd.kubernetes.protobuf;stream=watch",
        "application/json;as=Table;g=meta.k8s.io;v=v1",
    ] {
        let server = FakeApiServer::new();
        server.on(
            RouteMatch::get(SECRETS).query("limit", "500"),
            FakeResponse::json(200, &secret_meta_list("10", &[])).content_type(METADATA_MEDIA_TYPE),
        );
        server.always(
            RouteMatch::get(SECRETS).query("watch", "true"),
            FakeResponse::watch()
                .content_type(content_type)
                .event("ADDED", &secret_meta("db-creds", "11"))
                .then_hang(),
        );
        let mut stream = start(&server, ResourceSpec::secrets_metadata(), paginated());
        assert_eq!(
            labels(&mut stream, 3).await,
            [
                "InitStarted",
                "InitDone",
                "Error(watch.metadata_unsupported)"
            ],
            "{content_type}"
        );
        assert!(ended(&mut stream).await);
    }
}

#[tokio::test(start_paused = true)]
async fn a_streaming_metadata_list_checks_each_object() {
    let server = FakeApiServer::new();
    server.on(
        RouteMatch::get(SECRETS).query("sendInitialEvents", "true"),
        FakeResponse::watch()
            .event("ADDED", &secret_meta("db-creds", "9"))
            .event("ADDED", &full_secret("api-key", "10"))
            .then_hang(),
    );
    let config = WatchConfig {
        priority: ListPriority::Visible,
        ..WatchConfig::default()
    };
    let mut stream = start(&server, ResourceSpec::secrets_metadata(), config);
    let mut events = Vec::new();
    for _ in 0..3 {
        events.push(next(&mut stream).await);
    }
    let labels: Vec<String> = events.iter().map(label).collect();
    assert_eq!(
        labels,
        [
            "InitStarted",
            "InitApplied(db-creds)",
            "Error(watch.metadata_unsupported)"
        ]
    );
    assert!(!printed(&events).contains(WITNESS));
    assert!(ended(&mut stream).await);
    server.assert_accept(SECRETS, METADATA_OBJECT_MEDIA_TYPE);
}

#[tokio::test]
async fn targeted_metadata_gets() {
    let server = FakeApiServer::new();
    let path = format!("{SECRETS}/db-creds");
    server.on(
        RouteMatch::get(&path),
        FakeResponse::json(200, &secret_meta("db-creds", "4"))
            .content_type(METADATA_OBJECT_MEDIA_TYPE),
    );
    server.on(
        RouteMatch::get(&path),
        FakeResponse::kube_status(404, "NotFound", "secrets \"db-creds\" not found"),
    );
    server.on(
        RouteMatch::get(&path),
        FakeResponse::kube_status(403, "Forbidden", "forbidden"),
    );
    server.on(
        RouteMatch::get(&path),
        FakeResponse::json(200, &full_secret("db-creds", "4")).content_type("application/json"),
    );
    server.on(
        RouteMatch::get(&path),
        FakeResponse::json(200, &full_secret("db-creds", "4"))
            .content_type(METADATA_OBJECT_MEDIA_TYPE),
    );
    let transport: Arc<dyn ApiTransport> = Arc::new(server.clone());
    let secrets = ResourceSpec::secrets_metadata();
    let get = || get_metadata(transport.as_ref(), &secrets, Some(NAMESPACE), "db-creds");

    match get().await {
        GetOutcome::Found(object) => assert!(object.json().contains("PartialObjectMetadata")),
        other => panic!("expected Found, got {other:?}"),
    }
    assert_eq!(get().await, GetOutcome::Absent);
    assert_eq!(get().await, GetOutcome::Forbidden);
    for _ in 0..2 {
        match get().await {
            GetOutcome::Failed(failure) => {
                assert_eq!(failure.code, Code::WatchMetadataUnsupported);
                assert!(failure.permanent);
            }
            other => panic!("expected a refusal, got {other:?}"),
        }
    }
    server.assert_accept(&path, METADATA_OBJECT_MEDIA_TYPE);
    assert!(server.unmatched().is_empty());

    // A name that could change the URL is refused before any request.
    let refused = get_metadata(transport.as_ref(), &secrets, Some(NAMESPACE), "../x").await;
    assert!(matches!(refused, GetOutcome::Failed(failure) if failure.code == Code::WatchError));
    assert_eq!(server.requests().len(), 5);
}

#[tokio::test(start_paused = true)]
async fn a_406_to_a_metadata_list_stops_it_for_good() {
    for status in [406, 415] {
        let server = FakeApiServer::new();
        server.always(
            RouteMatch::get(SECRETS).query("limit", "500"),
            FakeResponse::kube_status(status, "NotAcceptable", "only json"),
        );
        let mut stream = start(&server, ResourceSpec::secrets_metadata(), paginated());
        let event = next(&mut stream).await;
        let stopped = failure(&event);
        assert_eq!(stopped.code, Code::WatchMetadataUnsupported, "{status}");
        assert_eq!(stopped.http_status, Some(status));
        assert!(stopped.permanent);
        assert_eq!(stopped.retry_in, None);
        assert!(ended(&mut stream).await);
        assert_eq!(server.requests_to(SECRETS).len(), 1, "never retried");
        server.assert_accept(SECRETS, METADATA_MEDIA_TYPE);
    }
}

#[tokio::test(start_paused = true)]
async fn a_406_to_a_metadata_watch_stops_it_for_good() {
    let server = FakeApiServer::new();
    server.on(
        RouteMatch::get(SECRETS).query("limit", "500"),
        FakeResponse::json(200, &secret_meta_list("10", &["db-creds"]))
            .content_type(METADATA_MEDIA_TYPE),
    );
    server.always(
        RouteMatch::get(SECRETS).query("watch", "true"),
        FakeResponse::kube_status(406, "NotAcceptable", "only json"),
    );
    let mut stream = start(&server, ResourceSpec::secrets_metadata(), paginated());
    let mut events = Vec::new();
    for _ in 0..4 {
        events.push(next(&mut stream).await);
    }
    let labels: Vec<String> = events.iter().map(label).collect();
    assert_eq!(
        labels,
        [
            "InitStarted",
            "InitApplied(db-creds)",
            "InitDone",
            "Error(watch.metadata_unsupported)"
        ]
    );
    let stopped = failure(&events[3]);
    assert!(stopped.permanent);
    assert_eq!(stopped.http_status, Some(406));
    assert!(ended(&mut stream).await);
    assert_eq!(server.requests_to(SECRETS).len(), 2, "never retried");
}

#[tokio::test]
async fn a_406_to_a_metadata_get_is_a_permanent_refusal() {
    let server = FakeApiServer::new();
    let path = format!("{SECRETS}/db-creds");
    server.on(
        RouteMatch::get(&path),
        FakeResponse::kube_status(406, "NotAcceptable", "only json"),
    );
    server.on(
        RouteMatch::get(&path),
        FakeResponse::kube_status(415, "UnsupportedMediaType", "only json"),
    );
    let transport: Arc<dyn ApiTransport> = Arc::new(server.clone());
    let secrets = ResourceSpec::secrets_metadata();
    for status in [406, 415] {
        match get_metadata(transport.as_ref(), &secrets, Some(NAMESPACE), "db-creds").await {
            GetOutcome::Failed(failure) => {
                assert_eq!(failure.code, Code::WatchMetadataUnsupported);
                assert_eq!(failure.http_status, Some(status));
                assert!(failure.permanent);
                assert_eq!(failure.retry_in, None);
            }
            other => panic!("expected a refusal, got {other:?}"),
        }
    }
    assert!(server.unmatched().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_metadata_list_and_get_in_plain_json_are_accepted_by_their_kind() {
    let server = FakeApiServer::new();
    // Most API server versions write plain `application/json` on a metadata LIST and
    // GET (no `as=` echo); the `kind` is the proof of the metadata form.
    server.on(
        RouteMatch::get(SECRETS).query("limit", "500"),
        FakeResponse::json(200, &secret_meta_list("10", &["db-creds"])),
    );
    server.always(
        RouteMatch::get(SECRETS).query("watch", "true"),
        FakeResponse::watch().then_hang(),
    );
    let mut stream = start(&server, ResourceSpec::secrets_metadata(), paginated());
    assert_eq!(
        labels(&mut stream, 3).await,
        ["InitStarted", "InitApplied(db-creds)", "InitDone"]
    );

    let path = format!("{SECRETS}/db-creds");
    server.on(
        RouteMatch::get(&path),
        FakeResponse::json(200, &secret_meta("db-creds", "4")),
    );
    let transport: Arc<dyn ApiTransport> = Arc::new(server.clone());
    let secrets = ResourceSpec::secrets_metadata();
    let found = get_metadata(transport.as_ref(), &secrets, Some(NAMESPACE), "db-creds").await;
    assert!(matches!(found, GetOutcome::Found(_)), "{found:?}");
}

#[tokio::test(start_paused = true)]
async fn a_metadata_list_with_one_full_item_emits_nothing() {
    for content_type in ["application/json", METADATA_MEDIA_TYPE] {
        let server = FakeApiServer::new();
        // The list says metadata, but one item is a full Secret with its values.
        let items = [secret_meta("db-creds", "1"), full_secret("api-key", "2")];
        server.always(
            RouteMatch::get(SECRETS).query("limit", "500"),
            FakeResponse::json(
                200,
                &list_body("PartialObjectMetadataList", "10", "", &items),
            )
            .content_type(content_type),
        );
        let mut stream = start(&server, ResourceSpec::secrets_metadata(), paginated());
        let event = next(&mut stream).await;
        let stopped = failure(&event);
        assert_eq!(
            stopped.code,
            Code::WatchMetadataUnsupported,
            "{content_type}"
        );
        assert!(stopped.permanent);
        assert!(!printed(std::slice::from_ref(&event)).contains(WITNESS));
        assert!(
            ended(&mut stream).await,
            "no item, not even the first, came out"
        );
        assert_eq!(server.requests_to(SECRETS).len(), 1);
    }
}

#[tokio::test]
async fn an_absurd_retry_after_on_a_get_is_clamped() {
    let server = FakeApiServer::new();
    let path = format!("{SECRETS}/db-creds");
    server.on(
        RouteMatch::get(&path),
        FakeResponse::kube_status(429, "TooManyRequests", "slow down")
            .retry_after_seconds(u64::MAX),
    );
    let transport: Arc<dyn ApiTransport> = Arc::new(server.clone());
    let secrets = ResourceSpec::secrets_metadata();
    match get_metadata(transport.as_ref(), &secrets, Some(NAMESPACE), "db-creds").await {
        GetOutcome::Failed(failure) => {
            assert_eq!(failure.code, Code::WatchThrottled);
            assert!(!failure.permanent);
            let retry_in = failure.retry_in.expect("a Retry-After delay");
            assert!(retry_in <= Duration::from_secs(300), "{retry_in:?}");
        }
        other => panic!("expected a throttled failure, got {other:?}"),
    }
}
