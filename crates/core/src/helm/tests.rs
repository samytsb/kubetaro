//! The releases over the in-memory API server: what is asked, what is shown, and what is
//! refused. Every release is invented.

use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use flate2::Compression;
use flate2::write::GzEncoder;
use futures_util::{StreamExt, stream};
use kd_api::helm::{columns, is_release, release_key};
use kd_api::resources::{CellValue, KindMode, KindStatus, ResourceKind};
use kd_api::rows::Severity;
use kd_api::view::ListView;
use kd_api::{Code, ObjectKey};
use serde_json::{Value, json};
use tokio::sync::Notify;

use super::content::decode;
use super::list::{Releases, follow};
use super::*;
use crate::decode_meta::{METADATA_MEDIA_TYPE, METADATA_OBJECT_MEDIA_TYPE};
use crate::kinds::builtin_kinds;
use crate::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use crate::live::{ApiTransport, RawObject, WatchEvent};
use crate::model::time::parse_rfc3339_millis;
use crate::resources::{KindFeed, ObjectOutcome, fetch_object, run_table};

const WITNESS: &str = "kd-witness-helm-value";

fn release_kind() -> ResourceKind {
    builtin_kinds()
        .into_iter()
        .find(is_releases)
        .expect("the kind of the releases")
}

/// The metadata of the Secret of one revision.
fn secret(namespace: &str, name: &str, revision: u32, status: &str, version: &str) -> Value {
    json!({
        "kind": "PartialObjectMetadata",
        "apiVersion": "meta.k8s.io/v1",
        "metadata": {
            "name": secret_name(name, revision),
            "namespace": namespace,
            "uid": format!("{namespace}-{name}-{revision}"),
            "resourceVersion": version,
            "creationTimestamp": format!("2026-03-0{revision}T10:00:00Z"),
            "labels": {
                "owner": "helm", "name": name, "status": status,
                "version": revision.to_string(), "modifiedAt": "1772359200",
                "team": "shop",
            },
        },
    })
}

fn page(items: &[Value]) -> FakeResponse {
    let body = json!({
        "kind": "PartialObjectMetadataList",
        "apiVersion": "meta.k8s.io/v1",
        "metadata": {"resourceVersion": "100"},
        "items": items,
    });
    FakeResponse::json(200, &body.to_string()).content_type(METADATA_MEDIA_TYPE)
}

/// Runs the table of the releases for a while and gives what it said.
async fn feeds(server: &FakeApiServer, namespace: Option<&str>) -> Vec<KindFeed> {
    let said = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&said);
    let transport: Arc<dyn ApiTransport> = Arc::new(server.clone());
    let table = run_table(
        transport,
        release_kind(),
        namespace.map(str::to_string),
        move |feed| sink.lock().expect("feeds").push(feed),
        Arc::new(Notify::new()),
    );
    let _ = tokio::time::timeout(Duration::from_secs(20), table).await;
    let said = said.lock().expect("feeds");
    said.clone()
}

fn rows(feeds: &[KindFeed]) -> Vec<&kd_api::GenericRow> {
    feeds
        .iter()
        .flat_map(|feed| match feed {
            KindFeed::Rows(rows) => rows.iter().collect(),
            KindFeed::Upsert(row) => vec![row.as_ref()],
            _ => Vec::new(),
        })
        .collect()
}

#[tokio::test(start_paused = true)]
async fn the_list_reads_labels_and_shows_one_row_per_release() {
    let server = FakeApiServer::new();
    let mut other = secret("shop", "api", 1, "deployed", "9");
    other["metadata"]["name"] = json!("made-by-hand");
    server.on(
        RouteMatch::get("/api/v1/secrets").query("limit", "500"),
        page(&[
            secret("shop", "web", 1, "superseded", "1"),
            secret("shop", "web", 3, "failed", "3"),
            secret("shop", "web", 2, "deployed", "2"),
            secret("billing", "web", 1, "deployed", "4"),
            other,
        ]),
    );
    server.on(
        RouteMatch::get("/api/v1/secrets").query("watch", "true"),
        FakeResponse::watch().then_hang(),
    );
    let feeds = feeds(&server, None).await;
    let rows = rows(&feeds);
    let shown: Vec<_> = rows
        .iter()
        .map(|row| (row.key.clone(), row.cells[1].clone(), row.cells[2].clone()))
        .collect();
    assert_eq!(
        shown,
        [
            (
                release_key("billing", "web"),
                CellValue::Text("deployed".to_string()),
                CellValue::Integer(1)
            ),
            (
                release_key("shop", "web"),
                CellValue::Text("failed".to_string()),
                CellValue::Integer(3)
            ),
        ]
    );
    assert_eq!(rows[1].severity, Severity::Failing);
    assert!(rows[1].marks.contains(ListView::Failing));
    // Only the labels the user added.
    assert_eq!(rows[1].labels, [("team".to_string(), "shop".to_string())]);
    assert!(rows.iter().all(|row| row.uid.is_none()));
    assert!(matches!(
        feeds.last(),
        Some(KindFeed::ListDone {
            mode: KindMode::Watching
        })
    ));
    // Metadata only, and only the Secrets of Helm.
    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    for request in &requests {
        assert_eq!(request.path, "/api/v1/secrets");
        assert_eq!(
            request.query_value("labelSelector").as_deref(),
            Some("owner=helm")
        );
    }
    assert_eq!(requests[0].accept(), Some(METADATA_MEDIA_TYPE));
    assert_eq!(requests[1].accept(), Some(METADATA_OBJECT_MEDIA_TYPE));
}

#[tokio::test(start_paused = true)]
async fn an_upgrade_and_an_uninstall_show_as_they_happen() {
    let server = FakeApiServer::new();
    server.on(
        RouteMatch::get("/api/v1/namespaces/shop/secrets").query("limit", "500"),
        page(&[secret("shop", "web", 1, "deployed", "1")]),
    );
    let event =
        |status, revision, version| secret("shop", "web", revision, status, version).to_string();
    server.on(
        RouteMatch::get("/api/v1/namespaces/shop/secrets").query("watch", "true"),
        FakeResponse::watch()
            .event("ADDED", &event("pending-upgrade", 2, "2"))
            .event("MODIFIED", &event("superseded", 1, "3"))
            .event("MODIFIED", &event("deployed", 2, "4"))
            .event("DELETED", &event("superseded", 1, "5"))
            .event("DELETED", &event("uninstalled", 2, "6"))
            .then_hang(),
    );
    let feeds = feeds(&server, Some("shop")).await;
    let statuses: Vec<_> = rows(&feeds)
        .iter()
        .map(|row| match &row.cells[1] {
            CellValue::Text(status) => status.clone(),
            other => panic!("a status: {other:?}"),
        })
        .collect();
    assert_eq!(
        statuses,
        [
            "deployed",
            "pending-upgrade",
            "pending-upgrade",
            "deployed",
            "deployed"
        ]
    );
    // Any change of any revision changes the row: its detail reads the history again.
    let versions: Vec<_> = rows(&feeds)
        .iter()
        .map(|row| row.resource_version.clone())
        .collect();
    assert!(versions.windows(2).all(|pair| pair[0] != pair[1]));
    assert_eq!(
        feeds.last(),
        Some(&KindFeed::Delete(release_key("shop", "web")))
    );
}

#[tokio::test(start_paused = true)]
async fn an_operation_that_was_cut_becomes_a_warning_while_the_list_is_open() {
    let of = |name: &str, status: &str| {
        let secret = secret("shop", name, 2, status, "2");
        WatchEvent::InitApplied(RawObject::from_json(secret.to_string()).expect("an object"))
    };
    let started = parse_rfc3339_millis("2026-03-02T10:00:00Z").expect("a time");
    // What the API server sends of a release that stays as it is, and when.
    let events = [
        (0, WatchEvent::InitStarted),
        (0, of("api", "deployed")),
        (0, of("web", "pending-upgrade")),
        (1, WatchEvent::InitDone),
        (14, WatchEvent::Bookmark),
        (15, WatchEvent::Bookmark),
        (16, WatchEvent::Heartbeat),
    ];
    let mut minutes = events.clone().map(|(minute, _)| minute).into_iter();
    let clock = move || started + minutes.next().expect("an event") * 60_000;
    let events = stream::iter(events.map(|(_, event)| event)).chain(stream::pending());
    let mut said = Vec::new();
    let mut sink = |feed: KindFeed| said.push(feed);
    let refresh = Notify::new();
    let held = Releases::new(release_kind());
    let table = follow(Box::pin(events), held, clock, &mut sink, &refresh);
    let _ = tokio::time::timeout(Duration::from_secs(1), table).await;
    let shown: Vec<_> = rows(&said)
        .iter()
        .map(|row| (row.key.name.as_str(), row.severity))
        .collect();
    assert_eq!(
        shown,
        [
            ("api", Severity::Healthy),
            ("web", Severity::Progressing),
            ("web", Severity::Progressing),
            ("web", Severity::Warning),
            ("web", Severity::Warning),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn a_refused_list_says_so() {
    let server = FakeApiServer::new();
    server.always(
        RouteMatch::get("/api/v1/secrets"),
        FakeResponse::kube_status(403, "Forbidden", "no"),
    );
    let feeds = feeds(&server, None).await;
    assert_eq!(
        feeds.first(),
        Some(&KindFeed::Status(KindStatus::Forbidden {
            verb: "list".to_string()
        }))
    );
}

#[tokio::test(start_paused = true)]
async fn the_detail_reads_the_history_from_the_labels() {
    let server = FakeApiServer::new();
    server.on(
        RouteMatch::get("/api/v1/namespaces/shop/secrets")
            .query("labelSelector", "owner=helm,name=web")
            .accept(METADATA_MEDIA_TYPE),
        page(&[
            secret("shop", "web", 1, "superseded", "1"),
            secret("shop", "web", 2, "deployed", "2"),
        ]),
    );
    let key = release_key("shop", "web");
    let outcome = fetch_object(&server, &release_kind(), &key).await;
    let ObjectOutcome::Found(object) = outcome else {
        panic!("a release: {outcome:?}");
    };
    let summary = summary_of(&object).expect("a history");
    let revisions: Vec<_> = summary
        .history
        .iter()
        .map(|revision| (revision.revision, revision.status.as_str()))
        .collect();
    assert_eq!(revisions, [(2, "deployed"), (1, "superseded")]);
    assert_eq!(summary.more, 0);
    // No uid: no write can name it.
    assert_eq!(object.pointer("/metadata/uid"), None);
    assert_eq!(server.requests().len(), 1);
}

/// A server that sends the Secrets in full, whatever is asked: refused before any use.
#[tokio::test(start_paused = true)]
async fn a_full_answer_is_refused_by_the_detail() {
    let server = FakeApiServer::new();
    let mut full = secret("shop", "web", 1, "deployed", "1");
    full["kind"] = json!("Secret");
    full["data"] = json!({"release": STANDARD.encode(WITNESS)});
    let body = json!({"kind": "SecretList", "metadata": {}, "items": [full]});
    server.always(
        RouteMatch::get("/api/v1/namespaces/shop/secrets"),
        FakeResponse::json(200, &body.to_string()),
    );
    let key = release_key("shop", "web");
    assert!(matches!(
        fetch_object(&server, &release_kind(), &key).await,
        ObjectOutcome::Failed(Code::WatchMetadataUnsupported, _)
    ));
}

#[tokio::test(start_paused = true)]
async fn a_history_the_server_fails_to_give_was_not_read() {
    let server = FakeApiServer::new();
    server.always(
        RouteMatch::get("/api/v1/namespaces/shop/secrets"),
        FakeResponse::kube_status(500, "InternalError", "etcd is gone"),
    );
    let key = release_key("shop", "web");
    let outcome = fetch_object(&server, &release_kind(), &key).await;
    let ObjectOutcome::Failed(code, params) = outcome else {
        panic!("a failure: {outcome:?}");
    };
    assert_eq!(code, Code::ReadFailed);
    assert_eq!(params.get("name").map(String::as_str), Some("web"));
}

#[tokio::test(start_paused = true)]
async fn a_name_that_is_not_a_label_is_never_sent() {
    let server = FakeApiServer::new();
    for name in ["", "web,owner!=helm", "a b", "a/b"] {
        let outcome = fetch_object(&server, &release_kind(), &release_key("shop", name)).await;
        assert_eq!(outcome, ObjectOutcome::Absent, "{name}");
    }
    assert!(server.requests().is_empty());
}

// ---------------------------------------------------------------- the content

fn release_json() -> Value {
    json!({
        "name": "web",
        "namespace": "shop",
        "version": 3,
        "info": {
            "description": "Upgrade complete",
            "status": "deployed",
            "notes": "\nOpen https://shop.example.com\n",
        },
        "chart": {
            "metadata": {"name": "web", "version": "1.4.2", "appVersion": "2.0"},
            "templates": [{"name": "templates/x.yaml", "data": "ignored"}],
            "values": {
                "replicas": 1,
                "image": {"repository": "shop/web", "tag": "latest"},
                "probe": {"path": "/"},
                "tolerations": ["a", "b"],
            },
        },
        "config": {
            "replicas": 3,
            "image": {"tag": "2.0"},
            "probe": null,
            "password": WITNESS,
        },
        "manifest": format!(
            "---\n# Source: web/templates/deploy.yaml\napiVersion: apps/v1\nkind: Deployment\n\
             metadata:\n  labels:\n    name: not-this\n  name: web\nspec:\n  template:\n    \
             metadata:\n      name: nor-this\n---\n# Source: web/templates/secret.yaml\n\
             apiVersion: v1\nkind: Secret\nmetadata:\n    name: \"web-db\" # quoted\n    \
             namespace: 'other'\nstringData:\n  password: {WITNESS}\n---\n# empty\n"
        ),
    })
}

/// A release as Helm stores it: base64 of gzip of JSON.
fn packed(release: &Value) -> String {
    STANDARD.encode(gzip(release.to_string().as_bytes()))
}

fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(bytes).expect("gzip");
    encoder.finish().expect("gzip")
}

fn full_secret(data: &Value) -> FakeResponse {
    let body = json!({
        "kind": "Secret",
        "apiVersion": "v1",
        "metadata": {"name": secret_name("web", 3), "namespace": "shop", "resourceVersion": "7"},
        "type": "helm.sh/release.v1",
        "data": data,
    });
    FakeResponse::json(200, &body.to_string())
}

const SECRET_PATH: &str = "/api/v1/namespaces/shop/secrets/sh.helm.release.v1.web.v3";

#[tokio::test]
async fn the_content_of_one_revision_is_one_get() {
    let server = FakeApiServer::new();
    server.on(
        RouteMatch::get(SECRET_PATH),
        full_secret(&json!({"release": STANDARD.encode(packed(&release_json()))})),
    );
    let outcome = read_content(&server, &release_key("shop", "web"), 3).await;
    // What a log could print never holds a value.
    assert!(!format!("{outcome:?}").contains(WITNESS));
    let ContentOutcome::Read(content) = outcome else {
        panic!("a content: {outcome:?}");
    };
    let chart = content.chart.as_ref().expect("a chart");
    assert_eq!(
        (chart.name.as_str(), chart.version.as_str()),
        ("web", "1.4.2")
    );
    assert_eq!(chart.app_version.as_deref(), Some("2.0"));
    let text = |value: &Option<kd_api::RevealedValue>| {
        value.as_ref().expect("a text").expose().to_string()
    };
    assert_eq!(text(&content.description), "Upgrade complete");
    assert_eq!(text(&content.notes), "Open https://shop.example.com");
    assert_eq!(
        text(&content.user_values),
        format!("image:\n  tag: \"2.0\"\npassword: {WITNESS}\nprobe: null\nreplicas: 3\n")
    );
    // As `helm get values --all`: maps merge, a null removes the default.
    assert_eq!(
        text(&content.all_values),
        format!(
            "image:\n  repository: shop/web\n  tag: \"2.0\"\npassword: {WITNESS}\nreplicas: 3\n\
             tolerations:\n  - a\n  - b\n"
        )
    );
    let objects: Vec<_> = content
        .objects
        .iter()
        .map(|object| {
            (
                object.api_version.as_str(),
                object.kind.as_str(),
                object.namespace.as_deref(),
                object.name.as_str(),
            )
        })
        .collect();
    assert_eq!(
        objects,
        [
            ("apps/v1", "Deployment", None, "web"),
            ("v1", "Secret", Some("other"), "web-db"),
        ]
    );
    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, SECRET_PATH);
}

#[tokio::test]
async fn a_refused_or_strange_answer_gives_a_code() {
    let release = release_key("shop", "web");
    let code = async |response: FakeResponse| {
        let server = FakeApiServer::new();
        server.on(RouteMatch::get(SECRET_PATH), response);
        match read_content(&server, &release, 3).await {
            ContentOutcome::Failed { code, params } => {
                assert!(!format!("{params:?}").contains(WITNESS));
                code
            }
            read => panic!("no content expected: {read:?}"),
        }
    };
    assert_eq!(
        code(FakeResponse::kube_status(403, "Forbidden", "no")).await,
        Code::RevealForbidden
    );
    assert_eq!(
        code(FakeResponse::kube_status(404, "NotFound", "no")).await,
        Code::RevealSecretAbsent
    );
    // Another key, and a text that is not a release.
    assert_eq!(
        code(full_secret(&json!({"password": STANDARD.encode(WITNESS)}))).await,
        Code::RevealInvalidAnswer
    );
    assert_eq!(
        code(full_secret(&json!({"release": STANDARD.encode(WITNESS)}))).await,
        Code::RevealInvalidAnswer
    );
    // A name that cannot be in a path, or another kind: nothing is sent.
    let server = FakeApiServer::new();
    for key in [
        release_key("shop", "../../pods"),
        release_key("", "web"),
        ObjectKey::namespaced(kd_api::Kind::Secret, "shop", "web"),
    ] {
        assert!(matches!(
            read_content(&server, &key, 3).await,
            ContentOutcome::Failed {
                code: Code::ProtectedInvalidTarget,
                ..
            }
        ));
    }
    assert!(server.requests().is_empty());
}

#[test]
fn a_content_is_unpacked_with_a_limit() {
    let refused = |bytes: &[u8]| decode(STANDARD.encode(bytes).as_bytes(), "web", 3).err();
    // More than the limit, small once compressed: refused from the size it announces.
    let bomb = gzip(&vec![b' '; MAX_CONTENT_BYTES + 1]);
    assert!(bomb.len() < 64 * 1024);
    assert_eq!(refused(&bomb), Some(Code::RevealTooLarge));
    // The same, which says it holds 10 bytes: nothing is read past them.
    let mut lying = bomb;
    let end = lying.len() - 4;
    lying[end..].copy_from_slice(&10u32.to_le_bytes());
    assert_eq!(refused(&lying), Some(Code::RevealTooLarge));
    // Cut (the size it announces is then any number), or changed on the way.
    let whole = gzip(release_json().to_string().as_bytes());
    assert!(refused(&whole[..whole.len() / 2]).is_some());
    let mut changed = whole.clone();
    let sum = changed.len() - 8;
    changed[sum] ^= 1;
    assert_eq!(refused(&changed), Some(Code::RevealInvalidAnswer));
    assert_eq!(refused(&whole), None);
    // Helm also reads a content that is not compressed.
    assert_eq!(refused(release_json().to_string().as_bytes()), None);
}

#[test]
fn a_content_of_another_revision_is_refused() {
    let packed = packed(&release_json());
    assert!(decode(packed.as_bytes(), "web", 3).is_ok());
    assert!(matches!(
        decode(packed.as_bytes(), "web", 2),
        Err(Code::RevealInvalidAnswer)
    ));
    assert!(matches!(
        decode(packed.as_bytes(), "api", 3),
        Err(Code::RevealInvalidAnswer)
    ));
}

#[test]
fn a_release_without_values_or_notes_shows_none() {
    let content = decode(
        packed(&json!({"name": "web", "version": 3, "config": {}, "info": {"notes": " \n"}}))
            .as_bytes(),
        "web",
        3,
    )
    .expect("a content");
    assert_eq!(content.user_values, None);
    assert_eq!(content.all_values, None);
    assert_eq!(content.notes, None);
    assert_eq!(content.chart, None);
    assert!(content.objects.is_empty());
}

// ---------------------------------------------------------------- the kind

#[test]
fn the_releases_are_listed_when_the_secrets_can_be() {
    let mut kinds = builtin_kinds();
    let release = kinds.last().cloned().expect("a kind");
    assert!(is_release(release.kind));
    assert!(release.namespaced && release.can_list && release.can_watch);
    kinds.retain(|kind| !kind.is_secret());
    kinds.retain(|kind| !is_releases(kind));
    let before = kinds.len();
    add_releases(&mut kinds);
    assert_eq!(kinds.len(), before);
}

#[test]
fn an_operation_that_lasts_needs_attention() {
    use crate::kinds::{RowCells, enricher_for};
    use kd_api::resources::{ColumnDef, ColumnType};
    let kind = release_kind();
    let hooks = enricher_for(&kind);
    let columns: Vec<ColumnDef> = [columns::STATUS, columns::UPDATED]
        .map(|name| ColumnDef {
            name: name.to_string(),
            column_type: ColumnType::String,
            format: String::new(),
            priority: 0,
        })
        .to_vec();
    let severity = |status: &str, minutes: i64| {
        let cells = [CellValue::Text(status.to_string()), CellValue::Date(0)];
        hooks.severity(
            &kind,
            RowCells {
                columns: &columns,
                cells: &cells,
                now: Some(minutes * 60_000),
            },
        )
    };
    assert_eq!(severity("deployed", 60), Severity::Healthy);
    assert_eq!(severity("failed", 0), Severity::Failing);
    assert_eq!(severity("pending-upgrade", 2), Severity::Progressing);
    assert_eq!(severity("pending-upgrade", 20), Severity::Warning);
    assert_eq!(severity("uninstalling", 2), Severity::Progressing);
    assert_eq!(severity("uninstalled", 60), Severity::Unknown);
    assert_eq!(severity("superseded", 60), Severity::Unknown);
}
