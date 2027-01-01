//! Watches against a real API server (the kind cluster `kd-it`):
//! metadata-only Secrets with the exact media type, streaming and paginated initial
//! lists, resumes and heartbeats, the deterministic 410 and its relist, and targeted
//! metadata GETs.
//!
//! Opt-in: `KD_IT_KIND=1` after `tests/kind/it.sh up` and `load` (see `kind_support`).

use std::sync::Arc;
use std::time::Duration;

use crate::kind_support;
use crate::kind_support::{
    KindCluster, NS_APP, NS_GONE, RecordingTransport, describe, events_until, kubectl, object_name,
    summary, witnesses_in,
};
use kd_api::Code;
use kd_core::decode_meta::{
    METADATA_LIST_KIND, METADATA_MEDIA_TYPE, METADATA_OBJECT_MEDIA_TYPE, decode_secret_meta,
};
use kd_core::live::{ApiTransport, ResourceSpec, WatchEvent};
use kd_core::model::Interner;
use kd_core::watch::{
    GetOutcome, ListPriority, ListScheduler, StreamingList, WatchConfig, get_metadata, watch,
};

/// The longest wait of a list.
const LIST_WAIT: Duration = Duration::from_secs(60);

/// A watch configuration with short timeouts, so that resumes happen in seconds.
fn quick(streaming: StreamingList, timeout_seconds: u32) -> WatchConfig {
    WatchConfig {
        timeout_seconds,
        deadline_margin: Duration::from_secs(5),
        streaming_list: streaming,
        priority: ListPriority::Visible,
        ..WatchConfig::default()
    }
}

/// The objects of an initial list (until `InitDone`).
fn listed(events: &[WatchEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| match event {
            WatchEvent::InitApplied(object) => Some(object.json().to_string()),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn secrets_are_read_as_metadata_only_with_the_exact_media_type() {
    if !kind_support::enabled("secrets_are_read_as_metadata_only_with_the_exact_media_type") {
        return;
    }
    let cluster = KindCluster::admin();
    for streaming in [StreamingList::Auto, StreamingList::Never] {
        let recorder = Arc::new(RecordingTransport::new(cluster.transport()));
        let transport: Arc<dyn ApiTransport> = recorder.clone();
        let mut stream = watch(
            transport,
            Arc::new(ListScheduler::new(6)),
            ResourceSpec::secrets_metadata(),
            Some(NS_APP.to_string()),
            WatchConfig {
                page_size: 1,
                ..quick(streaming, 30)
            },
        );
        let events = events_until(&mut stream, LIST_WAIT, |event| {
            matches!(event, WatchEvent::InitDone | WatchEvent::Error(_))
        })
        .await;
        assert!(
            matches!(events.last(), Some(WatchEvent::InitDone)),
            "{streaming:?}: {}",
            summary(&events)
        );
        let objects = listed(&events);
        let names: Vec<String> = objects.iter().map(|json| object_name(json)).collect();
        for expected in ["witness", "db", "api-keys"] {
            assert!(names.iter().any(|name| name == expected), "{names:?}");
        }
        let mut interner = Interner::new();
        for json in &objects {
            let value: serde_json::Value = serde_json::from_str(json).expect("object JSON");
            assert_eq!(value["kind"], "PartialObjectMetadata", "{streaming:?}");
            assert!(value.get("data").is_none() && value.get("stringData").is_none());
            let found = witnesses_in(json);
            // A metadata answer keeps annotations: last-applied-configuration (which holds
            // the stringData witness) is in the wire form, and must be dropped by the
            // decoder.
            let decoded = decode_secret_meta(json, &mut interner).expect("secret metadata");
            let decoded_text = format!("{decoded:?}");
            assert!(
                witnesses_in(&decoded_text).is_empty(),
                "the decoded Secret {} keeps a witness (wire form had {found:?})",
                object_name(json)
            );
        }
        let exchanges = recorder.exchanges();
        let secret_requests: Vec<_> = exchanges
            .iter()
            .filter(|exchange| exchange.path_and_query.contains("/secrets"))
            .collect();
        assert!(!secret_requests.is_empty());
        for exchange in &secret_requests {
            let is_watch = exchange.path_and_query.contains("watch=");
            let expected = if is_watch {
                METADATA_OBJECT_MEDIA_TYPE
            } else {
                METADATA_MEDIA_TYPE
            };
            assert_eq!(exchange.accept, expected, "{exchange:?}");
            assert_eq!(exchange.status, Some(200), "{exchange:?}");
            // The server does not repeat the `as=` parameters (finding of the kind run):
            // plain JSON, accepted by the media type check.
            assert!(
                exchange.content_type.starts_with("application/json"),
                "{exchange:?}"
            );
        }
        match streaming {
            StreamingList::Auto => assert!(
                secret_requests[0]
                    .path_and_query
                    .contains("sendInitialEvents=true"),
                "{:?}",
                secret_requests[0]
            ),
            StreamingList::Never => {
                let pages = secret_requests
                    .iter()
                    .filter(|exchange| exchange.path_and_query.contains("limit=1"))
                    .count();
                assert!(pages >= 3, "one page per Secret with limit=1: {pages}");
                assert!(
                    secret_requests
                        .iter()
                        .any(|exchange| exchange.path_and_query.contains("continue=")),
                    "a continue token was sent"
                );
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_server_echoes_partial_object_metadata_list() {
    if !kind_support::enabled("the_server_echoes_partial_object_metadata_list") {
        return;
    }
    let cluster = KindCluster::admin();
    let transport = cluster.transport();
    let request = http::Request::get(format!("/api/v1/namespaces/{NS_APP}/secrets?limit=500"))
        .header(http::header::ACCEPT, METADATA_MEDIA_TYPE)
        .body(Vec::new())
        .expect("request");
    let response = transport.send(request).await.expect("answer");
    assert_eq!(response.status(), 200);
    let content_type = response
        .headers()
        .get(http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let body = response
        .into_body()
        .collect_limited(16 * 1024 * 1024)
        .await
        .expect("body");
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["kind"], METADATA_LIST_KIND);
    assert_eq!(value["apiVersion"], "meta.k8s.io/v1");
    for item in value["items"].as_array().expect("items") {
        assert_eq!(item["kind"], "PartialObjectMetadata");
    }
    eprintln!("metadata LIST answered with Content-Type {content_type:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn streaming_and_paginated_lists_of_pods_complete() {
    if !kind_support::enabled("streaming_and_paginated_lists_of_pods_complete") {
        return;
    }
    let cluster = KindCluster::admin();
    let expected = kubectl(&[
        "get",
        "pods",
        "--all-namespaces",
        "--no-headers",
        "-o",
        "name",
    ])
    .lines()
    .count();
    for (streaming, page_size) in [(StreamingList::Auto, 500), (StreamingList::Never, 7)] {
        let recorder = Arc::new(RecordingTransport::new(cluster.transport()));
        let transport: Arc<dyn ApiTransport> = recorder.clone();
        let mut stream = watch(
            transport,
            Arc::new(ListScheduler::new(6)),
            ResourceSpec::pods(),
            None,
            WatchConfig {
                page_size,
                ..quick(streaming, 30)
            },
        );
        let events = events_until(&mut stream, LIST_WAIT, |event| {
            matches!(event, WatchEvent::InitDone | WatchEvent::Error(_))
        })
        .await;
        assert!(
            matches!(events.first(), Some(WatchEvent::InitStarted)),
            "{}",
            summary(&events)
        );
        assert!(matches!(events.last(), Some(WatchEvent::InitDone)));
        let count = listed(&events).len();
        // Pods may come and go between the two reads (none should in this cluster).
        assert!(
            count.abs_diff(expected) <= 2,
            "{streaming:?}: listed {count}, kubectl {expected}"
        );
        let exchanges = recorder.exchanges();
        match streaming {
            StreamingList::Auto => {
                assert_eq!(exchanges.len(), 1, "one streaming request: {exchanges:?}");
                assert!(
                    exchanges[0]
                        .path_and_query
                        .contains("sendInitialEvents=true")
                );
                assert!(
                    exchanges[0]
                        .path_and_query
                        .contains("resourceVersionMatch=NotOlderThan")
                );
                assert!(!exchanges[0].path_and_query.contains("resourceVersion="));
            }
            StreamingList::Never => {
                let pages = exchanges.len();
                assert_eq!(
                    pages,
                    expected.div_ceil(page_size as usize),
                    "{exchanges:?}"
                );
                assert!(
                    exchanges
                        .iter()
                        .all(|exchange| !exchange.path_and_query.contains("resourceVersion=")),
                    "quorum reads only"
                );
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_quiet_watch_resumes_with_heartbeats() {
    if !kind_support::enabled("a_quiet_watch_resumes_with_heartbeats") {
        return;
    }
    let cluster = KindCluster::admin();
    let mut stream = watch(
        cluster.transport(),
        Arc::new(ListScheduler::new(6)),
        ResourceSpec::pods(),
        Some(NS_APP.to_string()),
        quick(StreamingList::Auto, 2),
    );
    let mut events = events_until(&mut stream, LIST_WAIT, |event| {
        matches!(event, WatchEvent::InitDone)
    })
    .await;
    let mut heartbeats = 0;
    let more = events_until(&mut stream, Duration::from_secs(30), |event| {
        if matches!(event, WatchEvent::Heartbeat) {
            heartbeats += 1;
        }
        heartbeats == 2
    })
    .await;
    events.extend(more);
    let errors: Vec<String> = events
        .iter()
        .filter(|event| matches!(event, WatchEvent::Error(_)))
        .map(describe)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
    let bookmarks = events
        .iter()
        .filter(|event| matches!(event, WatchEvent::Bookmark))
        .count();
    eprintln!(
        "two resumes of a 2 s watch: {heartbeats} heartbeats, {bookmarks} bookmarks ({})",
        summary(&events)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_compacted_resource_version_gives_410_and_a_relist() {
    if !kind_support::enabled("a_compacted_resource_version_gives_410_and_a_relist") {
        return;
    }
    let cluster = KindCluster::admin();
    for streaming in [StreamingList::Auto, StreamingList::Never] {
        // ConfigMaps have no watch cache in kd-it (tests/kind/cluster.yaml): a quiet watch
        // keeps the revision of its list, which etcd compacts within 20 s.
        let mut stream = watch(
            cluster.transport(),
            Arc::new(ListScheduler::new(6)),
            ResourceSpec::config_maps_metadata(),
            Some(NS_GONE.to_string()),
            quick(streaming, 2),
        );
        let first = events_until(&mut stream, LIST_WAIT, |event| {
            matches!(event, WatchEvent::InitDone)
        })
        .await;
        let listed_names: Vec<String> = listed(&first)
            .iter()
            .map(|json| object_name(json))
            .collect();
        assert!(
            listed_names.contains(&"quiet-a".to_string()),
            "{listed_names:?}"
        );
        let mut gone = false;
        let after = events_until(&mut stream, Duration::from_secs(90), |event| {
            if let WatchEvent::Error(failure) = event
                && failure.code == Code::WatchRelist
            {
                assert_eq!(failure.http_status, Some(410), "{failure:?}");
                gone = true;
            }
            gone && matches!(event, WatchEvent::InitDone)
        })
        .await;
        let position = |wanted: fn(&WatchEvent) -> bool| after.iter().position(wanted);
        let error_at = position(|event| matches!(event, WatchEvent::Error(_)));
        let relist_at = position(|event| matches!(event, WatchEvent::InitStarted));
        assert!(
            error_at.is_some() && relist_at > error_at,
            "{streaming:?}: {}",
            summary(&after)
        );
        let relisted = after
            .iter()
            .skip(relist_at.unwrap_or_default())
            .filter(|event| matches!(event, WatchEvent::InitApplied(_)))
            .count();
        assert_eq!(relisted, listed_names.len(), "{}", summary(&after));
        eprintln!("{streaming:?}: {}", summary(&after));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn targeted_metadata_gets_find_and_prove_absence() {
    if !kind_support::enabled("targeted_metadata_gets_find_and_prove_absence") {
        return;
    }
    let cluster = KindCluster::admin();
    let transport = cluster.transport();
    let spec = ResourceSpec::secrets_metadata();
    match get_metadata(&*transport, &spec, Some(NS_APP), "witness").await {
        GetOutcome::Found(object) => {
            assert_eq!(object_name(object.json()), "witness");
            let value: serde_json::Value =
                serde_json::from_str(object.json()).expect("object JSON");
            assert_eq!(value["kind"], "PartialObjectMetadata");
            assert!(value.get("data").is_none());
        }
        other => panic!("witness: {other:?}"),
    }
    assert_eq!(
        get_metadata(&*transport, &spec, Some(NS_APP), "missing-db").await,
        GetOutcome::Absent
    );
}
