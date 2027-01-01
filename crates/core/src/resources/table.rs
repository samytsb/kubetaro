//! The server-side `Table` format (`meta.k8s.io/v1`), its watch events, the 406
//! fallback, and the conversion of its rows into [`GenericRow`]s.
//!
//! ```json
//! {"kind": "Table", "apiVersion": "meta.k8s.io/v1",
//!  "metadata": {"resourceVersion": "42", "continue": "..."},
//!  "columnDefinitions": [{"name": "Name", "type": "string", "format": "name", "priority": 0}],
//!  "rows": [{"cells": ["web", "1/1", 3, "5d"],
//!            "object": {"kind": "PartialObjectMetadata", "metadata": {...}}}]}
//! ```
//!
//! - The `object` of a row is read with the single metadata sanitizer
//!   ([`crate::model::wire::WireMeta`]): annotation values outside the allowlist and
//!   `managedFields` are skipped without being allocated; no other field of the object
//!   is declared, so a server that sends the full object anyway (`includeObject` is
//!   ignored) still gives metadata only.
//! - The one exception: a kind whose hook reads columns from `status`
//!   ([`crate::kinds::StatusColumn`], the expiry of Certificates) is listed with the
//!   full objects; `status` alone is read besides the metadata, and only the values at
//!   the paths of these columns are kept, as cells after those of the server.
//! - A watch event holds a `Table` of one row; its `columnDefinitions` may be absent or
//!   empty: the last columns are kept ([`TableConverter`]).
//! - The `Age` column is computed by the server at the time of the answer: it is
//!   replaced by the creation time, so the UI shows an age that keeps growing. Another
//!   column that says how long ago (`Last Seen` of an Event) is read back into a time.

use std::collections::BTreeMap;

use kd_api::resources::{CellValue, ColumnDef, ColumnType, GenericRow, OwnerLink, ResourceKind};
use kd_api::rows::Severity;
use kd_api::text::display_safe;
use kd_api::view::ViewMarks;
use kd_api::{ObjectKey, UnixMillis};
use serde::Deserialize;
use serde_json::{Value, json};
use thiserror::Error;

use crate::kinds::{RowCells, StatusColumn, enricher_for, value_at};
use crate::model::text::clean_message;
use crate::model::time::parse_rfc3339_millis;
use crate::model::wire::WireMeta;

/// Longest text kept in one cell; a longer text is cut (an object or a list printed by
/// a CRD column can be long).
pub const MAX_CELL_CHARS: usize = 512;

/// A body that is not the expected document.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TableError {
    /// Not JSON, or not a `Table` (nor a metadata list for the fallback).
    #[error("table document unreadable")]
    Unreadable,
}

/// The metadata of one row, sanitized.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RowMeta {
    /// `metadata.name`.
    pub name: String,
    /// `metadata.namespace`.
    pub namespace: Option<String>,
    /// `metadata.uid`.
    pub uid: Option<String>,
    /// `metadata.resourceVersion`.
    pub resource_version: Option<String>,
    /// `metadata.labels`, sorted by key.
    pub labels: Vec<(String, String)>,
    /// `metadata.ownerReferences`.
    pub owners: Vec<OwnerLink>,
    /// `metadata.creationTimestamp`.
    pub created_at: Option<UnixMillis>,
    /// `metadata.deletionTimestamp`.
    pub deleting_at: Option<UnixMillis>,
    /// The annotation `deployment.kubernetes.io/revision` of a Deployment.
    pub revision: Option<u32>,
}

/// One row of a `Table` page, before conversion.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RawRow {
    /// The cells, in the order of the columns of the server.
    pub cells: Vec<Value>,
    /// The metadata of the object.
    pub meta: RowMeta,
}

/// One page of a list, or the object of one watch event.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TablePage {
    /// `columnDefinitions`; `None` when absent or empty (watch events).
    pub columns: Option<Vec<ColumnDef>>,
    /// The rows.
    pub rows: Vec<RawRow>,
    /// `metadata.resourceVersion` of the list.
    pub resource_version: Option<String>,
    /// `metadata.continue`, the token of the next page.
    pub continue_token: Option<String>,
}

/// One watch event of a `Table` watch.
#[derive(Debug, Clone, PartialEq)]
pub enum TableWatchEvent {
    /// `ADDED` or `MODIFIED`.
    Upsert(TablePage),
    /// `DELETED`.
    Delete(TablePage),
    /// `BOOKMARK`: only the resource version moves.
    Bookmark {
        /// The new resource version.
        resource_version: Option<String>,
    },
    /// `ERROR` with the HTTP code of its `Status` (410: relist).
    Error {
        /// `object.code`.
        code: u16,
    },
}

// ---------------------------------------------------------------- wire

#[derive(Debug, Default, Deserialize)]
#[serde(
    default,
    rename_all = "camelCase",
    bound(deserialize = "O: Deserialize<'de> + Default")
)]
struct WireTable<O> {
    kind: Option<String>,
    metadata: WireListMeta,
    column_definitions: Option<Vec<WireColumn>>,
    rows: Option<Vec<WireRow<O>>>,
    /// Items of a metadata list (406 fallback).
    items: Option<Vec<O>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct WireListMeta {
    resource_version: Option<String>,
    #[serde(rename = "continue")]
    continue_token: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WireColumn {
    name: String,
    #[serde(rename = "type")]
    column_type: String,
    format: String,
    priority: u32,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, bound(deserialize = "O: Deserialize<'de> + Default"))]
struct WireRow<O> {
    cells: Vec<Value>,
    object: Option<O>,
}

/// The object of a row: its metadata only.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WireRowObject {
    metadata: WireMeta,
}

/// The object of a row of a kind with status columns: its metadata, its `status` and its
/// `spec.strategy`. Nothing else of the spec is kept, a Pod template least of all.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WireStatusObject {
    metadata: WireMeta,
    status: Option<Value>,
    spec: Option<WireStrategy>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WireStrategy {
    strategy: Option<Value>,
}

/// What a row object gives: its metadata, and what its status columns read of it.
trait WireObject {
    fn into_parts(self) -> (WireMeta, Option<Value>);
}

impl WireObject for WireRowObject {
    fn into_parts(self) -> (WireMeta, Option<Value>) {
        (self.metadata, None)
    }
}

impl WireObject for WireStatusObject {
    fn into_parts(self) -> (WireMeta, Option<Value>) {
        let strategy = self.spec.and_then(|spec| spec.strategy);
        let read = json!({ "status": self.status, "spec": { "strategy": strategy } });
        (self.metadata, Some(read))
    }
}

#[derive(Debug, Deserialize)]
struct WireWatchEvent {
    #[serde(rename = "type")]
    event_type: String,
    object: Value,
}

/// Reads a `Table` (a list page, or the object of a watch event).
pub fn parse_table(body: &[u8]) -> Result<TablePage, TableError> {
    parse_table_with(body, &[])
}

/// Reads a `Table` whose rows carry the full objects: the cells of `status` columns
/// follow those of the server (no status column: [`parse_table`]).
pub fn parse_table_with(body: &[u8], status: &[StatusColumn]) -> Result<TablePage, TableError> {
    if status.is_empty() {
        let table: WireTable<WireRowObject> =
            serde_json::from_slice(body).map_err(|_| TableError::Unreadable)?;
        page_of(table, false, status)
    } else {
        let table: WireTable<WireStatusObject> =
            serde_json::from_slice(body).map_err(|_| TableError::Unreadable)?;
        page_of(table, false, status)
    }
}

/// Reads a `PartialObjectMetadataList` (the 406 fallback): rows without cells.
pub fn parse_metadata_list(body: &[u8]) -> Result<TablePage, TableError> {
    let table: WireTable<WireRowObject> =
        serde_json::from_slice(body).map_err(|_| TableError::Unreadable)?;
    page_of(table, true, &[])
}

/// The cells of the status columns of one row (empty when the object has no value
/// at a path).
fn status_cells(object: Option<&Value>, columns: &[StatusColumn]) -> Vec<Value> {
    let status = object.and_then(|object| object.get("status"));
    columns
        .iter()
        .map(|column| {
            if let Some(cell) = column.cell {
                return object.map(cell).unwrap_or(Value::Null);
            }
            status
                .and_then(|status| value_at(status, column.path))
                .filter(|value| !value.is_object() && !value.is_array())
                .cloned()
                .unwrap_or(Value::Null)
        })
        .collect()
}

fn page_of<O: WireObject>(
    table: WireTable<O>,
    metadata_list: bool,
    status: &[StatusColumn],
) -> Result<TablePage, TableError> {
    let rows = if metadata_list {
        if !matches!(
            table.kind.as_deref(),
            Some("PartialObjectMetadataList") | Some("List") | None
        ) {
            return Err(TableError::Unreadable);
        }
        table
            .items
            .unwrap_or_default()
            .into_iter()
            .map(|object| RawRow {
                cells: Vec::new(),
                meta: row_meta(object.into_parts().0),
            })
            .collect()
    } else {
        if table.kind.as_deref() != Some("Table") {
            return Err(TableError::Unreadable);
        }
        table
            .rows
            .unwrap_or_default()
            .into_iter()
            .map(|row| {
                let (metadata, object_status) =
                    row.object.map(WireObject::into_parts).unwrap_or_default();
                let mut cells = row.cells;
                if !status.is_empty() {
                    cells.extend(status_cells(object_status.as_ref(), status));
                }
                RawRow {
                    cells,
                    meta: row_meta(metadata),
                }
            })
            .collect()
    };
    let columns = table
        .column_definitions
        .filter(|columns| !columns.is_empty())
        .map(|columns| {
            let mut columns: Vec<ColumnDef> = columns.into_iter().map(column_of).collect();
            if !metadata_list {
                columns.extend(status.iter().map(StatusColumn::definition));
            }
            columns
        });
    Ok(TablePage {
        columns,
        rows,
        resource_version: table.metadata.resource_version,
        continue_token: table
            .metadata
            .continue_token
            .filter(|token| !token.is_empty()),
    })
}

/// Reads one line of a watch of the `Table` form; `metadata_form` for the 406
/// fallback (each object is a `PartialObjectMetadata`).
pub fn parse_watch_line(line: &[u8], metadata_form: bool) -> Result<TableWatchEvent, TableError> {
    parse_watch_line_with(line, metadata_form, &[])
}

/// Reads one line of a watch of the `Table` form whose rows carry the full objects
/// (the cells of the `status` columns follow those of the server).
pub fn parse_watch_line_with(
    line: &[u8],
    metadata_form: bool,
    status: &[StatusColumn],
) -> Result<TableWatchEvent, TableError> {
    let event: WireWatchEvent = serde_json::from_slice(line).map_err(|_| TableError::Unreadable)?;
    let object_kind = event.object.get("kind").and_then(Value::as_str);
    match event.event_type.as_str() {
        "ERROR" => {
            let code = event
                .object
                .get("code")
                .and_then(Value::as_u64)
                .and_then(|code| u16::try_from(code).ok())
                .unwrap_or(500);
            Ok(TableWatchEvent::Error { code })
        }
        "BOOKMARK" => Ok(TableWatchEvent::Bookmark {
            resource_version: event
                .object
                .get("metadata")
                .and_then(|metadata| metadata.get("resourceVersion"))
                .and_then(Value::as_str)
                .map(str::to_string),
        }),
        kind @ ("ADDED" | "MODIFIED" | "DELETED") => {
            // The resource version of the object: in the row of a `Table`, or in the
            // metadata of a `PartialObjectMetadata` (the metadata sanitizer does not
            // read it).
            let resource_version = [
                "/rows/0/object/metadata/resourceVersion",
                "/metadata/resourceVersion",
            ]
            .into_iter()
            .filter_map(|pointer| event.object.pointer(pointer).and_then(Value::as_str))
            .find(|version| !version.is_empty())
            .map(str::to_string);
            let mut page = if metadata_form || object_kind == Some("PartialObjectMetadata") {
                let object: WireRowObject =
                    serde_json::from_value(event.object).map_err(|_| TableError::Unreadable)?;
                TablePage {
                    rows: vec![RawRow {
                        cells: Vec::new(),
                        meta: row_meta(object.metadata),
                    }],
                    ..TablePage::default()
                }
            } else if status.is_empty() {
                let table: WireTable<WireRowObject> =
                    serde_json::from_value(event.object).map_err(|_| TableError::Unreadable)?;
                page_of(table, false, status)?
            } else {
                let table: WireTable<WireStatusObject> =
                    serde_json::from_value(event.object).map_err(|_| TableError::Unreadable)?;
                page_of(table, false, status)?
            };
            page.resource_version = resource_version.or(page.resource_version);
            if kind == "DELETED" {
                Ok(TableWatchEvent::Delete(page))
            } else {
                Ok(TableWatchEvent::Upsert(page))
            }
        }
        _ => Err(TableError::Unreadable),
    }
}

fn column_of(wire: WireColumn) -> ColumnDef {
    let column_type = match wire.column_type.as_str() {
        "integer" => ColumnType::Integer,
        "number" => ColumnType::Number,
        "boolean" => ColumnType::Boolean,
        "date" => ColumnType::Date,
        _ if wire.format == "date" => ColumnType::Date,
        _ => ColumnType::String,
    };
    ColumnDef {
        name: display_safe(&wire.name).into_owned(),
        column_type,
        format: display_safe(&wire.format).into_owned(),
        priority: wire.priority,
    }
}

fn row_meta(wire: WireMeta) -> RowMeta {
    let mut labels: Vec<(String, String)> = wire
        .labels
        .into_iter()
        .filter_map(|(key, value)| Some((safe(&key), safe(&value?))))
        .collect();
    labels.sort();
    RowMeta {
        name: wire.name.map(|name| safe(&name)).unwrap_or_default(),
        namespace: wire
            .namespace
            .filter(|namespace| !namespace.is_empty())
            .map(|namespace| safe(&namespace)),
        uid: wire.uid,
        resource_version: wire.resource_version,
        labels,
        owners: wire
            .owner_references
            .into_iter()
            .map(|owner| OwnerLink {
                kind: safe(&owner.kind),
                name: safe(&owner.name),
                uid: owner.uid.unwrap_or_default(),
                controller: owner.controller.unwrap_or(false),
            })
            .collect(),
        created_at: wire
            .creation_timestamp
            .as_deref()
            .and_then(|text| parse_rfc3339_millis(text).ok()),
        deleting_at: wire
            .deletion_timestamp
            .as_deref()
            .and_then(|text| parse_rfc3339_millis(text).ok()),
        revision: wire.annotations.1,
    }
}

fn safe(text: &str) -> String {
    display_safe(text).into_owned()
}

// ---------------------------------------------------------------- conversion

/// The columns of the 406 fallback, as kubectl shows them: name and age (the UI adds
/// the namespace column of namespaced kinds from the keys).
pub fn fallback_columns() -> Vec<ColumnDef> {
    vec![
        ColumnDef {
            name: "Name".to_string(),
            column_type: ColumnType::String,
            format: "name".to_string(),
            priority: 0,
        },
        ColumnDef {
            name: "Age".to_string(),
            column_type: ColumnType::Date,
            format: String::new(),
            priority: 0,
        },
    ]
}

/// Turns the raw rows of one kind into [`GenericRow`]s, with the last columns the
/// server sent: shown columns first (the preferred columns of the group hook, else the
/// priority-0 ones), the `Age` column as a time, and the severity of the hook.
#[derive(Debug, Clone)]
pub struct TableConverter {
    kind: ResourceKind,
    /// The columns of the server, as sent.
    source: Vec<ColumnDef>,
    /// The published columns, primary first.
    columns: Vec<ColumnDef>,
    /// For each published column, its index in `source`.
    order: Vec<usize>,
    primary: usize,
    /// The 406 fallback: rows have no cells.
    fallback: bool,
    /// The time the severity hooks read ([`RowCells::now`]).
    now: Option<UnixMillis>,
}

impl TableConverter {
    /// A converter for `kind`, without columns yet.
    pub fn new(kind: ResourceKind) -> Self {
        TableConverter {
            kind,
            source: Vec::new(),
            columns: Vec::new(),
            order: Vec::new(),
            primary: 0,
            fallback: false,
            now: None,
        }
    }

    /// Sets the time of the rows converted next (the severity of a Certificate reads
    /// its time left).
    pub fn set_now(&mut self, now: UnixMillis) {
        self.now = Some(now);
    }

    /// The kind.
    pub fn kind(&self) -> &ResourceKind {
        &self.kind
    }

    /// The published columns, primary first.
    pub fn columns(&self) -> &[ColumnDef] {
        &self.columns
    }

    /// How many of the first columns are shown by default.
    pub fn primary_columns(&self) -> usize {
        self.primary
    }

    /// Whether rows come from the 406 fallback.
    pub fn is_fallback(&self) -> bool {
        self.fallback
    }

    /// The columns its kind reads from `status` (none for most kinds): the list then
    /// asks for the full objects. None in the 406 fallback.
    pub fn status_columns(&self) -> &'static [StatusColumn] {
        if self.fallback {
            &[]
        } else {
            enricher_for(&self.kind).status_columns(&self.kind)
        }
    }

    /// Switches to the 406 fallback columns (name, age).
    pub fn use_fallback(&mut self) {
        self.fallback = true;
        self.set_columns(fallback_columns());
    }

    /// Takes the columns of a page; returns whether they changed. A page without
    /// columns keeps the last ones.
    pub fn set_columns(&mut self, source: Vec<ColumnDef>) -> bool {
        if source == self.source {
            return false;
        }
        let preferred = enricher_for(&self.kind).preferred_columns(&self.kind);
        let mut order: Vec<usize> = Vec::new();
        if let Some(preferred) = preferred {
            for name in preferred {
                if let Some(index) = source
                    .iter()
                    .position(|column| column.name.eq_ignore_ascii_case(name))
                    && !order.contains(&index)
                {
                    order.push(index);
                }
            }
        }
        if order.is_empty() {
            order = (0..source.len())
                .filter(|index| source[*index].priority == 0)
                .collect();
        }
        let primary = order.len();
        let rest: Vec<usize> = (0..source.len())
            .filter(|index| !order.contains(index))
            .collect();
        order.extend(rest);
        let is_crd = self.kind.group == "apiextensions.k8s.io"
            && self.kind.plural == "customresourcedefinitions";
        // The "Created At" of any other kind can be a date of its own.
        let own_date = is_crd
            || matches!(
                source.as_slice(),
                [_, date] if date.name.eq_ignore_ascii_case(CREATED_AT)
            );
        let columns = order
            .iter()
            .map(|index| {
                let mut column = source[*index].clone();
                let is_date = own_date && column.name.eq_ignore_ascii_case(CREATED_AT);
                if is_date || is_age(&column) {
                    column.name = "Age".to_string();
                }
                if is_age(&column) || is_since(&self.kind, &column) {
                    column.column_type = ColumnType::Date;
                }
                column
            })
            .collect();
        self.source = source;
        self.columns = columns;
        self.order = order;
        self.primary = primary;
        true
    }

    /// The rows of a page (or of a watch event), keyed for `kind`.
    pub fn rows(&self, page: &TablePage) -> Vec<GenericRow> {
        page.rows
            .iter()
            .filter(|row| !row.meta.name.is_empty())
            .map(|row| self.row(row))
            .collect()
    }

    /// The key of a raw row.
    pub fn key_of(&self, meta: &RowMeta) -> ObjectKey {
        let namespace = if self.kind.namespaced {
            meta.namespace.clone()
        } else {
            None
        };
        ObjectKey {
            kind: self.kind.kind,
            namespace,
            name: meta.name.clone(),
        }
    }

    /// The time a column of dates says "2m13s" of.
    fn read_back(&self, column: &ColumnDef, cell: &Value) -> Option<UnixMillis> {
        let text = cell.as_str();
        let ago = kubectl_duration(text.filter(|_| column.column_type == ColumnType::Date)?)?;
        Some(self.now?.saturating_sub(ago))
    }

    fn row(&self, raw: &RawRow) -> GenericRow {
        let cells: Vec<CellValue> = if self.fallback {
            vec![
                CellValue::Text(raw.meta.name.clone()),
                raw.meta
                    .created_at
                    .map_or(CellValue::Empty, CellValue::Date),
            ]
        } else {
            self.order
                .iter()
                .zip(&self.columns)
                .map(|(index, column)| {
                    if is_age(column) {
                        return raw
                            .meta
                            .created_at
                            .map_or(CellValue::Empty, CellValue::Date);
                    }
                    let cell = raw.cells.get(*index);
                    if let Some(at) = cell.and_then(|cell| self.read_back(column, cell)) {
                        return CellValue::Date(at);
                    }
                    match cell {
                        Some(Value::String(text)) if can_quote(column, text) => {
                            cell_of(&json!(clean_message(text)), column.column_type)
                        }
                        Some(value) => cell_of(value, column.column_type),
                        None => CellValue::Empty,
                    }
                })
                .collect()
        };
        let row_cells = RowCells {
            columns: &self.columns,
            cells: &cells,
            now: self.now,
        };
        let (severity, marks) = if self.fallback {
            (Severity::Unknown, ViewMarks::NONE)
        } else {
            let enricher = enricher_for(&self.kind);
            let severity = enricher.severity(&self.kind, row_cells);
            (
                severity,
                enricher.view_marks(&self.kind, row_cells, severity),
            )
        };
        GenericRow {
            key: self.key_of(&raw.meta),
            uid: raw.meta.uid.clone(),
            resource_version: raw.meta.resource_version.clone(),
            cells,
            primary_cells: u16::try_from(self.primary).unwrap_or(u16::MAX),
            created_at: raw.meta.created_at,
            deleting_at: raw.meta.deleting_at,
            severity,
            marks,
            labels: raw.meta.labels.clone(),
            owners: raw.meta.owners.clone(),
            volume: None,
            meters: Default::default(),
            deleted: false,
        }
    }
}

/// The date the server gives a kind without columns of its own (Roles, ClusterRoles) next to the
/// name and nothing else, and the CRDs: the age of the object, as in the other lists.
const CREATED_AT: &str = "Created At";

/// Whether a column is the age of the object (`Age`, computed by the server).
fn is_age(column: &ColumnDef) -> bool {
    column.name.eq_ignore_ascii_case("age")
}

/// Whether a column of the server says how long ago something was, without being typed as a
/// date.
fn is_since(kind: &ResourceKind, column: &ColumnDef) -> bool {
    let is = |name: &str| column.name.eq_ignore_ascii_case(name);
    match (kind.group.as_str(), kind.plural.as_str()) {
        ("" | "events.k8s.io", "events") => is("Last Seen") || is("First Seen"),
        ("batch", "cronjobs") => is("Last Schedule"),
        _ => false,
    }
}

/// How long ago, as the server writes it (`45s`, `2m13s`, `3d4h`), in milliseconds. `None` for
/// any other text (`<unknown>`, `<none>`).
fn kubectl_duration(text: &str) -> Option<i64> {
    if text.is_empty() {
        return None;
    }
    let mut rest = text;
    let mut seconds: i64 = 0;
    while !rest.is_empty() {
        let end = rest.find(|letter: char| !letter.is_ascii_digit())?;
        let (count, unit) = rest.split_at(end);
        let each = match unit.chars().next()? {
            'y' => 365 * 86_400,
            'd' => 86_400,
            'h' => 3_600,
            'm' => 60,
            's' => 1,
            _ => return None,
        };
        let part = count.parse::<i64>().ok()?.checked_mul(each)?;
        seconds = seconds.checked_add(part)?;
        rest = &unit[1..];
    }
    seconds.checked_mul(1_000)
}

/// Whether a cell can hold the words of a controller, which can quote a token or an address. A
/// kind calls its column as it likes (`Status` for Flux and cert-manager): a sentence or an
/// address is one in any column.
fn can_quote(column: &ColumnDef, text: &str) -> bool {
    matches!(column.name.as_str(), "Message" | "Status" | "Reason")
        || text.contains(char::is_whitespace)
        || text.contains("://")
}

/// One cell of the server, read for the type of its column.
pub fn cell_of(value: &Value, column_type: ColumnType) -> CellValue {
    match value {
        Value::Null => CellValue::Empty,
        Value::Bool(flag) => CellValue::Bool(*flag),
        Value::Number(number) => match number.as_i64() {
            Some(integer) => CellValue::Integer(integer),
            None => number.as_f64().map_or(CellValue::Empty, CellValue::Number),
        },
        Value::String(text) => {
            if column_type == ColumnType::Date
                && let Ok(at) = parse_rfc3339_millis(text)
            {
                return CellValue::Date(at);
            }
            if text.is_empty() {
                return CellValue::Empty;
            }
            CellValue::Text(cut(&display_safe(text)))
        }
        other => CellValue::Text(cut(&display_safe(&other.to_string()))),
    }
}

fn cut(text: &str) -> String {
    if text.chars().count() <= MAX_CELL_CHARS {
        return text.to_string();
    }
    let mut kept: String = text.chars().take(MAX_CELL_CHARS).collect();
    kept.push('…');
    kept
}

/// The namespaces seen in rows, sorted, without duplicates.
pub fn namespaces_of<'a>(rows: impl Iterator<Item = &'a GenericRow>) -> Vec<String> {
    let mut seen: BTreeMap<&str, ()> = BTreeMap::new();
    for row in rows {
        if let Some(namespace) = row.key.namespace.as_deref() {
            seen.insert(namespace, ());
        }
    }
    seen.into_keys().map(str::to_string).collect()
}
