//! Helpers shared by the `watch_*` integration tests: fake objects, list bodies and
//! a short label per event, so that tests compare event sequences as plain strings.
//!
//! Use from a test file with `mod watch_support;`.

#![allow(dead_code)]

use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use kd_core::live::fake::FakeApiServer;
use kd_core::live::{ApiTransport, RawObject, ResourceSpec, WatchEvent, WatchFailure};
use kd_core::watch::{
    ListPriority, ListScheduler, MAX_CONCURRENT_LISTS, StreamingList, WatchConfig, WatchStream,
    watch,
};

/// The namespace of every test.
pub const NAMESPACE: &str = "payments";

/// The Pods collection of [`NAMESPACE`].
pub const PODS: &str = "/api/v1/namespaces/payments/pods";

/// The Secrets collection of [`NAMESPACE`].
pub const SECRETS: &str = "/api/v1/namespaces/payments/secrets";

/// A value planted in fields that must never come out of the watcher.
pub const WITNESS: &str = "kd-witness";

/// The longest a test waits for one event (the tokio clock is paused, so this is
/// virtual time).
const EVENT_WAIT: Duration = Duration::from_secs(3600);

/// A Pod with `name` at `resource_version`.
pub fn pod(name: &str, resource_version: &str) -> String {
    serde_json::json!({
        "kind": "Pod",
        "apiVersion": "v1",
        "metadata": {
            "name": name,
            "namespace": NAMESPACE,
            "uid": format!("uid-{name}"),
            "resourceVersion": resource_version,
        },
        "spec": {"containers": [{"name": "app", "image": "app:1"}]},
    })
    .to_string()
}

/// A Secret in metadata-only form.
pub fn secret_meta(name: &str, resource_version: &str) -> String {
    serde_json::json!({
        "kind": "PartialObjectMetadata",
        "apiVersion": "meta.k8s.io/v1",
        "metadata": {
            "name": name,
            "namespace": NAMESPACE,
            "uid": format!("uid-{name}"),
            "resourceVersion": resource_version,
        },
    })
    .to_string()
}

/// A full Secret, with the witness in its data: what a server that ignores the
/// metadata media type sends.
pub fn full_secret(name: &str, resource_version: &str) -> String {
    serde_json::json!({
        "kind": "Secret",
        "apiVersion": "v1",
        "metadata": {
            "name": name,
            "namespace": NAMESPACE,
            "uid": format!("uid-{name}"),
            "resourceVersion": resource_version,
        },
        "data": {"password": WITNESS},
    })
    .to_string()
}

/// A list body of `kind` with `items` (JSON texts).
pub fn list_body(
    kind: &str,
    resource_version: &str,
    continue_token: &str,
    items: &[String],
) -> String {
    let items: Vec<serde_json::Value> = items
        .iter()
        .map(|item| serde_json::from_str(item).expect("item JSON"))
        .collect();
    serde_json::json!({
        "kind": kind,
        "apiVersion": "v1",
        "metadata": {"resourceVersion": resource_version, "continue": continue_token},
        "items": items,
    })
    .to_string()
}

/// A bookmark object at `resource_version`; `initial_end` marks the end of the initial
/// events of a streaming list.
pub fn bookmark(kind: &str, resource_version: &str, initial_end: bool) -> String {
    let mut metadata = serde_json::json!({"resourceVersion": resource_version});
    if initial_end {
        metadata["annotations"] = serde_json::json!({"k8s.io/initial-events-end": "true"});
    }
    serde_json::json!({"kind": kind, "apiVersion": "v1", "metadata": metadata}).to_string()
}

/// A `Status` object for an `ERROR` watch event.
pub fn status(code: u16, reason: &str) -> String {
    serde_json::json!({
        "kind": "Status",
        "apiVersion": "v1",
        "status": "Failure",
        "reason": reason,
        "message": "the message is never read",
        "code": code,
    })
    .to_string()
}

/// The configuration of most tests: paginated lists, visible priority (no start
/// jitter).
pub fn paginated() -> WatchConfig {
    WatchConfig {
        streaming_list: StreamingList::Never,
        priority: ListPriority::Visible,
        ..WatchConfig::default()
    }
}

/// Watches `resource` in [`NAMESPACE`] over `server`.
pub fn start(server: &FakeApiServer, resource: ResourceSpec, config: WatchConfig) -> WatchStream {
    start_with(
        server,
        resource,
        config,
        Arc::new(ListScheduler::new(MAX_CONCURRENT_LISTS)),
    )
}

/// Like [`start`], with a given scheduler.
pub fn start_with(
    server: &FakeApiServer,
    resource: ResourceSpec,
    config: WatchConfig,
    scheduler: Arc<ListScheduler>,
) -> WatchStream {
    let transport: Arc<dyn ApiTransport> = Arc::new(server.clone());
    watch(
        transport,
        scheduler,
        resource,
        Some(NAMESPACE.to_string()),
        config,
    )
}

/// The next event; panics when the stream ended or nothing came within an hour.
pub async fn next(stream: &mut WatchStream) -> WatchEvent {
    match tokio::time::timeout(EVENT_WAIT, stream.next()).await {
        Ok(Some(event)) => event,
        Ok(None) => panic!("the watch stream ended"),
        Err(_) => panic!("no event within {EVENT_WAIT:?}"),
    }
}

/// The next `count` events, as labels.
pub async fn labels(stream: &mut WatchStream, count: usize) -> Vec<String> {
    let mut labels = Vec::with_capacity(count);
    for _ in 0..count {
        labels.push(label(&next(stream).await));
    }
    labels
}

/// Whether the stream ended (within an hour of virtual time).
pub async fn ended(stream: &mut WatchStream) -> bool {
    matches!(
        tokio::time::timeout(EVENT_WAIT, stream.next()).await,
        Ok(None)
    )
}

/// The `metadata.name` of a raw object.
pub fn name_of(object: &RawObject) -> String {
    let value: serde_json::Value = serde_json::from_str(object.json()).expect("object JSON");
    value["metadata"]["name"]
        .as_str()
        .unwrap_or("?")
        .to_string()
}

/// A short label: `InitApplied(a)`, `Error(watch.relist)`, `Heartbeat`, ...
pub fn label(event: &WatchEvent) -> String {
    match event {
        WatchEvent::InitStarted => "InitStarted".to_string(),
        WatchEvent::InitApplied(object) => format!("InitApplied({})", name_of(object)),
        WatchEvent::InitDone => "InitDone".to_string(),
        WatchEvent::Added(object) => format!("Added({})", name_of(object)),
        WatchEvent::Modified(object) => format!("Modified({})", name_of(object)),
        WatchEvent::Deleted(object) => format!("Deleted({})", name_of(object)),
        WatchEvent::Bookmark => "Bookmark".to_string(),
        WatchEvent::Heartbeat => "Heartbeat".to_string(),
        WatchEvent::Error(failure) => format!("Error({})", failure.code),
    }
}

/// The failure of an `Error` event; panics on any other event.
pub fn failure(event: &WatchEvent) -> &WatchFailure {
    match event {
        WatchEvent::Error(failure) => failure,
        other => panic!("expected an error event, got {}", label(other)),
    }
}
