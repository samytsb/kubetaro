//! Table parsing (with and without columnDefinitions), the 406 fallback, sort and the
//! browser.

use kd_api::resources::{CellValue, ColumnType, KindMode, KindViewCell, ResourceId};
use kd_api::rows::Severity;
use kd_api::view::{SortColumn, SortDirection, SortSpec, TableId};
use kd_api::{Command, CommandMessage, Generation, Kind};

use super::*;
use crate::kinds::{KindRef, resource_kind};
use crate::table::TableRow;

const DEPLOYMENTS_TABLE: &str = r#"{
  "kind": "Table", "apiVersion": "meta.k8s.io/v1",
  "metadata": {"resourceVersion": "100", "continue": "next-page"},
  "columnDefinitions": [
    {"name": "Name", "type": "string", "format": "name", "priority": 0},
    {"name": "Ready", "type": "string", "priority": 0},
    {"name": "Up-to-date", "type": "integer", "priority": 0},
    {"name": "Age", "type": "string", "priority": 0},
    {"name": "Containers", "type": "string", "priority": 1}
  ],
  "rows": [
    {"cells": ["web", "2/3", 3, "5d", "nginx"],
     "object": {"kind": "PartialObjectMetadata", "apiVersion": "meta.k8s.io/v1",
       "metadata": {"name": "web", "namespace": "shop", "uid": "u-web",
         "creationTimestamp": "2026-11-10T10:00:00Z",
         "labels": {"app": "web"},
         "annotations": {"kubectl.kubernetes.io/last-applied-configuration": "{\"spec\":{\"secret\":\"WITNESS\"}}"},
         "managedFields": [{"manager": "kubectl", "fieldsV1": {"f:spec": {}}}]}}},
    {"cells": ["api", "1/1", 1, "2d", "api\u001b[31m"],
     "object": {"metadata": {"name": "api", "namespace": "shop",
       "creationTimestamp": "2026-11-13T10:00:00Z"}}}
  ]
}"#;

fn deployments() -> kd_api::ResourceKind {
    resource_kind(
        &KindRef::namespaced("apps", "v1", "deployments", "Deployment"),
        kd_api::resources::KindCategory::Workloads,
    )
}

fn converter_with_page() -> (TableConverter, TablePage) {
    let page = parse_table(DEPLOYMENTS_TABLE.as_bytes()).unwrap_or_default();
    let mut converter = TableConverter::new(deployments());
    if let Some(columns) = page.columns.clone() {
        converter.set_columns(columns);
    }
    (converter, page)
}

#[test]
fn a_table_page_gives_columns_rows_and_sanitized_metadata() {
    let (converter, page) = converter_with_page();
    assert_eq!(page.resource_version.as_deref(), Some("100"));
    assert_eq!(page.continue_token.as_deref(), Some("next-page"));
    let names: Vec<&str> = converter
        .columns()
        .iter()
        .map(|column| column.name.as_str())
        .collect();
    assert_eq!(
        names,
        vec!["Name", "Ready", "Up-to-date", "Age", "Containers"]
    );
    assert_eq!(converter.primary_columns(), 4);
    assert_eq!(converter.columns()[3].column_type, ColumnType::Date);

    let rows = converter.rows(&page);
    assert_eq!(rows.len(), 2);
    let web = &rows[0];
    assert_eq!(
        web.key.kind,
        Kind::Resource(ResourceId::of("apps", "deployments"))
    );
    assert_eq!(web.key.namespace.as_deref(), Some("shop"));
    assert_eq!(web.uid.as_deref(), Some("u-web"));
    assert_eq!(web.cells[2], CellValue::Integer(3));
    // The age is the creation time, not the "5d" of the server.
    assert!(matches!(web.cells[3], CellValue::Date(_)));
    assert_eq!(web.labels, vec![("app".to_string(), "web".to_string())]);
    assert_eq!(web.severity, Severity::Unknown);
    let debug = format!("{rows:?}");
    assert!(!debug.contains("WITNESS"), "{debug}");
    assert!(!debug.contains("kubectl"), "{debug}");
    // Terminal escapes of a cell are removed.
    assert_eq!(rows[1].cells[4], CellValue::Text("api[31m".to_string()));
}

#[test]
fn watch_events_without_column_definitions_keep_the_last_columns() {
    let (mut converter, _) = converter_with_page();
    let line = r#"{"type": "MODIFIED", "object": {"kind": "Table", "apiVersion": "meta.k8s.io/v1",
        "metadata": {}, "columnDefinitions": null,
        "rows": [{"cells": ["web", "3/3", 3, "5d", "nginx"],
                  "object": {"metadata": {"name": "web", "namespace": "shop", "resourceVersion": "120"}}}]}}"#;
    let Ok(TableWatchEvent::Upsert(page)) = parse_watch_line(line.as_bytes(), false) else {
        panic!("not an upsert");
    };
    assert_eq!(page.columns, None);
    assert_eq!(page.resource_version.as_deref(), Some("120"));
    if let Some(columns) = page.columns.clone() {
        converter.set_columns(columns);
    }
    let rows = converter.rows(&page);
    assert_eq!(rows[0].cells[1], CellValue::Text("3/3".to_string()));
    assert_eq!(converter.columns().len(), 5);

    let deleted = r#"{"type": "DELETED", "object": {"kind": "Table", "rows": [
        {"cells": [], "object": {"metadata": {"name": "api", "namespace": "shop"}}}]}}"#;
    assert!(matches!(
        parse_watch_line(deleted.as_bytes(), false),
        Ok(TableWatchEvent::Delete(_))
    ));
    let gone = r#"{"type": "ERROR", "object": {"kind": "Status", "code": 410}}"#;
    assert_eq!(
        parse_watch_line(gone.as_bytes(), false),
        Ok(TableWatchEvent::Error { code: 410 })
    );
}

#[test]
fn the_406_fallback_shows_name_and_age_from_metadata() {
    let list = r#"{"kind": "PartialObjectMetadataList", "apiVersion": "meta.k8s.io/v1",
        "metadata": {"resourceVersion": "7"},
        "items": [{"kind": "PartialObjectMetadata", "metadata": {"name": "db", "namespace": "shop",
            "creationTimestamp": "2026-11-01T00:00:00Z",
            "annotations": {"kubectl.kubernetes.io/last-applied-configuration": "WITNESS"}},
            "data": {"password": "V0lUTkVTUw=="}}]}"#;
    let page = parse_metadata_list(list.as_bytes()).unwrap_or_default();
    let mut converter = TableConverter::new(deployments());
    converter.use_fallback();
    let names: Vec<&str> = converter
        .columns()
        .iter()
        .map(|column| column.name.as_str())
        .collect();
    assert_eq!(names, vec!["Name", "Age"]);
    let rows = converter.rows(&page);
    assert_eq!(rows[0].cells[0], CellValue::Text("db".to_string()));
    assert!(matches!(rows[0].cells[1], CellValue::Date(_)));
    let debug = format!("{rows:?}");
    assert!(
        !debug.contains("WITNESS") && !debug.contains("V0lUTkVTUw"),
        "{debug}"
    );
    // A Table body is not a metadata list, and a list is not a Table.
    assert!(parse_table(list.as_bytes()).is_err());
}

#[test]
fn cells_sort_by_their_type_and_the_filter_reads_primary_cells_only() {
    let (converter, page) = converter_with_page();
    let rows = converter.rows(&page);
    let (web, api) = (&rows[0], &rows[1]);
    // Up-to-date: 3 > 1.
    assert!(web.compare_by(api, SortColumn::Cell(2)).is_gt());
    // Age: api is younger, so its age is smaller.
    assert!(api.compare_by(web, SortColumn::Cell(3)).is_lt());
    assert!(web.matches_filter("2/3"));
    // "Containers" is of priority 1: not filtered.
    assert!(!web.matches_filter("nginx"));
    assert!(web.matches_filter("shop"));
}

#[test]
fn the_browser_lists_then_watches_and_publishes() {
    let (converter, page) = converter_with_page();
    let cell = KindViewCell::default();
    let mut browser = KindBrowser::new();
    browser.set_context_gen(1);
    browser.open(deployments(), None);
    browser.apply(KindFeed::ListStarted);
    browser.apply(KindFeed::Columns {
        columns: converter.columns().to_vec(),
        primary: converter.primary_columns(),
        table_format: true,
    });
    browser.apply(KindFeed::Rows(converter.rows(&page)));
    browser.apply(KindFeed::ListDone {
        mode: KindMode::Watching,
    });
    let published = browser.publish(&cell, 1_000, true);
    assert!(published.rows && published.header);
    let view = cell.load();
    assert_eq!(view.table.table, TableId::Resources);
    assert_eq!(view.table.row_count(), 2);
    assert_eq!(view.mode, KindMode::Watching);
    assert_eq!(view.namespaces, vec!["shop".to_string()]);

    let sort = CommandMessage {
        generation: Generation {
            context_gen: 1,
            view_gen: view.table.view_gen,
        },
        body: Command::SetSort {
            table: TableId::Resources,
            sort: SortSpec {
                column: SortColumn::Cell(2),
                direction: SortDirection::Ascending,
            },
        },
    };
    assert_eq!(
        browser.handle_command(&sort),
        crate::table::CommandOutcome::Applied
    );
    browser.publish(&cell, 2_000, false);
    let names: Vec<String> = cell
        .load()
        .table
        .rows
        .iter()
        .map(|row| row.key.name.clone())
        .collect();
    assert_eq!(names, vec!["api".to_string(), "web".to_string()]);

    let gone = rows_key(&converter, &page, 0);
    browser.apply(KindFeed::Delete(gone));
    browser.publish(&cell, 3_000, false);
    assert_eq!(cell.load().table.row_count(), 1);
}

/// Picking another namespace of the same kind keeps its filter, its sort and its saved
/// view (the tab the UI shows stays true); another kind starts on "All".
#[test]
fn another_namespace_of_the_same_kind_keeps_the_saved_view() {
    let mut browser = KindBrowser::new();
    browser.set_context_gen(1);
    browser.open(deployments(), None);
    let set_view = CommandMessage {
        generation: Generation {
            context_gen: 1,
            view_gen: 0,
        },
        body: Command::SetView {
            table: TableId::Resources,
            view: kd_api::view::ListView::Unavailable,
        },
    };
    browser.handle_command(&set_view);
    let cell = KindViewCell::default();
    browser.publish(&cell, 1_000, true);
    assert_eq!(cell.load().table.view, kd_api::view::ListView::Unavailable);
    browser.open(deployments(), Some("shop".to_string()));
    browser.publish(&cell, 2_000, true);
    assert_eq!(
        cell.load().table.view,
        kd_api::view::ListView::Unavailable,
        "the namespace token keeps the view"
    );
    let services = resource_kind(
        &KindRef::namespaced("", "v1", "services", "Service"),
        kd_api::resources::KindCategory::Network,
    );
    browser.open(services, None);
    browser.publish(&cell, 3_000, true);
    assert_eq!(cell.load().table.view, kd_api::view::ListView::All);
}

fn rows_key(converter: &TableConverter, page: &TablePage, index: usize) -> kd_api::ObjectKey {
    converter.key_of(&page.rows[index].meta)
}

#[test]
fn events_are_read_newest_first() {
    let list = r#"{"items": [
        {"type": "Normal", "reason": "Scheduled", "message": "ok", "count": 1,
         "lastTimestamp": "2026-11-10T10:00:00Z"},
        {"type": "Warning", "reason": "BackOff", "message": "restart", "count": 4,
         "lastTimestamp": "2026-11-10T11:00:00Z"}
    ]}"#;
    let events = parse_event_list(list.as_bytes());
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].reason.as_deref(), Some("BackOff"));
    assert_eq!(events[0].count, 4);
}

const CERTIFICATES_TABLE: &str = r#"{
  "kind": "Table", "apiVersion": "meta.k8s.io/v1",
  "metadata": {"resourceVersion": "7"},
  "columnDefinitions": [
    {"name": "Name", "type": "string", "format": "name", "priority": 0},
    {"name": "Ready", "type": "string", "priority": 0},
    {"name": "Secret", "type": "string", "priority": 0},
    {"name": "Issuer", "type": "string", "priority": 1},
    {"name": "Status", "type": "string", "priority": 1},
    {"name": "Age", "type": "date", "priority": 0}
  ],
  "rows": [
    {"cells": ["api", "True", "api-tls", "letsencrypt", "Certificate is up to date", "30d"],
     "object": {"kind": "Certificate", "metadata": {"name": "api", "namespace": "shop",
       "creationTimestamp": "2026-10-01T10:00:00Z"},
       "spec": {"secretName": "api-tls"},
       "status": {"notAfter": "2026-12-30T10:00:00Z", "renewalTime": "2026-11-30T10:00:00Z",
         "conditions": [{"type": "Ready", "status": "True"}]}}},
    {"cells": ["web", "False", "web-tls", "letsencrypt", "Issuing", "1h"],
     "object": {"kind": "Certificate", "metadata": {"name": "web", "namespace": "shop"},
       "status": {"notAfter": {"not": "a time"}}}}
  ]
}"#;

#[test]
fn certificates_read_their_expiry_from_status() {
    let kind = resource_kind(
        &crate::kinds::cert_manager::KINDS[0],
        kd_api::resources::KindCategory::Custom,
    );
    let mut converter = TableConverter::new(kind);
    let status = converter.status_columns();
    assert_eq!(status.len(), 2);
    let page = parse_table_with(CERTIFICATES_TABLE.as_bytes(), status).expect("table");
    converter.set_columns(page.columns.clone().expect("columns"));
    let names: Vec<&str> = converter
        .columns()
        .iter()
        .map(|column| column.name.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "Name", "Ready", "Secret", "Issuer", "Expires", "Renews", "Age", "Status"
        ]
    );
    let rows = converter.rows(&page);
    let expires = |row: &kd_api::resources::GenericRow| row.cells[4].clone();
    assert_eq!(
        expires(&rows[0]),
        CellValue::Date(
            crate::model::time::parse_rfc3339_millis("2026-12-30T10:00:00Z").expect("time")
        )
    );
    // A value that is not a time (an object) gives no cell.
    assert_eq!(expires(&rows[1]), CellValue::Empty);
    assert_eq!(rows[0].severity, Severity::Healthy);
    assert_eq!(rows[1].severity, Severity::Failing);

    // A watch event without columns keeps them, and its status cells follow.
    let line = r#"{"type": "MODIFIED", "object": {"kind": "Table", "apiVersion": "meta.k8s.io/v1",
          "rows": [{"cells": ["web", "True", "web-tls", "letsencrypt", "ok", "1h"],
            "object": {"metadata": {"name": "web", "namespace": "shop", "resourceVersion": "8"},
              "status": {"notAfter": "2027-01-01T00:00:00Z"}}}]}}"#;
    let TableWatchEvent::Upsert(event) =
        parse_watch_line_with(line.as_bytes(), false, status).expect("event")
    else {
        panic!("an upsert");
    };
    assert!(event.columns.is_none());
    let row = &converter.rows(&event)[0];
    assert!(
        matches!(row.cells[4], CellValue::Date(_)),
        "{:?}",
        row.cells
    );
    assert_eq!(row.cells[5], CellValue::Empty);

    // Another kind reads no status, even when the server sends it.
    let other = parse_table(CERTIFICATES_TABLE.as_bytes()).expect("table");
    assert_eq!(other.columns.expect("columns").len(), 6);
    assert_eq!(other.rows[0].cells.len(), 6);
}
