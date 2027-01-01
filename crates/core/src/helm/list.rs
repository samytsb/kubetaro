//! The list and the history of the releases, from the labels of the Secrets of Helm.
//!
//! - One release is one row, built from the latest of its revisions; its
//!   `resource_version` is a fingerprint of the versions of all its Secrets, so that any
//!   change of any revision changes the row.
//! - A Secret counts when Helm wrote it: the label `owner=helm`, the labels `name` and
//!   `version`, and the name they make (`sh.helm.release.v1.<name>.v<version>`).
//! - More than [`WATCH_ROW_LIMIT`] releases is a snapshot, listed again on request only;
//!   the list stops at [`SNAPSHOT_ROW_LIMIT`] revisions.

use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use http::{StatusCode, header};
use kd_api::codes::param;
use kd_api::helm::{
    MAX_REVISIONS, ReleaseRevision, ReleaseSummary, columns, release_key, releases,
};
use kd_api::resources::{
    CellValue, ColumnDef, ColumnType, GenericRow, KindMode, KindStatus, ResourceKind,
    SNAPSHOT_ROW_LIMIT, WATCH_ROW_LIMIT,
};
use kd_api::text::display_safe;
use kd_api::view::ListView;
use kd_api::{Code, Kind, ObjectKey, UnixMillis};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::Notify;

use super::secret_name;
use crate::kinds::{RowCells, enricher_for};
use crate::live::{
    ApiTransport, HasCode, ResourceSpec, WatchEvent, WatchFailure, code_for_status, params_of,
};
use crate::model::time::parse_rfc3339_millis;
use crate::resources::{KindFeed, ObjectOutcome};
use crate::watch::{
    ListPriority, ListScheduler, StreamingList, WatchConfig, WatchStream, media, request, watch,
};

/// The Secrets of Helm.
const OWNER_SELECTOR: &str = "owner=helm";

/// Largest answer of the list of the revisions of one release (labels only).
const MAX_HISTORY_BYTES: usize = 16 * 1024 * 1024;

/// Most revisions read for one history.
const MAX_HISTORY_READ: usize = 5_000;

/// Deadline of the read of one history.
const HISTORY_DEADLINE: Duration = Duration::from_secs(30);

// ---------------------------------------------------------------- one Secret

/// The metadata of one Secret of Helm: every other field is skipped.
#[derive(Debug, Default, Deserialize)]
struct SecretMeta {
    #[serde(default)]
    metadata: Meta,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Meta {
    name: String,
    namespace: Option<String>,
    resource_version: Option<String>,
    creation_timestamp: Option<String>,
    labels: BTreeMap<String, String>,
}

/// One revision, as the labels of its Secret say it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Revision {
    /// The namespace and the name of its release.
    release: (String, String),
    number: u32,
    status: String,
    updated_at: Option<UnixMillis>,
    resource_version: Option<String>,
    /// The labels a user added to the release (`helm install --labels`).
    labels: Vec<(String, String)>,
}

/// The labels Helm writes itself.
const HELM_LABELS: [&str; 6] = [
    "name",
    "owner",
    "status",
    "version",
    "createdAt",
    "modifiedAt",
];

impl Revision {
    /// The revision a Secret holds; `None` when Helm did not write it.
    fn of(meta: Meta) -> Option<Revision> {
        let label = |name: &str| meta.labels.get(name).map(String::as_str);
        if label("owner") != Some("helm") {
            return None;
        }
        let name = label("name").filter(|name| !name.is_empty())?.to_string();
        let number: u32 = label("version")?
            .parse()
            .ok()
            .filter(|number| *number > 0)?;
        if meta.name != secret_name(&name, number) {
            return None;
        }
        let safe = |text: &str| display_safe(text).into_owned();
        Some(Revision {
            release: (meta.namespace.clone()?, name),
            number,
            status: label("status").map_or_else(|| "unknown".to_string(), safe),
            updated_at: meta
                .creation_timestamp
                .as_deref()
                .and_then(|text| parse_rfc3339_millis(text).ok()),
            resource_version: meta.resource_version.clone(),
            labels: meta
                .labels
                .iter()
                .filter(|(key, _)| !HELM_LABELS.contains(&key.as_str()))
                .map(|(key, value)| (safe(key), safe(value)))
                .collect(),
        })
    }

    fn parse(json: &str) -> Option<Revision> {
        serde_json::from_str::<SecretMeta>(json)
            .ok()
            .and_then(|secret| Revision::of(secret.metadata))
    }
}

// ---------------------------------------------------------------- the releases

/// The releases of a list, by namespace and name, each with its revisions by number.
pub(super) struct Releases {
    kind: ResourceKind,
    columns: Vec<ColumnDef>,
    held: BTreeMap<(String, String), BTreeMap<u32, Revision>>,
    /// The number of revisions held.
    revisions: usize,
}

impl Releases {
    pub(super) fn new(kind: ResourceKind) -> Self {
        Releases {
            kind,
            columns: release_columns(),
            held: BTreeMap::new(),
            revisions: 0,
        }
    }

    fn put(&mut self, revision: Revision) {
        let release = self.held.entry(revision.release.clone()).or_default();
        if release.insert(revision.number, revision).is_none() {
            self.revisions += 1;
        }
    }

    fn remove(&mut self, revision: &Revision) {
        let Some(release) = self.held.get_mut(&revision.release) else {
            return;
        };
        if release.remove(&revision.number).is_some() {
            self.revisions -= 1;
        }
        if release.is_empty() {
            self.held.remove(&revision.release);
        }
    }

    /// What the table shows of a release now: its row, or its end.
    fn news(&self, release: &(String, String), now: UnixMillis) -> KindFeed {
        match self.held.get(release).and_then(|held| self.row(held, now)) {
            Some(row) => KindFeed::Upsert(Box::new(row)),
            None => KindFeed::Delete(release_key(&release.0, &release.1)),
        }
    }

    fn rows(&self, now: UnixMillis) -> Vec<GenericRow> {
        self.held
            .values()
            .filter_map(|revisions| self.row(revisions, now))
            .collect()
    }

    /// The row of a release, from its latest revision.
    fn row(&self, revisions: &BTreeMap<u32, Revision>, now: UnixMillis) -> Option<GenericRow> {
        let latest = revisions.values().next_back()?;
        let cells = vec![
            CellValue::Text(display_safe(&latest.release.1).into_owned()),
            CellValue::Text(latest.status.clone()),
            CellValue::Integer(i64::from(latest.number)),
            latest.updated_at.map_or(CellValue::Empty, CellValue::Date),
        ];
        let row_cells = RowCells {
            columns: &self.columns,
            cells: &cells,
            now: Some(now),
        };
        let hooks = enricher_for(&self.kind);
        let severity = hooks.severity(&self.kind, row_cells);
        let marks = hooks.view_marks(&self.kind, row_cells, severity);
        Some(GenericRow {
            key: release_key(&latest.release.0, &latest.release.1),
            // Not an object of the cluster: no uid, so nothing can write to it.
            uid: None,
            resource_version: Some(fingerprint(revisions.values())),
            primary_cells: u16::try_from(cells.len()).unwrap_or(u16::MAX),
            cells,
            created_at: None,
            deleting_at: None,
            severity,
            marks,
            labels: latest.labels.clone(),
            owners: Vec::new(),
            volume: None,
            meters: Default::default(),
            deleted: false,
        })
    }
}

/// The columns of the list.
fn release_columns() -> Vec<ColumnDef> {
    let column = |name: &str, column_type: ColumnType, format: &str| ColumnDef {
        name: name.to_string(),
        column_type,
        format: format.to_string(),
        priority: 0,
    };
    vec![
        column(columns::NAME, ColumnType::String, "name"),
        column(columns::STATUS, ColumnType::String, ""),
        column(columns::REVISION, ColumnType::Integer, ""),
        column(columns::UPDATED, ColumnType::Date, ""),
    ]
}

/// One text that changes when any of `revisions` does.
fn fingerprint<'a>(revisions: impl Iterator<Item = &'a Revision>) -> String {
    let mut hasher = DefaultHasher::new();
    for revision in revisions {
        (revision.number, &revision.resource_version).hash(&mut hasher);
    }
    format!("{:016x}", hasher.finish())
}

// ---------------------------------------------------------------- the table

/// Lists, then watches the releases of `namespace` (`None`: every namespace) forever,
/// from the metadata of the Secrets of Helm; each answer goes to `sink`, as
/// [`crate::resources::run_table`] does for any kind. `refresh` lists again.
pub async fn run_releases<F>(
    transport: Arc<dyn ApiTransport>,
    kind: ResourceKind,
    namespace: Option<String>,
    mut sink: F,
    refresh: Arc<Notify>,
) where
    F: FnMut(KindFeed) + Send,
{
    loop {
        let events = watch(
            Arc::clone(&transport),
            Arc::new(ListScheduler::new(1)),
            ResourceSpec::secrets_metadata(),
            namespace.clone(),
            WatchConfig {
                label_selector: Some(OWNER_SELECTOR.to_string()),
                streaming_list: StreamingList::Never,
                priority: ListPriority::Visible,
                ..WatchConfig::default()
            },
        );
        let clock = || jiff::Timestamp::now().as_millisecond();
        let held = Releases::new(kind.clone());
        follow(events, held, clock, &mut sink, &refresh).await;
    }
}

/// Follows one watch until a new list is asked for. `clock` is the time of each event.
pub(super) async fn follow<F>(
    mut events: WatchStream,
    mut held: Releases,
    mut clock: impl FnMut() -> UnixMillis + Send,
    sink: &mut F,
    refresh: &Notify,
) where
    F: FnMut(KindFeed) + Send,
{
    // Whether a list ended (a refusal then concerns the watch), and whether the last
    // news was a failure.
    let mut listed = false;
    let mut failed = false;
    loop {
        let event = tokio::select! {
            event = events.next() => event,
            () = refresh.notified() => return,
        };
        let now = clock();
        if failed && !matches!(event, Some(WatchEvent::Error(_)) | None) {
            failed = false;
            sink(KindFeed::Status(KindStatus::Ok));
        }
        match event {
            Some(WatchEvent::InitStarted) => {
                listed = false;
                held = Releases::new(held.kind);
                sink(KindFeed::ListStarted);
                sink(KindFeed::Columns {
                    columns: held.columns.clone(),
                    primary: held.columns.len(),
                    table_format: true,
                });
            }
            Some(WatchEvent::InitApplied(object)) => {
                if let Some(revision) = Revision::parse(object.json()) {
                    held.put(revision);
                }
                if held.revisions >= SNAPSHOT_ROW_LIMIT {
                    return snapshot(events, &held, true, now, sink, refresh).await;
                }
            }
            Some(WatchEvent::InitDone) => {
                if held.held.len() > WATCH_ROW_LIMIT {
                    return snapshot(events, &held, false, now, sink, refresh).await;
                }
                listed = true;
                sink(KindFeed::Rows(held.rows(now)));
                sink(KindFeed::ListDone {
                    mode: KindMode::Watching,
                });
            }
            Some(WatchEvent::Added(object) | WatchEvent::Modified(object)) => {
                if let Some(revision) = Revision::parse(object.json()) {
                    let release = revision.release.clone();
                    held.put(revision);
                    sink(held.news(&release, now));
                }
            }
            Some(WatchEvent::Deleted(object)) => {
                if let Some(revision) = Revision::parse(object.json()) {
                    held.remove(&revision);
                    sink(held.news(&revision.release, now));
                }
            }
            // An operation that was cut sends no event, and becomes a warning with time alone.
            Some(WatchEvent::Bookmark | WatchEvent::Heartbeat) => {
                for row in held.rows(now) {
                    if row.marks.contains(ListView::Progressing) {
                        sink(KindFeed::Upsert(Box::new(row)));
                    }
                }
            }
            Some(WatchEvent::Error(failure)) => {
                failed = true;
                sink(KindFeed::Status(status_of(&failure, listed)));
            }
            // The watch stopped for good (the metadata form was refused).
            None => {
                refresh.notified().await;
                return;
            }
        }
    }
}

/// Shows what was listed and stops there: too much to follow, until a new list is asked
/// for.
async fn snapshot<F>(
    events: WatchStream,
    held: &Releases,
    truncated: bool,
    now: UnixMillis,
    sink: &mut F,
    refresh: &Notify,
) where
    F: FnMut(KindFeed) + Send,
{
    drop(events);
    sink(KindFeed::Rows(held.rows(now)));
    sink(KindFeed::ListDone {
        mode: KindMode::Snapshot {
            taken_at: now,
            truncated,
        },
    });
    refresh.notified().await;
}

/// What a failure of the watch says of the table.
fn status_of(failure: &WatchFailure, listed: bool) -> KindStatus {
    if failure.code == Code::RbacForbidden {
        KindStatus::Forbidden {
            verb: if listed { "watch" } else { "list" }.to_string(),
        }
    } else {
        KindStatus::Failed { code: failure.code }
    }
}

// ---------------------------------------------------------------- the detail

/// A page of the list of the revisions of one release: the metadata only.
#[derive(Debug, Deserialize)]
struct HistoryPage {
    kind: Option<String>,
    #[serde(default)]
    metadata: PageMeta,
    #[serde(default)]
    items: Vec<HistoryItem>,
}

#[derive(Debug, Default, Deserialize)]
struct PageMeta {
    #[serde(default, rename = "continue")]
    next: Option<String>,
}

#[derive(Debug, Deserialize)]
struct HistoryItem {
    kind: Option<String>,
    #[serde(default)]
    metadata: Meta,
}

/// Why a history could not be read.
enum Refused {
    Forbidden,
    Failed(Code),
}

/// The object of the detail of the release `key`, from one metadata LIST of its Secrets:
/// its identity and its history (read back by [`summary_of`]), nothing of its content.
/// It has no uid: nothing can write to it.
pub async fn fetch_release(transport: &dyn ApiTransport, key: &ObjectKey) -> ObjectOutcome {
    let Some(namespace) = key
        .namespace
        .as_deref()
        .filter(|_| key.kind == Kind::Resource(releases()) && is_label_value(&key.name))
    else {
        return ObjectOutcome::Absent;
    };
    let failed = |code: Code| {
        let params = params_of([
            (param::KIND, Some(kd_api::helm::KIND_NAME.to_string())),
            (param::NAMESPACE, Some(namespace.to_string())),
            (param::NAME, Some(key.name.clone())),
        ]);
        ObjectOutcome::Failed(code, params)
    };
    let read = read_history(transport, namespace, &key.name);
    let revisions = match tokio::time::timeout(HISTORY_DEADLINE, read).await {
        Ok(Ok(revisions)) => revisions,
        Ok(Err(Refused::Forbidden)) => {
            return ObjectOutcome::Forbidden(params_of([
                (param::VERB, Some("list".to_string())),
                (param::RESOURCE, Some("secrets".to_string())),
                (param::NAMESPACE, Some(namespace.to_string())),
            ]));
        }
        Ok(Err(Refused::Failed(code))) => return failed(code),
        Err(_) => return failed(Code::WatchUnreachable),
    };
    let Some(latest) = revisions.values().next_back() else {
        return ObjectOutcome::Absent;
    };
    let history: Vec<Value> = revisions
        .values()
        .rev()
        .take(MAX_REVISIONS)
        .map(|revision| {
            json!({
                "revision": revision.number,
                "status": revision.status,
                "updated_at": revision.updated_at,
            })
        })
        .collect();
    let labels: serde_json::Map<String, Value> = latest
        .labels
        .iter()
        .map(|(key, value)| (key.clone(), Value::from(value.as_str())))
        .collect();
    ObjectOutcome::Found(json!({
        "apiVersion": format!("{}/{}", kd_api::helm::GROUP, kd_api::helm::VERSION),
        "kind": kd_api::helm::KIND_NAME,
        "metadata": {
            "name": key.name,
            "namespace": namespace,
            "labels": labels,
        },
        "history": history,
        "more": revisions.len().saturating_sub(MAX_REVISIONS),
    }))
}

/// The history in an object of [`fetch_release`].
pub fn summary_of(object: &Value) -> Option<ReleaseSummary> {
    let history: Vec<ReleaseRevision> =
        serde_json::from_value(object.get("history")?.clone()).ok()?;
    let more = object.get("more").and_then(Value::as_u64).unwrap_or(0);
    Some(ReleaseSummary {
        history,
        more: u32::try_from(more).unwrap_or(u32::MAX),
    })
}

/// The revisions of one release, by number.
async fn read_history(
    transport: &dyn ApiTransport,
    namespace: &str,
    name: &str,
) -> Result<BTreeMap<u32, Revision>, Refused> {
    let secrets = ResourceSpec::secrets_metadata();
    let failed = |_| Refused::Failed(Code::ReadFailed);
    let collection = secrets.collection_path(Some(namespace)).map_err(failed)?;
    let config = WatchConfig {
        label_selector: Some(format!("{OWNER_SELECTOR},name={name}")),
        ..WatchConfig::default()
    };
    let mut revisions = BTreeMap::new();
    let mut next: Option<String> = None;
    loop {
        let page = request::list_page(
            &collection,
            &secrets,
            &config,
            config.page_size,
            next.take(),
        )
        .map_err(|_| Refused::Failed(Code::ReadFailed))?;
        let page = history_page(transport, page).await?;
        for item in page.items {
            // The label says the release; the namespace is the one listed.
            if let Some(revision) = Revision::of(item.metadata)
                && revision.release.0 == namespace
                && revision.release.1 == name
            {
                revisions.insert(revision.number, revision);
            }
        }
        match page.metadata.next.filter(|next| !next.is_empty()) {
            Some(token) if revisions.len() < MAX_HISTORY_READ => next = Some(token),
            _ => return Ok(revisions),
        }
    }
}

/// One page, once its media type and its kinds say it holds metadata only.
async fn history_page(
    transport: &dyn ApiTransport,
    request: crate::live::ApiRequest,
) -> Result<HistoryPage, Refused> {
    let failed = |code: Code| Refused::Failed(code);
    let response = transport
        .send(request)
        .await
        .map_err(|error| failed(error.code()))?;
    let status = response.status();
    if status == StatusCode::FORBIDDEN {
        return Err(Refused::Forbidden);
    }
    if media::is_metadata_refusal_status(status) {
        return Err(failed(Code::WatchMetadataUnsupported));
    }
    if !status.is_success() {
        return Err(failed(code_for_status(status).unwrap_or(Code::ReadFailed)));
    }
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    if !media::metadata_media_type_ok(content_type) {
        return Err(failed(Code::WatchMetadataUnsupported));
    }
    let body = response
        .into_body()
        .collect_limited(MAX_HISTORY_BYTES)
        .await
        .map_err(|error| failed(error.code()))?;
    let page: HistoryPage = serde_json::from_slice(&body).map_err(|_| failed(Code::ReadFailed))?;
    let metadata_only = media::is_metadata_list_kind(page.kind.as_deref())
        && page
            .items
            .iter()
            .all(|item| media::is_metadata_object_kind(item.kind.as_deref()));
    if metadata_only {
        Ok(page)
    } else {
        Err(failed(Code::WatchMetadataUnsupported))
    }
}

/// Whether `name` can be the value of a label selector as it is: the name of a release.
fn is_label_value(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 63
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}
