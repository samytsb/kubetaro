//! Watches, initial lists and targeted metadata GETs.
//!
//! # Use
//!
//! ```no_run
//! # async fn run(transport: std::sync::Arc<dyn kd_core::live::ApiTransport>) {
//! use std::sync::Arc;
//! use futures_util::StreamExt;
//! use kd_core::live::ResourceSpec;
//! use kd_core::watch::{ListScheduler, MAX_CONCURRENT_LISTS, WatchConfig, watch};
//!
//! let scheduler = Arc::new(ListScheduler::new(MAX_CONCURRENT_LISTS));
//! let mut events = watch(
//!     transport,
//!     scheduler,
//!     ResourceSpec::pods(),
//!     Some("payments".to_string()),
//!     WatchConfig::default(),
//! );
//! while let Some(event) = events.next().await {
//!     // event.into_delta(seq, now, kind, namespace) -> Engine::apply_delta
//! #   let _ = event;
//! }
//! # }
//! ```
//!
//! # Origin
//!
//! The watch loop (`watcher.rs`) is adapted from the `watcher` of kube-runtime 5.1.0
//! (`kube-runtime-5.1.0/src/watcher.rs`, Apache-2.0, Copyright the kube-rs
//! contributors). The file keeps the Apache-2.0 header, names its origin and lists the
//! changes; the repository `NOTICE` lists it. Differences: it runs over
//! [`ApiTransport`] (not `kube::Api`), keeps objects as raw JSON
//! ([`crate::live::RawObject`], read through the small [`WatchedObject`] trait), emits
//! [`WatchEvent::Heartbeat`], [`WatchEvent::Bookmark`] and [`WatchEvent::Error`], and
//! uses its own backoff (no `backon` dependency).
//!
//! # Rules
//!
//! - **Requests** are built with `kube::core::Request::new(spec.collection_path(ns))`
//!   (`list` / `watch`, or `list_metadata` / `watch_metadata` for
//!   [`ResourceSpec::metadata_only`]) and carry exactly one `Accept` value.
//! - **Media types**. A metadata LIST sends
//!   [`crate::decode_meta::METADATA_MEDIA_TYPE`] (the list form); a metadata WATCH and
//!   a metadata GET send [`crate::decode_meta::METADATA_OBJECT_MEDIA_TYPE`] (the object
//!   form: a watch streams single objects; this is what kube-core and client-go send,
//!   and the API server cannot turn one watched object into a list). Never a fallback.
//!   Before anything is emitted, every metadata response (LIST, WATCH, GET) checks its
//!   `Content-Type` before reading the body: the metadata form or plain
//!   `application/json` without `as=` (most API server versions do not repeat the `as=`
//!   parameters), never YAML, protobuf or `as=Table`. Then the `kind` proves the form:
//!   a LIST page must be `PartialObjectMetadataList` and each of its items
//!   `PartialObjectMetadata` (all checked before the first item is emitted); a watched
//!   or fetched object must be `PartialObjectMetadata`. A mismatch, or a 406 or 415
//!   answer, ends the stream with a permanent `watch.metadata_unsupported` failure; a
//!   full read is never tried.
//! - **Initial list**: streaming list (`sendInitialEvents=true`,
//!   `resourceVersionMatch=NotOlderThan`, no `resourceVersion`: a consistent read) when
//!   [`StreamingList::Auto`] and the server accepts it, else paginated LIST with `limit`
//!   [`WatchConfig::page_size`] and no `resourceVersion` (quorum read); never
//!   `resourceVersion=0`. A page body over [`WatchConfig::max_page_bytes`] is asked
//!   again with half the `limit` (the `continue` token does not encode it), down to
//!   [`MIN_PAGE_SIZE`]; the smaller limit is kept until the list ends. A 400 or 422 answer to the streaming list, or a streaming
//!   list that ends before its `k8s.io/initial-events-end` bookmark, makes every
//!   watch of the [`ListScheduler`] paginate from then on. A 403 refuses the watch, not
//!   the list: this watch alone asks for its pages. Emits `InitStarted` (once
//!   the first page or the streaming response arrived), one `InitApplied` per item,
//!   `InitDone`. Each LIST page, and the initial phase of a streaming list, holds a
//!   [`ListScheduler`] permit (at most [`MAX_CONCURRENT_LISTS`], visible view first);
//!   background watches start after a small random delay.
//! - **Watch**: `timeoutSeconds` [`WATCH_TIMEOUT_SECONDS`], bookmarks on, and a
//!   client deadline of timeout + [`CLIENT_DEADLINE_MARGIN`] per request, headers and
//!   body included. A watch that sent nothing by the deadline is a half-open
//!   connection: `Error` (`watch.unreachable`), then a resume. A successful resume
//!   from the last `resourceVersion` emits [`WatchEvent::Heartbeat`] (proof of life);
//!   a bookmark emits [`WatchEvent::Bookmark`]. `resourceVersion` lives in the
//!   watcher, never in events.
//! - **Errors** become [`WatchEvent::Error`] with [`crate::live::code_for_status`]
//!   codes, and the stream goes on after [`WatchFailure::retry_in`]: 410 (or an `ERROR`
//!   event with code 410) relists, at once the first time since the last progress
//!   (even after failed reconnections: a restarted server); 429 waits at least
//!   [`crate::live::retry_after`] (clamped to five minutes); 401 and 403 (`rbac.forbidden`) and credentials
//!   failures retry slowly ([`WatchConfig::refusal_retry`], 30 to 60 s); other failures
//!   back off exponentially with jitter (800 ms to 30 s). A 403 lists again rather
//!   than resuming: its scope shows the refusal, and only a complete list makes it live
//!   again. The exception is a 403 on a watch request before any was accepted from the
//!   watch's own list (a user who may list but not watch), even after other failures:
//!   it resumes from that list, and the first resume accepted lists again. A 403 that follows a connection loss (a transport
//!   failure, the deadline, a 5xx) on a watch whose watch request was accepted is first
//!   tried four times fast (1, 2, 4 and 8 s, jittered): a starting API server refuses
//!   for a moment, before its RBAC caches are synced. The fast tries come back only
//!   after a watch request is accepted again (a list alone does not count), so a
//!   refused user never gets more than the slow pace. The first refusal logs a
//!   warning, the next ones until a watch request is accepted again a debug line. A
//!   line longer than
//!   [`WatchConfig::max_line_bytes`] is an error, never an allocation without bound.
//!   Bodies of error responses are never read, and nothing here logs a body, a header
//!   value or a query.
//! - **Targeted GETs** ([`get_metadata`]): one metadata GET; 404 is
//!   [`GetOutcome::Absent`] (the caller stamps "vérifié HH:MM").
//! - **Full GETs** ([`get_object`], the YAML tab of the detail view): one
//!   GET in plain JSON for any kind but Secrets (a Secret is always read with
//!   [`get_metadata`]). The `Content-Type` must be plain
//!   `application/json` and the `kind` of the body the kind of the resource.
//!
//! # Tests
//!
//! Over `crate::live::fake::FakeApiServer` with `#[tokio::test(start_paused = true)]`,
//! in `crates/core/tests/engine/watch_*.rs`.

pub(crate) mod backoff;
pub(crate) mod media;
mod object;
pub(crate) mod request;
mod scheduler;
mod watcher;

use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{Stream, stream};
use http::{StatusCode, header};
use kd_api::Code;
use tokio::time::timeout;

use crate::live::{
    ApiTransport, HasCode, RawObject, ResourceSpec, WatchEvent, WatchFailure, code_for_status,
    retry_after,
};

pub use self::object::WatchedObject;
pub use self::scheduler::{ListPermit, ListPriority, ListScheduler};
pub(crate) use self::watcher::MIN_HEALTHY_WATCH;

/// `timeoutSeconds` of each watch request.
pub const WATCH_TIMEOUT_SECONDS: u32 = 120;

/// Client deadline beyond `timeoutSeconds`.
pub const CLIENT_DEADLINE_MARGIN: Duration = Duration::from_secs(15);

/// Page size of paginated lists.
pub const PAGE_SIZE: u32 = 500;

/// The slow retry of a refusal, before jitter (a retry comes 30 to 60 s later).
pub const REFUSAL_RETRY: Duration = backoff::SLOW_RETRY;

/// Most LIST requests in flight at once.
pub const MAX_CONCURRENT_LISTS: usize = 6;

/// Longest accepted watch line (one event), 16 MiB by default.
pub const MAX_LINE_BYTES: usize = 16 * 1024 * 1024;

/// Largest accepted LIST page body. A larger body is never read in full: the same page
/// is asked again with half the `limit`, down to [`MIN_PAGE_SIZE`], and only then is
/// it a `watch.error`. A namespace of large objects (ConfigMaps or Secrets carrying a
/// 1 MiB `last-applied-configuration`) thus still lists, in smaller pages.
pub const MAX_LIST_PAGE_BYTES: usize = 256 * 1024 * 1024;

/// Smallest `limit` a page is shrunk to after a body over
/// [`WatchConfig::max_page_bytes`] (etcd caps one object at 1.5 MiB, so a page of this
/// many objects always fits).
pub const MIN_PAGE_SIZE: u32 = 10;

/// Largest accepted body of a targeted metadata GET (one object).
const MAX_OBJECT_BYTES: usize = MAX_LINE_BYTES;

/// Client deadline of a targeted metadata GET, headers and body included.
const GET_DEADLINE: Duration = Duration::from_secs(30);

/// The stream of events of one watch. It never ends by itself except after a permanent
/// failure; dropping it stops the watch.
pub type WatchStream = Pin<Box<dyn Stream<Item = WatchEvent> + Send>>;

/// Whether to try a streaming list first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamingList {
    /// Try `sendInitialEvents`, fall back to a paginated LIST when refused.
    Auto,
    /// Always a paginated LIST.
    Never,
}

/// How one watch runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchConfig {
    /// Label selector, if any.
    pub label_selector: Option<String>,
    /// Field selector, if any (Events: `involvedObject.kind=ExternalSecret`,
    /// `type=Warning`).
    pub field_selector: Option<String>,
    /// [`WATCH_TIMEOUT_SECONDS`] by default.
    pub timeout_seconds: u32,
    /// [`CLIENT_DEADLINE_MARGIN`] by default.
    pub deadline_margin: Duration,
    /// [`PAGE_SIZE`] by default.
    pub page_size: u32,
    /// [`StreamingList::Auto`] by default.
    pub streaming_list: StreamingList,
    /// [`MAX_LINE_BYTES`] by default.
    pub max_line_bytes: usize,
    /// Largest LIST page body, [`MAX_LIST_PAGE_BYTES`] by default.
    pub max_page_bytes: usize,
    /// List priority in the [`ListScheduler`].
    pub priority: ListPriority,
    /// The slow retry of a refusal (403, a second 401, credentials that cannot be
    /// obtained), jittered between half of it and all of it: [`REFUSAL_RETRY`] by
    /// default (30 to 60 s).
    pub refusal_retry: Duration,
}

impl Default for WatchConfig {
    fn default() -> Self {
        WatchConfig {
            label_selector: None,
            field_selector: None,
            timeout_seconds: WATCH_TIMEOUT_SECONDS,
            deadline_margin: CLIENT_DEADLINE_MARGIN,
            page_size: PAGE_SIZE,
            streaming_list: StreamingList::Auto,
            max_line_bytes: MAX_LINE_BYTES,
            max_page_bytes: MAX_LIST_PAGE_BYTES,
            priority: ListPriority::Background,
            refusal_retry: REFUSAL_RETRY,
        }
    }
}

/// Starts the watch of `resource` in `namespace` (`None`: cluster-wide).
///
/// Nothing is sent until the stream is polled. The stream ends only after a permanent
/// failure (a metadata-only form refused, or a namespace that cannot go in a URL);
/// dropping it stops the watch and closes its connection.
pub fn watch(
    transport: Arc<dyn ApiTransport>,
    scheduler: Arc<ListScheduler>,
    resource: ResourceSpec,
    namespace: Option<String>,
    config: WatchConfig,
) -> WatchStream {
    let collection = match resource.collection_path(namespace.as_deref()) {
        Ok(collection) => collection,
        Err(error) => {
            tracing::warn!(resource = %resource.plural, %error, "watch not started");
            let failure = WatchFailure {
                code: Code::WatchError,
                http_status: None,
                retry_in: None,
                permanent: true,
            };
            return Box::pin(stream::iter([WatchEvent::Error(failure)]));
        }
    };
    let start_delay = match config.priority {
        ListPriority::Visible => None,
        ListPriority::Background => Some(backoff::random_below(backoff::START_JITTER)),
    };
    let watcher = watcher::Watcher::new(
        transport,
        scheduler,
        resource,
        collection,
        config,
        start_delay,
    );
    Box::pin(stream::unfold(watcher, |mut watcher| async move {
        let event = watcher.next_event().await?;
        Some((event, watcher))
    }))
}

/// The answer of a targeted metadata GET.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GetOutcome {
    /// The object, in `PartialObjectMetadata` form (checked).
    Found(RawObject),
    /// 404: the object does not exist ("absent (404) · vérifié HH:MM").
    Absent,
    /// 403.
    Forbidden,
    /// Anything else (transport error, metadata form refused, server error).
    Failed(WatchFailure),
}

/// One metadata GET of `name` (meant for [`ResourceSpec::metadata_only`]
/// resources, but always a metadata-only read whatever the resource).
///
/// It sends [`crate::decode_meta::METADATA_OBJECT_MEDIA_TYPE`] and checks the
/// `Content-Type` before reading the body (the metadata form or plain JSON without
/// `as=`) and the `kind` (`PartialObjectMetadata`) before returning it; a mismatch, or
/// a 406 or 415 answer, is [`GetOutcome::Failed`] with a permanent
/// `watch.metadata_unsupported`. The whole request has a deadline of 30 s
/// (`watch.unreachable`). `retry_in` is set only from a `Retry-After` header, at most
/// five minutes; the caller decides when to ask again.
pub async fn get_metadata(
    transport: &dyn ApiTransport,
    resource: &ResourceSpec,
    namespace: Option<&str>,
    name: &str,
) -> GetOutcome {
    match timeout(
        GET_DEADLINE,
        get_metadata_unbounded(transport, resource, namespace, name),
    )
    .await
    {
        Ok(outcome) => outcome,
        Err(_) => GetOutcome::Failed(get_failure(Code::WatchUnreachable, None)),
    }
}

/// [`get_metadata`] without its deadline.
async fn get_metadata_unbounded(
    transport: &dyn ApiTransport,
    resource: &ResourceSpec,
    namespace: Option<&str>,
    name: &str,
) -> GetOutcome {
    let built = resource
        .read_path(namespace, name)
        .ok()
        .and(resource.collection_path(namespace).ok())
        .and_then(|collection| request::get_metadata(&collection, name).ok());
    let Some(built) = built else {
        return GetOutcome::Failed(get_failure(Code::ReadFailed, None));
    };
    let response = match transport.send(built).await {
        Ok(response) => response,
        Err(error) => return GetOutcome::Failed(get_failure(error.code(), None)),
    };
    let status = response.status();
    match status {
        StatusCode::NOT_FOUND => return GetOutcome::Absent,
        StatusCode::FORBIDDEN => return GetOutcome::Forbidden,
        _ if media::is_metadata_refusal_status(status) => {
            return GetOutcome::Failed(metadata_refused(Some(status.as_u16())));
        }
        _ if !status.is_success() => {
            let code = code_for_status(status).unwrap_or(Code::ReadFailed);
            let now = jiff::Timestamp::now().as_millisecond();
            let mut failure = get_failure(code, Some(status.as_u16()));
            failure.retry_in = retry_after(response.headers(), now).map(backoff::clamp_retry_after);
            return GetOutcome::Failed(failure);
        }
        _ => {}
    }
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_string();
    if !media::metadata_media_type_ok(&content_type) {
        return GetOutcome::Failed(metadata_refused(None));
    }
    let body = match response.into_body().collect_limited(MAX_OBJECT_BYTES).await {
        Ok(body) => body,
        Err(error) => return GetOutcome::Failed(get_failure(error.code(), None)),
    };
    let Ok(head) = object::ObjectHead::parse(&body) else {
        return GetOutcome::Failed(get_failure(Code::ReadFailed, None));
    };
    if !media::is_metadata_object_kind(head.kind()) {
        return GetOutcome::Failed(metadata_refused(None));
    }
    match serde_json::from_slice(&body) {
        Ok(raw) => GetOutcome::Found(RawObject::new(raw)),
        Err(_) => GetOutcome::Failed(get_failure(Code::ReadFailed, None)),
    }
}

/// One full GET of `name`, in plain JSON (the YAML tab). Never call it for a
/// Secret: its YAML comes from [`get_metadata`].
///
/// It checks the `Content-Type` (plain `application/json`, without `as=`) before
/// reading the body, and the `kind` of the body (the kind of `resource`) before
/// returning it; a mismatch is a `read.failed` failure. A body over `max_bytes` is
/// [`GetOutcome::Failed`] with `detail.too_large`. Same deadline as [`get_metadata`].
pub async fn get_object(
    transport: &dyn ApiTransport,
    resource: &ResourceSpec,
    namespace: Option<&str>,
    name: &str,
    max_bytes: usize,
) -> GetOutcome {
    match timeout(
        GET_DEADLINE,
        get_object_unbounded(transport, resource, namespace, name, max_bytes),
    )
    .await
    {
        Ok(outcome) => outcome,
        Err(_) => GetOutcome::Failed(get_failure(Code::WatchUnreachable, None)),
    }
}

/// [`get_object`] without its deadline.
async fn get_object_unbounded(
    transport: &dyn ApiTransport,
    resource: &ResourceSpec,
    namespace: Option<&str>,
    name: &str,
    max_bytes: usize,
) -> GetOutcome {
    let built = resource
        .read_path(namespace, name)
        .ok()
        .and(resource.collection_path(namespace).ok())
        .and_then(|collection| request::get_object(&collection, name).ok());
    let Some(built) = built else {
        return GetOutcome::Failed(get_failure(Code::ReadFailed, None));
    };
    let response = match transport.send(built).await {
        Ok(response) => response,
        Err(error) => return GetOutcome::Failed(get_failure(error.code(), None)),
    };
    let status = response.status();
    match status {
        StatusCode::NOT_FOUND => return GetOutcome::Absent,
        StatusCode::FORBIDDEN => return GetOutcome::Forbidden,
        _ if !status.is_success() => {
            let code = code_for_status(status).unwrap_or(Code::ReadFailed);
            return GetOutcome::Failed(get_failure(code, Some(status.as_u16())));
        }
        _ => {}
    }
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_string();
    if !media::full_media_type_ok(&content_type) {
        return GetOutcome::Failed(get_failure(Code::ReadFailed, None));
    }
    let body = match response.into_body().collect_limited(max_bytes).await {
        Ok(body) => body,
        Err(crate::live::TransportError::BodyTooLarge { .. }) => {
            return GetOutcome::Failed(get_failure(Code::DetailTooLarge, None));
        }
        Err(error) => return GetOutcome::Failed(get_failure(error.code(), None)),
    };
    let Ok(head) = object::ObjectHead::parse(&body) else {
        return GetOutcome::Failed(get_failure(Code::ReadFailed, None));
    };
    // A kind of the generic browser has no engine name: any kind but a Secret or a
    // list is accepted (a Secret is never read in full).
    let kind_matches = match resource.kind {
        kd_api::Kind::Resource(_) => head
            .kind()
            .is_some_and(|kind| kind != "Secret" && !kind.ends_with("List")),
        kind => head.kind() == Some(kind.as_str()),
    };
    if !kind_matches {
        return GetOutcome::Failed(get_failure(Code::ReadFailed, None));
    }
    match serde_json::from_slice(&body) {
        Ok(raw) => GetOutcome::Found(RawObject::new(raw)),
        Err(_) => GetOutcome::Failed(get_failure(Code::ReadFailed, None)),
    }
}

/// A non-permanent failure of a GET.
fn get_failure(code: Code, http_status: Option<u16>) -> WatchFailure {
    WatchFailure {
        code,
        http_status,
        retry_in: None,
        permanent: false,
    }
}

/// The permanent failure of a metadata form refused by the server, with the
/// HTTP status when the refusal was one (406 or 415).
fn metadata_refused(http_status: Option<u16>) -> WatchFailure {
    WatchFailure {
        code: Code::WatchMetadataUnsupported,
        http_status,
        retry_in: None,
        permanent: true,
    }
}
