//! Table parsing (with and without columnDefinitions), the 406 fallback, sort and the
//! browser.

use std::sync::Arc;
use std::time::Duration;

use kd_api::resources::{
    CellValue, ColumnDef, ColumnType, KindList, KindMode, KindStatus, KindViewCell, ResourceId,
    ResourceKind,
};
use kd_api::rows::Severity;
use kd_api::search::SearchQuery;
use kd_api::view::{NamespaceFilter, SortColumn, SortDirection, SortSpec, TableId};
use kd_api::{Code, Command, CommandMessage, Generation, Kind};
use tokio::sync::Notify;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::Instant;

use super::*;
use crate::kinds::{KindRef, RelationContext, resource_kind};
use crate::live::TransportError;
use crate::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use crate::model::{PodIndex, State};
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

/// The server gives "Created At" and a date to a kind without columns of its own (Roles,
/// ClusterRoles): the list shows an age, and says so, as the lists beside it.
#[test]
fn a_creation_date_is_an_age_and_is_named_so() {
    const ROLES_TABLE: &str = r#"{
      "kind": "Table", "apiVersion": "meta.k8s.io/v1", "metadata": {"resourceVersion": "9"},
      "columnDefinitions": [
        {"name": "Name", "type": "string", "format": "name", "priority": 0},
        {"name": "Created At", "type": "date", "priority": 0}
      ],
      "rows": [
        {"cells": ["reader", "2026-11-10T10:00:00Z"],
         "object": {"metadata": {"name": "reader", "namespace": "shop",
           "creationTimestamp": "2026-11-10T10:00:00Z"}}}
      ]
    }"#;
    let roles = resource_kind(
        &KindRef::namespaced("rbac.authorization.k8s.io", "v1", "roles", "Role"),
        kd_api::resources::KindCategory::Access,
    );
    let page = parse_table(ROLES_TABLE.as_bytes()).expect("a table");
    let mut converter = TableConverter::new(roles);
    let source = page.columns.clone().expect("columns");
    assert!(converter.set_columns(source.clone()));
    assert!(!converter.set_columns(source), "the same columns");
    let names: Vec<&str> = converter
        .columns()
        .iter()
        .map(|column| column.name.as_str())
        .collect();
    assert_eq!(names, ["Name", "Age"]);
    let row = &converter.rows(&page)[0];
    assert_eq!(
        row.created_at.map(CellValue::Date),
        Some(row.cells[1].clone())
    );
}

/// The date of a CRD is its creation, beside its other columns; the "Created At" of a custom
/// kind can be another date.
#[test]
fn a_crd_has_an_age_and_a_custom_kind_keeps_its_column() {
    let kind = |group: &'static str, plural: &'static str, name: &'static str| {
        resource_kind(
            &KindRef::cluster(group, "v1", plural, name),
            kd_api::resources::KindCategory::Cluster,
        )
    };
    let names = |kind: ResourceKind, columns: &[&str]| -> Vec<String> {
        let mut converter = TableConverter::new(kind);
        let source = columns.iter().map(|name| ColumnDef {
            name: name.to_string(),
            column_type: ColumnType::String,
            format: String::new(),
            priority: 0,
        });
        converter.set_columns(source.collect());
        let columns = converter.columns().iter();
        columns.map(|column| column.name.clone()).collect()
    };
    let crds = kind(
        "apiextensions.k8s.io",
        "customresourcedefinitions",
        "CustomResourceDefinition",
    );
    assert_eq!(
        names(crds, &["Name", "Scope", "Versions", "Created At"]),
        ["Name", "Scope", "Versions", "Age"]
    );
    let backups = kind("example.com", "backups", "Backup");
    let columns = ["Name", "State", "Created At"];
    assert_eq!(names(backups.clone(), &columns), columns);
    // Some CRDs write it in capitals.
    assert_eq!(
        names(backups, &["Name", "AGE", "Status", "Ready"]),
        ["Name", "Age", "Status", "Ready"]
    );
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
fn cells_sort_by_their_type_and_the_search_reads_every_cell_and_the_labels() {
    let (converter, page) = converter_with_page();
    let rows = converter.rows(&page);
    let (web, api) = (&rows[0], &rows[1]);
    // Up-to-date: 3 > 1.
    assert!(web.compare_by(api, SortColumn::Cell(2)).is_gt());
    // Age: api is younger, so its age is smaller.
    assert!(api.compare_by(web, SortColumn::Cell(3)).is_lt());
    let matches = |row: &kd_api::resources::GenericRow, text: &str| {
        row.matches_filter(&SearchQuery::parse(text))
    };
    assert!(matches(web, "2/3"));
    // "Containers" is of priority 1: hidden by default, searched all the same.
    assert!(matches(web, "NGINX"));
    assert!(matches(web, "shop"));
    // The labels: `key=value` exactly, a key alone; every term must match.
    assert!(matches(web, "app=web shop"));
    assert!(matches(web, "app"));
    assert!(!matches(web, "app=we"));
    assert!(!matches(api, "app=web"));
    assert!(!matches(web, "shop nginx api"));
}

#[test]
fn the_browser_lists_then_watches_and_publishes() {
    let (converter, page) = converter_with_page();
    let cell = KindViewCell::default();
    let mut browser = KindBrowser::new();
    browser.set_context_gen(1);
    browser.open(deployments(), NamespaceFilter::all());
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

    // The clock of the computer is set back: the list goes on at once.
    let gone = rows_key(&converter, &page, 1);
    browser.apply(KindFeed::Delete(gone));
    browser.publish(&cell, 1_000, false);
    assert_eq!(cell.load().table.row_count(), 0);
}

/// Listing the same kind in another scope (its namespace alone, after a refusal) keeps
/// its filter, its sort and its saved view (the tab the UI shows stays true); another
/// kind starts on "All".
#[test]
fn another_namespace_of_the_same_kind_keeps_the_saved_view() {
    let mut browser = KindBrowser::new();
    browser.set_context_gen(1);
    browser.open(deployments(), NamespaceFilter::all());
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
    browser.open(deployments(), NamespaceFilter::one("shop"));
    browser.publish(&cell, 2_000, true);
    assert_eq!(
        cell.load().table.view,
        kd_api::view::ListView::Unavailable,
        "the namespace token keeps the view"
    );
    // What the other namespaces hold is not known: the page has to know it.
    assert_eq!(cell.load().scope, NamespaceFilter::one("shop"));
    let services = resource_kind(
        &KindRef::namespaced("", "v1", "services", "Service"),
        kd_api::resources::KindCategory::Network,
    );
    browser.open(services, NamespaceFilter::all());
    browser.publish(&cell, 3_000, true);
    assert_eq!(cell.load().table.view, kd_api::view::ListView::All);
}

/// The namespace picked limits the rows of a namespaced kind in memory, as on the Pods
/// list: the view and its table say it (palette "show in list" reads the table), the
/// choices keep every namespace listed, and it stays when another kind opens (a
/// cluster-scoped kind ignores it) or the table closes.
#[test]
fn the_namespace_picked_filters_in_memory_and_stays_across_kinds() {
    let (converter, page) = converter_with_page();
    let mut rows = converter.rows(&page);
    rows[1].key.namespace = Some("web".to_string());
    let cell = KindViewCell::default();
    let mut browser = KindBrowser::new();
    browser.set_context_gen(1);
    browser.open(deployments(), NamespaceFilter::all());
    browser.apply(KindFeed::ListStarted);
    browser.apply(KindFeed::Columns {
        columns: converter.columns().to_vec(),
        primary: converter.primary_columns(),
        table_format: true,
    });
    browser.apply(KindFeed::Rows(rows));
    browser.apply(KindFeed::ListDone {
        mode: KindMode::Watching,
    });
    let web = NamespaceFilter::one("web");
    assert!(browser.set_namespace(web.clone()));
    assert!(!browser.set_namespace(web.clone()), "unchanged");
    assert!(browser.scope().is_all(), "still listed in every namespace");
    browser.publish(&cell, 1_000, true);
    let view = cell.load();
    assert!(view.scope.is_all());
    assert_eq!(view.namespace, web);
    assert_eq!(view.table.namespace, web);
    assert_eq!(view.table.unfiltered_count, 2);
    let names: Vec<&str> = view
        .table
        .rows
        .iter()
        .map(|row| row.key.name.as_str())
        .collect();
    assert_eq!(names, ["api"]);
    assert_eq!(view.namespaces, ["shop".to_string(), "web".to_string()]);

    let services = resource_kind(
        &KindRef::namespaced("", "v1", "services", "Service"),
        kd_api::resources::KindCategory::Network,
    );
    browser.open(services.clone(), NamespaceFilter::all());
    browser.publish(&cell, 2_000, true);
    assert_eq!(browser.namespace(), &web);
    assert_eq!(cell.load().namespace, web);
    assert_eq!(cell.load().table.namespace, web);

    let nodes = resource_kind(
        &KindRef::cluster("", "v1", "nodes", "Node"),
        kd_api::resources::KindCategory::Cluster,
    );
    browser.open(nodes, NamespaceFilter::all());
    browser.publish(&cell, 3_000, true);
    assert!(cell.load().namespace.is_all(), "a cluster-scoped kind");
    assert!(cell.load().table.namespace.is_all());

    browser.close();
    browser.open(services, NamespaceFilter::all());
    browser.publish(&cell, 4_000, true);
    assert_eq!(cell.load().namespace, web);
    browser.set_namespace(NamespaceFilter::all());
    browser.publish(&cell, 5_000, true);
    assert!(cell.load().namespace.is_all());
}

/// A row of `kind` with this uid.
fn uid_row(
    kind: &kd_api::ResourceKind,
    namespace: &str,
    name: &str,
    uid: &str,
) -> kd_api::resources::GenericRow {
    kd_api::resources::GenericRow {
        key: kd_api::ObjectKey::namespaced(kd_api::Kind::Resource(kind.id), namespace, name),
        uid: Some(uid.to_string()),
        resource_version: None,
        cells: Vec::new(),
        primary_cells: 0,
        created_at: None,
        deleting_at: None,
        severity: kd_api::rows::Severity::Healthy,
        marks: Default::default(),
        labels: Vec::new(),
        owners: Vec::new(),
        volume: None,
        meters: Default::default(),
        deleted: false,
    }
}

/// The checked rows: another namespace of the same kind keeps them (hidden until their
/// rows are read, then only the ones that still exist), another kind or another context
/// drops them, and an object replaced under the same name loses its own.
#[test]
fn checked_rows_follow_their_objects_across_namespaces() {
    use kd_api::view::CheckChange;

    let kind = deployments();
    let row = |namespace: &str, name: &str, uid: &str| uid_row(&kind, namespace, name, uid);
    let list = |browser: &mut KindBrowser, rows: Vec<kd_api::resources::GenericRow>| {
        browser.apply(KindFeed::ListStarted);
        browser.apply(KindFeed::Rows(rows));
        browser.apply(KindFeed::ListDone {
            mode: KindMode::Watching,
        });
    };
    let check_all = |browser: &mut KindBrowser, serial: u64| {
        let message = CommandMessage {
            generation: Generation {
                context_gen: 1,
                view_gen: 0,
            },
            body: Command::CheckRows {
                table: TableId::Resources,
                serial,
                change: CheckChange::Shown { checked: true },
            },
        };
        assert_eq!(
            browser.handle_command(&message),
            crate::table::CommandOutcome::Applied
        );
    };
    let names = |browser: &KindBrowser| -> Vec<String> {
        browser.checked().into_iter().map(|key| key.name).collect()
    };
    let cell = KindViewCell::default();
    let mut browser = KindBrowser::new();
    browser.set_context_gen(1);
    browser.open(kind.clone(), NamespaceFilter::all());
    list(
        &mut browser,
        vec![
            row("shop", "api", "u1"),
            row("shop", "gone", "u2"),
            row("shop", "new", "u3"),
            row("web", "front", "u4"),
        ],
    );
    check_all(&mut browser, 7);
    assert_eq!(names(&browser), ["api", "gone", "new", "front"]);

    // The same kind in one namespace: every check is hidden while the rows are read, and
    // the order is not frozen by them.
    browser.open(kind.clone(), NamespaceFilter::one("shop"));
    browser.publish(&cell, 1_000, true);
    let checks = cell.load().table.checks.clone();
    assert_eq!((checks.serial, checks.hidden), (7, 4));
    assert!(!cell.load().table.frozen);
    list(
        &mut browser,
        vec![row("shop", "new", "u3-again"), row("shop", "api", "u1")],
    );
    browser.publish(&cell, 2_000, true);
    let view = cell.load();
    assert_eq!(
        names(&browser),
        ["api", "front"],
        "one is gone, one is another object under the same name"
    );
    assert_eq!(view.table.checks.hidden, 1, "front is not in this scope");
    assert!(view.table.frozen);
    assert_eq!(view.table.pending_updates, 0);

    // A replacement seen by the watch, even when the two rows look the same.
    browser.apply(KindFeed::Upsert(Box::new(row("shop", "api", "u1"))));
    assert_eq!(names(&browser), ["api", "front"]);
    browser.apply(KindFeed::Upsert(Box::new(row("shop", "api", "u9"))));
    assert_eq!(names(&browser), ["front"]);

    // Another kind, then another context: nothing stays checked.
    let services = resource_kind(
        &KindRef::namespaced("", "v1", "services", "Service"),
        kd_api::resources::KindCategory::Network,
    );
    browser.open(services.clone(), NamespaceFilter::all());
    assert!(browser.checked().is_empty());
    list(&mut browser, vec![uid_row(&services, "web", "front", "u5")]);
    check_all(&mut browser, 8);
    browser.set_context_gen(1);
    assert_eq!(browser.checked().len(), 1, "the same context");
    browser.set_context_gen(2);
    assert!(browser.checked().is_empty());
}

fn rows_key(converter: &TableConverter, page: &TablePage, index: usize) -> kd_api::ObjectKey {
    converter.key_of(&page.rows[index].meta)
}

fn pod_in(namespace: &str) -> kd_api::ObjectKey {
    kd_api::ObjectKey::namespaced(Kind::Pod, namespace, "web")
}

/// The Events of any kind read as those of a Pod: the newest first, and what looks like a
/// token taken out of their message.
#[tokio::test]
async fn events_are_read_newest_first_without_their_tokens() {
    let server = FakeApiServer::new();
    server.always(
        RouteMatch::get("/api/v1/namespaces/shop/events")
            .query("fieldSelector", "involvedObject.uid=u-web"),
        FakeResponse::json(
            200,
            r#"{"kind": "EventList", "apiVersion": "v1", "metadata": {}, "items": [
                {"metadata": {"name": "web.1", "namespace": "shop"},
                 "type": "Normal", "reason": "Scheduled", "message": "ok", "count": 1,
                 "lastTimestamp": "2026-11-10T10:00:00Z"},
                {"metadata": {"name": "web.2", "namespace": "shop"},
                 "type": "Warning", "reason": "BackOff", "count": 4,
                 "message": "denied for Bearer kd-witness-token",
                 "lastTimestamp": "2026-11-10T11:00:00Z"}
            ]}"#,
        ),
    );
    let events = fetch_events(&server, &pod_in("shop"), "u-web").await;
    let events = events.expect("the events");
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].reason.as_deref(), Some("BackOff"));
    assert_eq!(events[0].count, 4);
    assert_eq!(
        events[0].message.as_deref(),
        Some("denied for Bearer [redacted]")
    );
    assert_eq!(events[1].message.as_deref(), Some("ok"));

    server.on(
        RouteMatch::get("/api/v1/namespaces/web/events"),
        FakeResponse::kube_status(403, "Forbidden", "events is forbidden"),
    );
    assert_eq!(
        fetch_events(&server, &pod_in("web"), "u-web").await,
        Err((Code::RbacForbidden, Some(403)))
    );
}

/// An `EventList` of the Events numbered `numbers`, one second apart, in the order of their
/// names; `next` gives the page after it.
fn event_page(numbers: std::ops::Range<u32>, next: &str) -> FakeResponse {
    let items: Vec<serde_json::Value> = numbers
        .map(|number| {
            serde_json::json!({
                "metadata": {"name": format!("web.{number:03}"), "namespace": "shop"},
                "type": "Normal", "reason": format!("Step{number}"), "count": 1,
                "lastTimestamp": format!("2026-11-10T10:{:02}:{:02}Z", number / 60, number % 60),
            })
        })
        .collect();
    let page = serde_json::json!({"kind": "EventList", "apiVersion": "v1",
        "metadata": {"continue": next}, "items": items});
    FakeResponse::json(200, &page.to_string())
}

/// The tab has every Event of the object, and so has its count: the pages come in the order of
/// the names, the newest one can be in the last.
#[tokio::test]
async fn every_page_of_the_events_is_read() {
    let events = "/api/v1/namespaces/shop/events";
    let server = FakeApiServer::new();
    server.always(
        RouteMatch::get(events).query("continue", "next+page"),
        event_page(25..30, ""),
    );
    server.always(RouteMatch::get(events), event_page(0..25, "next+page"));
    let read = fetch_events(&server, &pod_in("shop"), "u-web").await;
    let read = read.expect("the events");
    let reasons: Vec<&str> = (read.iter())
        .filter_map(|event| event.reason.as_deref())
        .collect();
    let newest_first: Vec<String> = (0..30)
        .rev()
        .map(|number| format!("Step{number}"))
        .collect();
    assert_eq!(reasons, newest_first);
    let asked = server.requests_to(events);
    assert_eq!(asked.len(), 2);
    assert!(asked.iter().all(|request| {
        request.query_value("fieldSelector").as_deref() == Some("involvedObject.uid=u-web")
    }));
}

/// A read cut in its middle says why, beside the Events it has.
#[tokio::test]
async fn a_page_of_the_events_that_fails_is_told() {
    let events = "/api/v1/namespaces/shop/events";
    let server = FakeApiServer::new();
    server.always(
        RouteMatch::get(events).query("continue", "next"),
        FakeResponse::kube_status(500, "InternalError", "etcd is gone"),
    );
    server.always(RouteMatch::get(events), event_page(0..3, "next"));
    let read = read_events(&server, "u-web", Some("shop")).await;
    assert_eq!(
        (read.events.len(), read.failed),
        (3, Some(Code::ReadFailed))
    );
    let held = fetch_events(&server, &pod_in("shop"), "u-web").await;
    assert_eq!(held.expect("those read").len(), 3);
}

/// The message of a condition, and the one of an Event opened from the list of the Events.
#[test]
fn the_messages_of_a_detail_lose_their_tokens() {
    let events = resource_kind(
        &KindRef::namespaced("", "v1", "events", "Event"),
        kd_api::resources::KindCategory::Cluster,
    );
    let state = State::default();
    let context = RelationContext {
        state: &state,
        pods: &PodIndex::from_state(&state),
        kinds: &KindList::default(),
        rows: &[],
    };
    for (kind, object) in [
        (
            deployments(),
            serde_json::json!({
                "metadata": {"name": "web", "namespace": "shop"},
                "status": {"conditions": [{"type": "Progressing", "status": "False",
                    "message": "denied for Bearer kd-witness-token"}]},
            }),
        ),
        (
            events,
            serde_json::json!({
                "metadata": {"name": "web", "namespace": "shop"},
                "message": "denied for Bearer kd-witness-token",
            }),
        ),
    ] {
        let view = resource_detail_view(
            &kind,
            &kd_api::ObjectKey::namespaced(kind.kind, "shop", "web"),
            ObjectState::Found(&object),
            Vec::new(),
            &context,
            0,
        );
        let shown = format!("{view:?}");
        assert!(
            shown.contains("denied for Bearer [redacted]"),
            "{}: {shown}",
            kind.name
        );
        assert!(!shown.contains("witness"), "{}", kind.name);
    }
}

fn argo_kind(plural: &'static str, name: &'static str) -> kd_api::ResourceKind {
    resource_kind(
        &KindRef::namespaced("argoproj.io", "v1alpha1", plural, name),
        kd_api::resources::KindCategory::Custom,
    )
}

/// The summary of `object`, a `kind` named `shop/web`, while the app holds `rows`.
fn summary_with(
    kind: &kd_api::ResourceKind,
    object: &serde_json::Value,
    rows: &[kd_api::resources::GenericRow],
) -> kd_api::resources::ResourceSummary {
    let service = KindRef::namespaced("", "v1", "services", "Service");
    let kinds = KindList {
        kinds: vec![
            deployments(),
            resource_kind(&service, kd_api::resources::KindCategory::Network),
            argo_kind("applications", "Application"),
            argo_kind("applicationsets", "ApplicationSet"),
            argo_kind("rollouts", "Rollout"),
        ],
        ..KindList::default()
    };
    let state = State::default();
    let context = RelationContext {
        state: &state,
        pods: &PodIndex::from_state(&state),
        kinds: &kinds,
        rows,
    };
    let view = resource_detail_view(
        kind,
        &kd_api::ObjectKey::namespaced(kind.kind, "shop", "web"),
        ObjectState::Found(object),
        Vec::new(),
        &context,
        0,
    );
    let kd_api::detail::DetailSummary::Resource(summary) = view.summary else {
        panic!("a summary");
    };
    summary
}

#[test]
fn the_conditions_of_an_application_set_lose_the_secrets_of_their_addresses() {
    let set = serde_json::json!({
        "metadata": {"name": "web", "namespace": "shop"},
        "status": {"conditions": [{"type": "ParametersGenerated", "status": "False",
            "message": "Get \"https://bot:witness@git.example.com/envs.git?x=1\": 401"}]},
    });
    let summary = summary_with(&argo_kind("applicationsets", "ApplicationSet"), &set, &[]);
    assert_eq!(
        summary.conditions[0].message.as_deref(),
        Some("Get \"https://git.example.com/envs.git?…\": 401")
    );
}

/// `True` is the bad state of some: the tab draws the message of those.
#[test]
fn a_condition_that_is_true_keeps_its_message() {
    let object = serde_json::json!({
        "metadata": {"name": "web", "namespace": "shop"},
        "status": {"conditions": [{"type": "ReplicaFailure", "status": "True",
            "message": "denied for Bearer kd-witness-token"}]},
    });
    let summary = summary_with(&deployments(), &object, &[]);
    assert_eq!(
        summary.conditions[0].message.as_deref(),
        Some("denied for Bearer [redacted]")
    );
}

/// The Applications the app holds tell an Argo CD that lists none.
#[test]
fn an_application_set_without_a_list_is_read_with_the_applications_the_app_holds() {
    let kind = argo_kind("applicationsets", "ApplicationSet");
    let set = serde_json::json!({
        "metadata": {"name": "web", "namespace": "shop", "uid": "u-set"},
        "status": {"conditions": [{"type": "ResourcesUpToDate", "status": "True"}]},
    });
    let page = r#"{
      "kind": "Table", "apiVersion": "meta.k8s.io/v1", "metadata": {"resourceVersion": "7"},
      "columnDefinitions": [{"name": "Name", "type": "string", "format": "name", "priority": 0}],
      "rows": [{"cells": ["web-prod"], "object": {"kind": "Application", "metadata": {
        "name": "web-prod", "namespace": "shop", "ownerReferences": [{"kind": "ApplicationSet",
          "name": "web", "uid": "u-set", "controller": true}]}}}]
    }"#;
    let page = parse_table(page.as_bytes()).expect("table");
    let mut converter = TableConverter::new(argo_kind("applications", "Application"));
    converter.set_columns(page.columns.clone().expect("columns"));
    let rows = converter.rows(&page);
    let listed = |rows: &[kd_api::resources::GenericRow]| {
        let summary = summary_with(&kind, &set, rows);
        summary.application_set.expect("a set").listed
    };
    assert!(listed(&[]));
    assert!(!listed(&rows));
}

/// What the spec of a Rollout names: the workload it takes its Pods from and its Services.
#[test]
fn a_rollout_is_related_to_its_workload_and_to_its_services() {
    let related = |spec: serde_json::Value| -> Vec<(String, String, bool)> {
        let rollout = serde_json::json!({
            "metadata": {"name": "web", "namespace": "shop"}, "spec": spec});
        summary_with(&argo_kind("rollouts", "Rollout"), &rollout, &[])
            .relations
            .into_iter()
            .map(|object| {
                assert_eq!(object.namespace.as_deref(), Some("shop"));
                (object.kind_name, object.name, object.key.is_some())
            })
            .collect()
    };
    let service = |name: &str| ("Service".to_string(), name.to_string(), true);
    assert_eq!(
        related(serde_json::json!({
            "workloadRef": {"apiVersion": "apps/v1", "kind": "Deployment", "name": "source"},
            "strategy": {"canary": {"stableService": "web", "canaryService": "web-canary"}},
        })),
        [
            ("Deployment".to_string(), "source".to_string(), true),
            service("web"),
            service("web-canary"),
        ]
    );
    assert_eq!(
        related(serde_json::json!({"strategy": {"blueGreen": {
            "activeService": "web", "previewService": "web-preview"}}})),
        [service("web"), service("web-preview")]
    );
    assert_eq!(
        related(serde_json::json!({"strategy": {"blueGreen": {
            "activeService": "web", "previewService": "web"}}})),
        [service("web")]
    );
    assert_eq!(
        related(serde_json::json!({"strategy": {"canary": {"steps": [{"setWeight": 20}]}}})),
        []
    );
    // Two Services that take turns at being the stable one.
    assert_eq!(
        related(serde_json::json!({"strategy": {"canary": {"pingPong": {
            "pingService": "web-ping", "pongService": "web-pong"}}}})),
        [service("web-ping"), service("web-pong")]
    );
}

/// The list says what the detail says: without a token, nor the password of an address.
#[test]
fn the_messages_of_a_list_lose_their_tokens() {
    let raw = "Bearer kd-witness-token refused by https://bot:witness@example.com/x?token=witness";
    for (kind, column) in [
        (KindRef::namespaced("", "v1", "events", "Event"), "Message"),
        (crate::kinds::cert_manager::KINDS[0], "Status"),
        // The message of `Ready` for Flux, and what a kind the app does not know prints.
        (
            KindRef::namespaced(
                "kustomize.toolkit.fluxcd.io",
                "v1",
                "kustomizations",
                "Kustomization",
            ),
            "Status",
        ),
        (
            KindRef::namespaced("example.com", "v1", "widgets", "Widget"),
            "Last error",
        ),
    ] {
        let kind = resource_kind(&kind, kd_api::resources::KindCategory::Custom);
        let table = serde_json::json!({
            "kind": "Table", "apiVersion": "meta.k8s.io/v1",
            "columnDefinitions": [
                {"name": "Name", "type": "string", "format": "name", "priority": 0},
                {"name": column, "type": "string", "priority": 0}],
            "rows": [{"cells": ["web", raw], "object": {"metadata": {
                "name": "web", "namespace": "shop"}}}],
        });
        let page = parse_table(table.to_string().as_bytes()).expect("table");
        let mut converter = TableConverter::new(kind);
        converter.set_columns(page.columns.clone().expect("columns"));
        let rows = converter.rows(&page);
        assert_eq!(
            rows[0].cell_named(converter.columns(), column),
            Some(&CellValue::Text(
                "Bearer [redacted] refused by https://example.com/x?…".to_string()
            )),
            "{column}"
        );
    }
}

/// The names of RBAC hold `:` and capitals: they are read as they are. A name that would make
/// the request another one is not sent.
#[tokio::test]
async fn an_object_whose_name_holds_a_colon_is_read() {
    let roles = resource_kind(
        &KindRef::cluster(
            "rbac.authorization.k8s.io",
            "v1",
            "clusterroles",
            "ClusterRole",
        ),
        kd_api::resources::KindCategory::Access,
    );
    let key = |name: &str| kd_api::ObjectKey {
        kind: roles.kind,
        namespace: None,
        name: name.to_string(),
    };
    let server = FakeApiServer::new();
    for name in ["system:node", "system::Leader-locking"] {
        let path = format!("/apis/rbac.authorization.k8s.io/v1/clusterroles/{name}");
        let role = serde_json::json!({"kind": "ClusterRole", "metadata": {"name": name}});
        server.on(
            RouteMatch::get(&path),
            FakeResponse::json(200, &role.to_string()),
        );
        let outcome = fetch_object(&server, &roles, &key(name)).await;
        let ObjectOutcome::Found(object) = outcome else {
            panic!("{name}: {outcome:?}");
        };
        assert_eq!(object["metadata"]["name"], name);
    }
    let sent = server.requests().len();
    let long = "a".repeat(254);
    for name in [
        "",
        ".",
        "..",
        "../secrets",
        "..\\secrets",
        "a/b",
        "a%2fb",
        "a?x",
        "a#x",
        "a b",
        "é",
        &long,
    ] {
        let outcome = fetch_object(&server, &roles, &key(name)).await;
        assert!(
            matches!(outcome, ObjectOutcome::Failed(Code::ReadFailed, _)),
            "{name}: {outcome:?}"
        );
    }
    assert_eq!(server.requests().len(), sent, "nothing else is sent");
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

/// The CRD of Argo Rollouts prints replicas only: the phase, the step and the weight come from
/// the object, and nothing of its Pod template is kept.
#[test]
fn rollouts_read_their_step_and_weight_from_the_object() {
    let table = r#"{
      "kind": "Table", "apiVersion": "meta.k8s.io/v1", "metadata": {"resourceVersion": "7"},
      "columnDefinitions": [
        {"name": "Name", "type": "string", "format": "name", "priority": 0},
        {"name": "Desired", "type": "integer", "priority": 0},
        {"name": "Available", "type": "integer", "priority": 0},
        {"name": "Age", "type": "date", "priority": 0}
      ],
      "rows": [
        {"cells": ["api", 10, 10, "30d"], "object": {"kind": "Rollout",
           "metadata": {"name": "api", "namespace": "shop"},
           "spec": {"template": {"spec": {"containers": [{"env": [{"value": "s3cret"}]}]}},
             "strategy": {"canary": {"steps": [{"setWeight": 20}, {"pause": {}}]}}},
           "status": {"phase": "Paused", "currentPodHash": "new", "stableRS": "old",
             "currentStepIndex": 1, "replicas": 10, "updatedReplicas": 2}}},
        {"cells": ["web", 3, 3, "30d"], "object": {"kind": "Rollout",
           "metadata": {"name": "web", "namespace": "shop"},
           "spec": {"strategy": {"blueGreen": {"activeService": "web"}}},
           "status": {"phase": "Degraded"}}},
        {"cells": ["seen-by-nobody", 1, 0, "1s"], "object": {"kind": "Rollout",
           "metadata": {"name": "seen-by-nobody", "namespace": "shop"}}}
      ]
    }"#;
    let kind = resource_kind(
        &crate::kinds::KindRef::namespaced("argoproj.io", "v1alpha1", "rollouts", "Rollout"),
        kd_api::resources::KindCategory::Custom,
    );
    let mut converter = TableConverter::new(kind);
    let page = parse_table_with(table.as_bytes(), converter.status_columns()).expect("table");
    assert!(!format!("{page:?}").contains("s3cret"));
    converter.set_columns(page.columns.clone().expect("columns"));
    let place = |name: &str| {
        converter
            .columns()
            .iter()
            .position(|column| column.name == name)
            .expect("a column")
    };
    let (phase, step, weight) = (place("Phase"), place("Step"), place("Weight (%)"));
    let rows = converter.rows(&page);
    let cells = |row: usize| {
        let cells = &rows[row].cells;
        [&cells[phase], &cells[step], &cells[weight]].map(|cell| format!("{cell:?}"))
    };
    assert_eq!(
        cells(0),
        [r#"Text("Paused")"#, r#"Text("2/2")"#, "Integer(20)"]
    );
    assert_eq!(cells(1), [r#"Text("Degraded")"#, "Empty", "Empty"]);
    assert_eq!(cells(2), ["Empty", "Empty", "Empty"]);
    let severities: Vec<Severity> = rows.iter().map(|row| row.severity).collect();
    assert_eq!(
        severities,
        [Severity::Warning, Severity::Failing, Severity::Unknown]
    );
}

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

/// The built-in kinds the sidebar lists since the hidden kinds were added read like any
/// kind of the generic browser: one LIST page in `Table` form with the metadata of each
/// row, then one WATCH from its version, both with the one `Table` media type and no
/// body; nothing else reaches the cluster. A CertificateSigningRequest (cluster-scoped)
/// shows its condition right after its name, a Lease (namespaced) the columns of the
/// server.
#[tokio::test(start_paused = true)]
async fn a_hidden_built_in_kind_is_listed_then_watched_as_a_table() {
    use crate::live::ApiTransport;

    let columns_of = |names: &[&str]| -> Vec<serde_json::Value> {
        names
            .iter()
            .map(|name| serde_json::json!({"name": name, "type": "string", "priority": 0}))
            .collect()
    };
    // The columns of the servers, in their order.
    let csr_columns = columns_of(&[
        "Name",
        "Age",
        "SignerName",
        "Requestor",
        "RequestedDuration",
        "Condition",
    ]);
    let lease_columns = columns_of(&["Name", "Holder", "Age"]);
    let csr_table = serde_json::json!({
        "kind": "Table", "apiVersion": "meta.k8s.io/v1", "metadata": {"resourceVersion": "300"},
        "columnDefinitions": csr_columns,
        "rows": [{"cells": ["csr-7x2", "5m", "kubernetes.io/kube-apiserver-client-kubelet",
                "system:node:worker-1", "<none>", "Approved,Issued"],
            "object": {"kind": "PartialObjectMetadata", "apiVersion": "meta.k8s.io/v1",
                "metadata": {"name": "csr-7x2", "uid": "u-csr",
                    "creationTimestamp": "2026-12-17T10:00:00Z"}}}]
    });
    let lease_table = serde_json::json!({
        "kind": "Table", "apiVersion": "meta.k8s.io/v1", "metadata": {"resourceVersion": "41"},
        "columnDefinitions": lease_columns,
        "rows": [{"cells": ["worker-1", "worker-1", "10d"],
            "object": {"kind": "PartialObjectMetadata", "apiVersion": "meta.k8s.io/v1",
                "metadata": {"name": "worker-1", "namespace": "kube-node-lease", "uid": "u-lease",
                    "creationTimestamp": "2026-12-07T10:00:00Z"}}}]
    });
    let cases = [
        (
            "certificatesigningrequests",
            "/apis/certificates.k8s.io/v1/certificatesigningrequests",
            csr_table,
            "300",
            vec![
                "Name",
                "Condition",
                "SignerName",
                "Requestor",
                "RequestedDuration",
                "Age",
            ],
            None,
        ),
        (
            "leases",
            "/apis/coordination.k8s.io/v1/leases",
            lease_table,
            "41",
            vec!["Name", "Holder", "Age"],
            Some("kube-node-lease"),
        ),
    ];
    for (plural, path, table, version, expected, namespace) in cases {
        let kind = crate::kinds::builtin_kinds()
            .into_iter()
            .find(|kind| kind.plural == plural)
            .expect("a kind of a group file");
        let server = FakeApiServer::new();
        server.on(
            RouteMatch::get(path).query("limit", "500"),
            FakeResponse::json(200, &table.to_string()),
        );
        server.on(
            RouteMatch::get(path).query("watch", "true"),
            FakeResponse::watch().then_hang(),
        );
        let transport: Arc<dyn ApiTransport> = Arc::new(server.clone());
        let (sender, mut feeds) = tokio::sync::mpsc::unbounded_channel();
        let task = tokio::spawn(run_table(
            transport,
            kind,
            None,
            move |feed| {
                let _ = sender.send(feed);
            },
            Arc::new(tokio::sync::Notify::new()),
        ));
        let mut shown = Vec::new();
        let mut rows = Vec::new();
        loop {
            match feeds.recv().await.expect("a feed") {
                KindFeed::Columns {
                    columns, primary, ..
                } => {
                    shown = columns[..primary]
                        .iter()
                        .map(|column| column.name.clone())
                        .collect();
                }
                KindFeed::Rows(page) => rows.extend(page),
                KindFeed::ListDone { mode } => {
                    assert_eq!(mode, KindMode::Watching, "{plural}");
                    break;
                }
                KindFeed::ListStarted => {}
                other => panic!("{plural}: {other:?}"),
            }
        }
        // The watch starts from the version of the list.
        for _ in 0..100 {
            if server.requests().len() >= 2 {
                break;
            }
            tokio::task::yield_now().await;
        }
        task.abort();
        assert_eq!(shown, expected, "{plural}");
        assert_eq!(rows.len(), 1, "{plural}");
        assert_eq!(rows[0].key.namespace.as_deref(), namespace, "{plural}");
        let requests = server.requests();
        assert_eq!(requests.len(), 2, "{plural}: {requests:?}");
        for request in &requests {
            assert_eq!(request.method, http::Method::GET, "{plural}");
            assert_eq!(request.path, path);
            assert_eq!(request.accept(), Some(TABLE_MEDIA_TYPE), "{plural}");
            assert_eq!(
                request.headers.get_all(http::header::ACCEPT).iter().count(),
                1
            );
            assert!(request.headers.get(http::header::CONTENT_TYPE).is_none());
            assert!(request.body.is_empty(), "{plural}");
        }
        assert_eq!(
            requests[0].query.as_deref(),
            Some("limit=500&includeObject=Metadata"),
            "{plural}"
        );
        assert_eq!(
            requests[1].query,
            Some(format!(
                "watch=true&timeoutSeconds=300&allowWatchBookmarks=true\
                 &resourceVersion={version}&includeObject=Metadata"
            )),
            "{plural}"
        );
        assert!(server.unmatched().is_empty(), "{plural}");
    }
}

/// The collection of the Deployments of every namespace.
const DEPLOYMENTS: &str = "/apis/apps/v1/deployments";

/// The table loop of the Deployments over `server`, whose list holds one row: what it says,
/// and its "Refresh".
fn follow_deployments(server: &FakeApiServer) -> (UnboundedReceiver<KindFeed>, Arc<Notify>) {
    server.always(
        RouteMatch::get(DEPLOYMENTS).query("limit", "500"),
        FakeResponse::json(
            200,
            r#"{"kind": "Table", "metadata": {"resourceVersion": "100"},
                "columnDefinitions": [{"name": "Name", "type": "string", "format": "name"}],
                "rows": [{"cells": ["web"],
                          "object": {"metadata": {"name": "web", "namespace": "shop"}}}]}"#,
        ),
    );
    let (sender, feeds) = tokio::sync::mpsc::unbounded_channel();
    let refresh = Arc::new(Notify::new());
    tokio::spawn(run_table(
        Arc::new(server.clone()),
        deployments(),
        None,
        move |feed| {
            let _ = sender.send(feed);
        },
        Arc::clone(&refresh),
    ));
    (feeds, refresh)
}

/// The next status the loop says, `None` when it says none for a minute.
async fn next_status(feeds: &mut UnboundedReceiver<KindFeed>) -> Option<KindStatus> {
    let status = async {
        loop {
            if let KindFeed::Status(status) = feeds.recv().await.expect("the loop runs") {
                return status;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(60), status)
        .await
        .ok()
}

/// The watch requests of the Deployments.
fn watches(server: &FakeApiServer) -> usize {
    server
        .requests_to(DEPLOYMENTS)
        .iter()
        .filter(|request| request.query_value("watch").is_some())
        .count()
}

#[tokio::test(start_paused = true)]
async fn the_failure_of_a_watch_goes_when_the_next_one_opens() {
    let server = FakeApiServer::new();
    let watch = RouteMatch::get(DEPLOYMENTS).query("watch", "true");
    server.on(
        watch.clone(),
        FakeResponse::watch().then_fail(TransportError::BodyInterrupted),
    );
    server.on(
        watch.clone(),
        FakeResponse::kube_status(503, "ServiceUnavailable", "starting"),
    );
    server.always(watch, FakeResponse::watch().then_hang());
    let (mut feeds, _refresh) = follow_deployments(&server);
    let failed = Some(KindStatus::Failed {
        code: Code::WatchError,
    });
    assert_eq!(next_status(&mut feeds).await, failed);
    assert_eq!(next_status(&mut feeds).await, failed);
    assert_eq!(next_status(&mut feeds).await, Some(KindStatus::Ok));
    assert_eq!(next_status(&mut feeds).await, None, "said once");
    assert_eq!(watches(&server), 3);
}

#[tokio::test(start_paused = true)]
async fn refresh_does_not_wait_for_the_next_try_of_a_failed_watch() {
    let server = FakeApiServer::new();
    server.always(
        RouteMatch::get(DEPLOYMENTS).query("watch", "true"),
        FakeResponse::kube_status(503, "ServiceUnavailable", "starting"),
    );
    let (mut feeds, refresh) = follow_deployments(&server);
    // The sixth failure waits for 30 s.
    for _ in 0..6 {
        assert!(matches!(
            next_status(&mut feeds).await,
            Some(KindStatus::Failed { .. })
        ));
    }
    let asked = Instant::now();
    refresh.notify_one();
    while feeds.recv().await.expect("the loop runs") != KindFeed::ListStarted {}
    assert!(
        asked.elapsed() < Duration::from_secs(1),
        "{:?}",
        asked.elapsed()
    );
}

#[tokio::test(start_paused = true)]
async fn a_watch_that_worked_and_broke_is_tried_again_at_once() {
    let server = FakeApiServer::new();
    server.always(
        RouteMatch::get(DEPLOYMENTS).query("watch", "true"),
        FakeResponse::watch()
            .event(
                "BOOKMARK",
                r#"{"kind":"Table","metadata":{"resourceVersion":"101"}}"#,
            )
            .then_fail(TransportError::BodyInterrupted),
    );
    let (mut feeds, _refresh) = follow_deployments(&server);
    let started = Instant::now();
    let mut failures = 0;
    while failures < 6 {
        let status = next_status(&mut feeds).await.expect("a status");
        failures += usize::from(status != KindStatus::Ok);
    }
    // One second before each try: the wait does not grow from one break to the next.
    assert!(
        started.elapsed() <= Duration::from_secs(6),
        "{:?}",
        started.elapsed()
    );
}

#[tokio::test(start_paused = true)]
async fn a_server_that_closes_each_watch_at_once_is_asked_less_and_less() {
    let server = FakeApiServer::new();
    server.always(
        RouteMatch::get(DEPLOYMENTS).query("watch", "true"),
        FakeResponse::watch().delay(Duration::from_millis(100)),
    );
    let (mut feeds, _refresh) = follow_deployments(&server);
    // Nothing failed: the server answers, and the rows are those of the list.
    assert_eq!(next_status(&mut feeds).await, None);
    let sent = watches(&server);
    assert!((3..=8).contains(&sent), "{sent} watches in a minute");
}

/// The first list after a 410 is asked at once, the next ones wait.
#[tokio::test(start_paused = true)]
async fn a_server_that_answers_gone_to_each_watch_is_listed_less_and_less() {
    let gone = [
        FakeResponse::kube_status(410, "Expired", "too old resource version"),
        FakeResponse::watch().event("ERROR", r#"{"kind":"Status","code":410}"#),
    ];
    for answer in gone {
        let server = FakeApiServer::new();
        let watch = RouteMatch::get(DEPLOYMENTS).query("watch", "true");
        for _ in 0..40 {
            server.on(watch.clone(), answer.clone());
        }
        server.always(watch, FakeResponse::watch().then_hang());
        let started = Instant::now();
        let (mut feeds, _refresh) = follow_deployments(&server);
        let mut lists = Vec::new();
        while started.elapsed() < Duration::from_secs(60) && lists.len() < 41 {
            let feed = tokio::time::timeout(Duration::from_secs(60), feeds.recv());
            if let Ok(Some(KindFeed::ListStarted)) = feed.await {
                lists.push(started.elapsed());
            }
        }
        assert!((3..=12).contains(&lists.len()), "{lists:?}");
        assert!(lists[1] < Duration::from_millis(100), "{lists:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_quiet_watch_that_ends_in_its_time_resumes_at_once() {
    let server = FakeApiServer::new();
    server.always(
        RouteMatch::get(DEPLOYMENTS).query("watch", "true"),
        FakeResponse::watch().chunk_after(Duration::from_secs(300), ""),
    );
    let (_feeds, _refresh) = follow_deployments(&server);
    tokio::time::sleep(Duration::from_millis(600_500)).await;
    assert_eq!(watches(&server), 3);
}

/// The volumes of the claims fill their rows, whatever comes first, sort them the fullest
/// first, and never count as a change of the objects.
#[test]
fn the_claims_show_how_full_their_volumes_are() {
    use std::collections::HashMap;
    use std::sync::Arc;

    use kd_api::volume_usage::{Unmeasured, VolumeUse};

    use crate::model::State;
    use crate::usage_history::{MeasuredVolume, MountedClaims, Volumes, VolumesSeen};

    const GI: u64 = 1 << 30;
    let mut kind = deployments();
    kind.id = kd_api::ResourceId::of("", "persistentvolumeclaims");
    kind.kind = kd_api::Kind::Resource(kind.id);
    kind.name = "PersistentVolumeClaim".to_string();
    kind.group = String::new();
    kind.plural = "persistentvolumeclaims".to_string();
    let columns = |names: &[&str]| -> Vec<kd_api::resources::ColumnDef> {
        names
            .iter()
            .map(|name| kd_api::resources::ColumnDef {
                name: name.to_string(),
                column_type: ColumnType::String,
                format: String::new(),
                priority: 0,
            })
            .collect()
    };
    let row = |name: &str, status: &str, capacity: &str| kd_api::resources::GenericRow {
        cells: [name, status, capacity]
            .map(|text| CellValue::Text(text.to_string()))
            .to_vec(),
        ..uid_row(&kind, "shop", name, name)
    };
    let measured = |used: u64, size: u64| MeasuredVolume {
        used: used * GI,
        size: Some(size * GI),
        capacity: size * GI,
        inodes: None,
        forecast: None,
    };
    let claim = |name: &str| ("shop".to_string(), name.to_string());
    let seen = |full: u64| VolumesSeen {
        volumes: Some(Arc::new(Volumes {
            at: 1,
            namespaces: Vec::new(),
            measured: HashMap::from([
                (claim("half"), measured(5, 10)),
                (claim("full"), measured(full, 10)),
                (claim("disk"), measured(100, 500)),
            ]),
        })),
        mounted: Arc::new(MountedClaims::of(&State::default(), None)),
    };

    let cell = KindViewCell::default();
    let mut browser = KindBrowser::new();
    browser.open(kind.clone(), NamespaceFilter::all());
    browser.apply(KindFeed::ListStarted);
    browser.apply(KindFeed::Columns {
        columns: columns(&["Name", "Status", "Capacity"]),
        primary: 3,
        table_format: true,
    });
    browser.apply(KindFeed::Rows(vec![
        row("half", "Bound", "10Gi"),
        row("silent", "Bound", "10Gi"),
    ]));
    browser.publish(&cell, 1_000, true);
    assert!(
        cell.load()
            .table
            .rows
            .iter()
            .all(|row| row.volume.is_none())
    );

    browser.set_volumes(seen(9));
    browser.apply(KindFeed::Rows(vec![
        row("full", "Bound", "10Gi"),
        row("disk", "Bound", "10Gi"),
        row("idle", "Bound", "10Gi"),
        row("wait", "Pending", ""),
    ]));
    browser.apply(KindFeed::ListDone {
        mode: KindMode::Watching,
    });
    let message = CommandMessage {
        generation: Generation {
            context_gen: 0,
            view_gen: 0,
        },
        body: Command::SetSort {
            table: TableId::Resources,
            sort: SortSpec {
                column: SortColumn::Filled,
                direction: SortDirection::Descending,
            },
        },
    };
    browser.handle_command(&message);
    browser.publish(&cell, 2_000, true);
    let shown: Vec<(String, Option<Unmeasured>, Option<u32>, bool)> = cell
        .load()
        .table
        .rows
        .iter()
        .map(|row| match row.volume.expect("the volumes were read") {
            VolumeUse::Measured(meter) => (
                row.key.name.clone(),
                None,
                meter.permille(),
                meter.shared_disk,
            ),
            VolumeUse::Unmeasured { why } => (row.key.name.clone(), Some(why), None, false),
        })
        .collect();
    let without = |name: &str, why| (name.to_string(), Some(why), None, false);
    assert_eq!(
        shown,
        [
            ("full".to_string(), None, Some(900), false),
            ("half".to_string(), None, Some(500), false),
            ("disk".to_string(), None, Some(200), true),
            without("idle", Unmeasured::Unmounted),
            without("silent", Unmeasured::Unmounted),
            without("wait", Unmeasured::Unbound),
        ]
    );

    // A new reading: published, and only the rows that moved are other ones.
    browser.set_volumes(seen(9));
    assert!(!browser.publish(&cell, 3_000, true).rows);
    browser.set_volumes(seen(10));
    assert!(browser.publish(&cell, 4_000, true).rows);
    // The Prometheus is gone.
    browser.set_volumes(VolumesSeen::default());
    browser.publish(&cell, 5_000, true);
    assert!(
        cell.load()
            .table
            .rows
            .iter()
            .all(|row| row.volume.is_none())
    );
}
