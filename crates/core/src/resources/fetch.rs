//! The live side of the generic browser: list and watch one kind in `Table` format, GET
//! one object for the detail, list its Events.
//!
//! # The table loop ([`run_table`])
//!
//! 1. LIST in pages of [`KIND_PAGE_SIZE`] with `Accept: application/json;as=Table;
//!    v=v1;g=meta.k8s.io` and `includeObject=Metadata` (`Object` for a kind whose hook
//!    reads columns from `status`, the Certificates of cert-manager). A 406 (or an
//!    answer that is not a `Table`) switches to the fallback: the metadata list form,
//!    with the name and age columns only, as kubectl does.
//! 2. More than [`WATCH_ROW_LIMIT`] rows (or a kind without `watch`): a snapshot, up to
//!    [`SNAPSHOT_ROW_LIMIT`] rows, listed again on "Rafraîchir" only.
//! 3. Else a WATCH from the resource version of the list, in the same form; a watch
//!    event holds a one-row `Table` (its columns may be absent: the last ones stay). A
//!    410 relists; a 403 is a limited view (the list is tried again every minute);
//!    other failures back off (1 s to 30 s), and so does a watch closed at once; the
//!    failure goes when a watch opens.
//!
//! The releases of Helm are not a resource of the cluster: their table and their detail
//! come from [`crate::helm`], which reads the labels of its Secrets.
//!
//! Every answer goes to the caller as a [`KindFeed`]; nothing is stored or logged
//! (no body, no header value, no query).

use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http::{HeaderValue, StatusCode, header};
use kd_api::Code;
use kd_api::codes::param;
use kd_api::detail::{DetailEvent, DetailEventType};
use kd_api::resources::{
    KIND_PAGE_SIZE, KindMode, KindStatus, ResourceKind, SNAPSHOT_ROW_LIMIT, WATCH_ROW_LIMIT,
};
use kd_api::{Kind, ObjectKey, Params};
use kube_core::Request;
use kube_core::params::{ListParams, WatchParams};
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::Notify;
use tokio::time::Instant;

use super::browser::KindFeed;
use super::sanitize::sanitize_object;
use super::table::{
    TableConverter, TablePage, TableWatchEvent, parse_metadata_list, parse_table_with,
    parse_watch_line_with,
};
use crate::decode_meta::{METADATA_MEDIA_TYPE, METADATA_OBJECT_MEDIA_TYPE};
use crate::live::{ApiRequest, ApiTransport, HasCode, ResourceSpec, code_for_status, params_of};
use crate::model::time::parse_rfc3339_millis;
use crate::watch::{GetOutcome, MIN_HEALTHY_WATCH, get_metadata, get_object};

/// `Accept` of the lists and watches of the generic browser.
pub const TABLE_MEDIA_TYPE: &str = "application/json;as=Table;v=v1;g=meta.k8s.io";

/// `timeoutSeconds` of a watch of the generic browser.
const WATCH_TIMEOUT_SECONDS: u32 = 300;

/// Client deadline beyond `timeoutSeconds`.
const WATCH_DEADLINE_MARGIN: Duration = Duration::from_secs(15);

/// Largest LIST page body (500 rows of cells and metadata).
const MAX_PAGE_BYTES: usize = 64 * 1024 * 1024;

/// Longest watch line.
const MAX_LINE_BYTES: usize = 16 * 1024 * 1024;

/// Largest object read for the detail.
const MAX_OBJECT_BYTES: usize = 8 * 1024 * 1024;

/// Deadline of one LIST page or one GET.
const REQUEST_DEADLINE: Duration = Duration::from_secs(30);

/// Wait before listing again after a 403.
const FORBIDDEN_RETRY: Duration = Duration::from_secs(60);

/// First backoff after a failure.
const MIN_BACKOFF: Duration = Duration::from_secs(1);

/// Longest backoff after a failure.
const MAX_BACKOFF: Duration = Duration::from_secs(30);

/// Most Events shown in the "Événements" tab.
const MAX_EVENTS: usize = 20;

/// The resource of a kind of the generic browser.
pub fn resource_spec(kind: &ResourceKind) -> ResourceSpec {
    ResourceSpec {
        kind: kind.kind,
        group: kind.group.clone(),
        version: kind.version.clone(),
        plural: kind.plural.clone(),
        namespaced: kind.namespaced,
        metadata_only: kind.is_secret(),
    }
}

/// How a LIST ended.
enum Listed {
    /// Every page was read.
    Done {
        count: usize,
        resource_version: Option<String>,
        truncated: bool,
    },
    /// 403.
    Forbidden,
    /// Another failure.
    Failed(Code),
}

/// How a WATCH ended.
enum Watched {
    /// The server closed it. Not `healthy` when it did so at once and without an event (a
    /// server or a proxy that closes every watch): the next one waits for the backoff.
    Closed { healthy: bool },
    /// 410: list again.
    Relist,
    /// 403.
    Forbidden,
    /// Another failure: resume after a backoff.
    Failed(Code),
    /// "Rafraîchir": list again.
    Refresh,
}

/// What a WATCH leaves to the next one of the same list.
struct Resume {
    /// The last resource version seen.
    version: Option<String>,
    /// The wait before the next try, when one is needed.
    backoff: Duration,
    /// Whether the last status sent is a failure.
    failed: bool,
}

impl Resume {
    /// Takes the version of an event, when it has one.
    fn saw(&mut self, version: Option<String>) {
        if version.is_some() {
            self.version = version;
        }
    }
}

/// Lists, then watches (or snapshots) `kind` in `namespace` forever; each answer goes
/// to `sink`. Stop it by dropping (aborting) the task that runs it. `refresh` lists
/// again ("Rafraîchir").
pub async fn run_table<F>(
    transport: Arc<dyn ApiTransport>,
    kind: ResourceKind,
    namespace: Option<String>,
    mut sink: F,
    refresh: Arc<Notify>,
) where
    F: FnMut(KindFeed) + Send,
{
    if crate::helm::is_releases(&kind) {
        return crate::helm::run_releases(transport, kind, namespace, sink, refresh).await;
    }
    let spec = resource_spec(&kind);
    let namespace = namespace.filter(|_| kind.namespaced);
    let Ok(collection) = spec.collection_path(namespace.as_deref()) else {
        sink(KindFeed::Status(KindStatus::Failed {
            code: Code::WatchError,
        }));
        return;
    };
    let mut converter = TableConverter::new(kind.clone());
    let mut backoff = MIN_BACKOFF;
    loop {
        sink(KindFeed::ListStarted);
        match list_all(&*transport, &collection, &mut converter, &mut sink).await {
            Listed::Forbidden => {
                sink(KindFeed::Status(KindStatus::Forbidden {
                    verb: "list".to_string(),
                }));
                wait_or_refresh(FORBIDDEN_RETRY, &refresh).await;
                continue;
            }
            Listed::Failed(code) => {
                sink(KindFeed::Status(KindStatus::Failed { code }));
                wait_or_refresh(backoff, &refresh).await;
                backoff = (backoff * 2).min(MAX_BACKOFF);
                continue;
            }
            Listed::Done {
                count,
                resource_version,
                truncated,
            } => {
                backoff = MIN_BACKOFF;
                if count > WATCH_ROW_LIMIT || truncated || !kind.can_watch {
                    let taken_at = jiff::Timestamp::now().as_millisecond();
                    sink(KindFeed::ListDone {
                        mode: KindMode::Snapshot {
                            taken_at,
                            truncated,
                        },
                    });
                    refresh.notified().await;
                    continue;
                }
                sink(KindFeed::ListDone {
                    mode: KindMode::Watching,
                });
                let mut resume = Resume {
                    version: resource_version,
                    backoff: MIN_BACKOFF,
                    failed: false,
                };
                loop {
                    let watched = tokio::select! {
                        watched = watch_once(&*transport, &collection, &mut converter, &mut resume, &mut sink) => watched,
                        () = refresh.notified() => Watched::Refresh,
                    };
                    match watched {
                        Watched::Closed { healthy: true } => {
                            resume.backoff = MIN_BACKOFF;
                            continue;
                        }
                        Watched::Closed { healthy: false } => {}
                        Watched::Relist | Watched::Refresh => break,
                        Watched::Forbidden => {
                            sink(KindFeed::Status(KindStatus::Forbidden {
                                verb: "watch".to_string(),
                            }));
                            wait_or_refresh(FORBIDDEN_RETRY, &refresh).await;
                            break;
                        }
                        Watched::Failed(code) => {
                            sink(KindFeed::Status(KindStatus::Failed { code }));
                            resume.failed = true;
                        }
                    }
                    if wait_or_refresh(resume.backoff, &refresh).await {
                        break;
                    }
                    resume.backoff = (resume.backoff * 2).min(MAX_BACKOFF);
                }
            }
        }
    }
}

/// Waits for `delay`, or for "Rafraîchir": whether it came.
async fn wait_or_refresh(delay: Duration, refresh: &Notify) -> bool {
    tokio::select! {
        () = tokio::time::sleep(delay) => false,
        () = refresh.notified() => true,
    }
}

/// Every page of the list (at most [`SNAPSHOT_ROW_LIMIT`] rows).
async fn list_all<F: FnMut(KindFeed)>(
    transport: &dyn ApiTransport,
    collection: &str,
    converter: &mut TableConverter,
    sink: &mut F,
) -> Listed {
    let mut continue_token: Option<String> = None;
    let mut count = 0usize;
    let mut resource_version = None;
    loop {
        let accept = if converter.is_fallback() {
            METADATA_MEDIA_TYPE
        } else {
            TABLE_MEDIA_TYPE
        };
        let status = converter.status_columns();
        let Ok(request) = list_request(
            collection,
            continue_token.clone(),
            accept,
            include_object(status),
        ) else {
            return Listed::Failed(Code::WatchError);
        };
        let page = match exchange(transport, request).await {
            Ok(body) => {
                let parsed = if converter.is_fallback() {
                    parse_metadata_list(&body)
                } else {
                    parse_table_with(&body, status)
                };
                match parsed {
                    Ok(page) => page,
                    Err(_) if !converter.is_fallback() && continue_token.is_none() => {
                        // Not a `Table` (an API that ignores `as=Table`): fallback.
                        fall_back(converter, sink);
                        continue;
                    }
                    Err(_) => return Listed::Failed(Code::WatchError),
                }
            }
            Err(Failure::Status(StatusCode::NOT_ACCEPTABLE))
                if !converter.is_fallback() && continue_token.is_none() =>
            {
                fall_back(converter, sink);
                continue;
            }
            Err(Failure::Status(StatusCode::FORBIDDEN)) => return Listed::Forbidden,
            Err(failure) => return Listed::Failed(failure.code()),
        };
        take_columns(converter, &page, sink);
        converter.set_now(jiff::Timestamp::now().as_millisecond());
        let rows = converter.rows(&page);
        count += rows.len();
        sink(KindFeed::Rows(rows));
        resource_version = page.resource_version.clone().or(resource_version);
        match page.continue_token {
            Some(token) if count < SNAPSHOT_ROW_LIMIT => continue_token = Some(token),
            Some(_) => {
                return Listed::Done {
                    count,
                    resource_version,
                    truncated: true,
                };
            }
            None => {
                return Listed::Done {
                    count,
                    resource_version,
                    truncated: false,
                };
            }
        }
    }
}

/// Switches to the 406 fallback and says so.
fn fall_back<F: FnMut(KindFeed)>(converter: &mut TableConverter, sink: &mut F) {
    converter.use_fallback();
    sink(KindFeed::Columns {
        columns: converter.columns().to_vec(),
        primary: converter.primary_columns(),
        table_format: false,
    });
}

/// Takes the columns of a page, when it has some and they changed.
fn take_columns<F: FnMut(KindFeed)>(
    converter: &mut TableConverter,
    page: &TablePage,
    sink: &mut F,
) {
    if converter.is_fallback() {
        return;
    }
    if let Some(columns) = &page.columns
        && converter.set_columns(columns.clone())
    {
        sink(KindFeed::Columns {
            columns: converter.columns().to_vec(),
            primary: converter.primary_columns(),
            table_format: true,
        });
    }
}

/// One watch request from the version of `resume`, read until it ends.
async fn watch_once<F: FnMut(KindFeed)>(
    transport: &dyn ApiTransport,
    collection: &str,
    converter: &mut TableConverter,
    resume: &mut Resume,
    sink: &mut F,
) -> Watched {
    let fallback = converter.is_fallback();
    let accept = if fallback {
        METADATA_OBJECT_MEDIA_TYPE
    } else {
        TABLE_MEDIA_TYPE
    };
    let status_columns = converter.status_columns();
    let Ok(request) = watch_request(
        collection,
        resume.version.as_deref(),
        accept,
        include_object(status_columns),
    ) else {
        return Watched::Failed(Code::WatchError);
    };
    let deadline = Duration::from_secs(u64::from(WATCH_TIMEOUT_SECONDS)) + WATCH_DEADLINE_MARGIN;
    let response = match tokio::time::timeout(REQUEST_DEADLINE, transport.send(request)).await {
        Ok(Ok(response)) => response,
        Ok(Err(error)) => return Watched::Failed(error.code()),
        Err(_) => return Watched::Failed(Code::WatchUnreachable),
    };
    let status = response.status();
    match status {
        StatusCode::GONE => return Watched::Relist,
        StatusCode::FORBIDDEN => return Watched::Forbidden,
        _ if !status.is_success() => {
            let code = code_for_status(status).unwrap_or(Code::WatchError);
            return Watched::Failed(code);
        }
        _ => {}
    }
    if std::mem::take(&mut resume.failed) {
        sink(KindFeed::Status(KindStatus::Ok));
    }
    let opened_at = Instant::now();
    let mut body = response.into_body();
    let mut saw_event = false;
    loop {
        let line = match tokio::time::timeout(deadline, body.next_line(MAX_LINE_BYTES)).await {
            Ok(Some(Ok(line))) => line,
            Ok(Some(Err(error))) => return Watched::Failed(error.code()),
            Ok(None) => {
                return Watched::Closed {
                    healthy: saw_event || opened_at.elapsed() >= MIN_HEALTHY_WATCH,
                };
            }
            Err(_) => return Watched::Failed(Code::WatchUnreachable),
        };
        let Ok(event) = parse_watch_line_with(&line, fallback, status_columns) else {
            continue;
        };
        if !matches!(event, TableWatchEvent::Error { .. }) {
            saw_event = true;
            resume.backoff = MIN_BACKOFF;
        }
        match event {
            TableWatchEvent::Upsert(page) => {
                take_columns(converter, &page, sink);
                resume.saw(page.resource_version.clone());
                converter.set_now(jiff::Timestamp::now().as_millisecond());
                for row in converter.rows(&page) {
                    sink(KindFeed::Upsert(Box::new(row)));
                }
            }
            TableWatchEvent::Delete(page) => {
                resume.saw(page.resource_version.clone());
                for row in &page.rows {
                    sink(KindFeed::Delete(converter.key_of(&row.meta)));
                }
            }
            TableWatchEvent::Bookmark { resource_version } => resume.saw(resource_version),
            TableWatchEvent::Error { code: 410 } => return Watched::Relist,
            TableWatchEvent::Error { code } => {
                let code = StatusCode::from_u16(code)
                    .ok()
                    .and_then(code_for_status)
                    .unwrap_or(Code::WatchError);
                return Watched::Failed(code);
            }
        }
    }
}

/// `includeObject` of the `Table` requests of a kind: the full objects when its hook
/// reads columns from `status`, else the metadata.
fn include_object(status: &[crate::kinds::StatusColumn]) -> &'static str {
    if status.is_empty() {
        "Metadata"
    } else {
        "Object"
    }
}

/// A LIST page request.
fn list_request(
    collection: &str,
    continue_token: Option<String>,
    accept: &'static str,
    include: &'static str,
) -> Result<ApiRequest, ()> {
    let params = ListParams {
        limit: Some(KIND_PAGE_SIZE),
        continue_token,
        ..ListParams::default()
    };
    let mut request = Request::new(collection).list(&params).map_err(|_| ())?;
    finish(&mut request, accept, include, &[])?;
    Ok(request)
}

/// A WATCH request from `resource_version`.
fn watch_request(
    collection: &str,
    resource_version: Option<&str>,
    accept: &'static str,
    include: &'static str,
) -> Result<ApiRequest, ()> {
    let params = WatchParams {
        timeout: Some(WATCH_TIMEOUT_SECONDS),
        bookmarks: true,
        ..WatchParams::default()
    };
    let mut request = Request::new(collection)
        .watch(&params, resource_version.unwrap_or("0"))
        .map_err(|_| ())?;
    let drop_version = resource_version.is_none();
    finish(
        &mut request,
        accept,
        include,
        &[("resourceVersion=", drop_version)],
    )?;
    Ok(request)
}

/// Sets the single `Accept`, adds `includeObject` (`Metadata` or `Object`) to a `Table`
/// request, drops empty query pairs and the pairs asked.
fn finish(
    request: &mut ApiRequest,
    accept: &'static str,
    include: &'static str,
    drop: &[(&str, bool)],
) -> Result<(), ()> {
    request
        .headers_mut()
        .insert(header::ACCEPT, HeaderValue::from_static(accept));
    request.headers_mut().remove(header::CONTENT_TYPE);
    let uri = request.uri();
    let mut pairs: Vec<String> = uri
        .query()
        .unwrap_or_default()
        .split('&')
        .filter(|pair| !pair.is_empty())
        .filter(|pair| {
            !drop
                .iter()
                .any(|(prefix, dropped)| *dropped && pair.starts_with(prefix))
        })
        .map(str::to_string)
        .collect();
    if accept == TABLE_MEDIA_TYPE {
        pairs.push(format!("includeObject={include}"));
    }
    let rebuilt = if pairs.is_empty() {
        uri.path().to_string()
    } else {
        format!("{}?{}", uri.path(), pairs.join("&"))
    };
    *request.uri_mut() = rebuilt.parse().map_err(|_| ())?;
    Ok(())
}

/// What went wrong with one request.
enum Failure {
    /// A non-success status.
    Status(StatusCode),
    /// Below HTTP, or the deadline.
    Code(Code),
}

impl Failure {
    fn code(&self) -> Code {
        match self {
            Failure::Status(status) => code_for_status(*status).unwrap_or(Code::WatchError),
            Failure::Code(code) => *code,
        }
    }
}

/// Sends a request and reads the body of a success, within [`REQUEST_DEADLINE`].
async fn exchange(transport: &dyn ApiTransport, request: ApiRequest) -> Result<Bytes, Failure> {
    let read = async {
        let response = transport
            .send(request)
            .await
            .map_err(|error| Failure::Code(error.code()))?;
        let status = response.status();
        if !status.is_success() {
            return Err(Failure::Status(status));
        }
        response
            .into_body()
            .collect_limited(MAX_PAGE_BYTES)
            .await
            .map_err(|error| Failure::Code(error.code()))
    };
    tokio::time::timeout(REQUEST_DEADLINE, read)
        .await
        .unwrap_or(Err(Failure::Code(Code::WatchUnreachable)))
}

// ---------------------------------------------------------------- detail

/// The answer of the GET of one object of the generic browser.
#[derive(Debug, Clone, PartialEq)]
pub enum ObjectOutcome {
    /// The object, sanitized ([`sanitize_object`]); a Secret in metadata form only.
    Found(Value),
    /// 404.
    Absent,
    /// 403, with the `rbac.forbidden` parameters.
    Forbidden(Params),
    /// Another failure.
    Failed(Code),
}

/// GETs one object for the detail: a Secret with a metadata-only GET,
/// any other kind with a plain GET; the body is sanitized at once.
pub async fn fetch_object(
    transport: &dyn ApiTransport,
    kind: &ResourceKind,
    key: &ObjectKey,
) -> ObjectOutcome {
    if crate::helm::is_releases(kind) {
        return crate::helm::fetch_release(transport, key).await;
    }
    if crate::kinds::tells_secrets_found(&kind.group, &kind.plural) {
        // The app does not list the kind: nothing asks for one, and nothing gets it.
        return ObjectOutcome::Failed(Code::WatchError);
    }
    let spec = resource_spec(kind);
    let namespace = key.namespace.as_deref().filter(|_| kind.namespaced);
    let metadata_only = kind.is_secret() || key.kind == Kind::Secret;
    let outcome = if metadata_only {
        get_metadata(transport, &spec, namespace, &key.name).await
    } else {
        get_object(transport, &spec, namespace, &key.name, MAX_OBJECT_BYTES).await
    };
    match outcome {
        GetOutcome::Found(raw) => match serde_json::from_str::<Value>(raw.json()) {
            Ok(mut object) => {
                drop(raw);
                sanitize_object(&mut object, metadata_only);
                ObjectOutcome::Found(object)
            }
            Err(_) => ObjectOutcome::Failed(Code::WatchError),
        },
        GetOutcome::Absent => ObjectOutcome::Absent,
        GetOutcome::Forbidden => ObjectOutcome::Forbidden(params_of([
            (param::VERB, Some("get".to_string())),
            (param::RESOURCE, Some(kind.plural.clone())),
            (param::NAMESPACE, key.namespace.clone()),
        ])),
        GetOutcome::Failed(failure) => ObjectOutcome::Failed(failure.code),
    }
}

/// Lists the Events about one object (`fieldSelector=involvedObject.uid=<uid>`), newest
/// first, at most 20. A failure gives no Event.
pub async fn fetch_events(
    transport: &dyn ApiTransport,
    uid: &str,
    namespace: Option<&str>,
) -> Vec<DetailEvent> {
    let spec = ResourceSpec::events();
    let Ok(collection) = spec.collection_path(namespace) else {
        return Vec::new();
    };
    let params = ListParams {
        field_selector: Some(format!("involvedObject.uid={uid}")),
        limit: Some(100),
        ..ListParams::default()
    };
    let Ok(mut request) = Request::new(&collection).list(&params) else {
        return Vec::new();
    };
    if finish(&mut request, "application/json", "Metadata", &[]).is_err() {
        return Vec::new();
    }
    match exchange(transport, request).await {
        Ok(body) => parse_event_list(&body),
        Err(_) => Vec::new(),
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WireEventList {
    items: Vec<WireEvent>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct WireEvent {
    #[serde(rename = "type")]
    event_type: Option<String>,
    reason: Option<String>,
    message: Option<String>,
    count: Option<u32>,
    first_timestamp: Option<String>,
    last_timestamp: Option<String>,
    event_time: Option<String>,
    series: Option<WireSeries>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct WireSeries {
    count: Option<u32>,
    last_observed_time: Option<String>,
}

/// The Events of an `EventList`, newest first, at most 20 (messages sanitized).
pub fn parse_event_list(body: &[u8]) -> Vec<DetailEvent> {
    let Ok(list) = serde_json::from_slice::<WireEventList>(body) else {
        return Vec::new();
    };
    let time = |text: &Option<String>| {
        text.as_deref()
            .and_then(|text| parse_rfc3339_millis(text).ok())
    };
    let mut events: Vec<DetailEvent> = list
        .items
        .into_iter()
        .map(|event| {
            let first_at = time(&event.first_timestamp).or(time(&event.event_time));
            let last_at = event
                .series
                .as_ref()
                .and_then(|series| time(&series.last_observed_time))
                .or(time(&event.last_timestamp))
                .or(first_at);
            DetailEvent {
                event_type: match event.event_type.as_deref() {
                    Some("Normal") | None => DetailEventType::Normal,
                    Some("Warning") => DetailEventType::Warning,
                    Some(other) => DetailEventType::Other(safe(other)),
                },
                reason: event.reason.as_deref().map(safe),
                message: event.message.as_deref().map(safe),
                count: event
                    .series
                    .and_then(|series| series.count)
                    .or(event.count)
                    .unwrap_or(1),
                first_at,
                last_at,
            }
        })
        .collect();
    events.sort_by_key(|event| std::cmp::Reverse(event.last_at));
    events.truncate(MAX_EVENTS);
    events
}

fn safe(text: &str) -> String {
    kd_api::text::display_safe(text).into_owned()
}
