//! Going back to a version of an Argo CD Application, over `FakeApiServer`: one `GET`, then
//! one JSON `PATCH` of its `operation` field, word for word what the server of Argo CD
//! writes. Each of its refusals sends nothing.

use http::Method;
use kd_api::Code;
use kd_api::codes::param;
use kd_core::application::{read_rollback, send_rollback};
use kd_core::confirmed::WriteObject;
use kd_core::live::fake::{FakeApiServer, FakeResponse, RecordedRequest, RouteMatch};
use serde_json::{Value, json};

const UID: &str = "0b7c1d4e-5f60-4a1b-9c2d-3e4f5a6b7c8d";
const PATH: &str = "/apis/argoproj.io/v1alpha1/namespaces/argocd/applications/shop";

fn object() -> WriteObject {
    WriteObject {
        group: "argoproj.io".to_string(),
        version: "v1alpha1".to_string(),
        plural: "applications".to_string(),
        namespace: Some("argocd".to_string()),
        name: "shop".to_string(),
        uid: UID.to_string(),
        kind_name: "Application".to_string(),
    }
}

/// A source whose settings hold a password and a `null` that must both come back.
fn source() -> Value {
    json!({
        "repoURL": "https://git.example.com/shop.git", "path": "deploy", "targetRevision": "main",
        "helm": {"valuesObject": {"db": {"password": "s3cret", "host": null}}},
    })
}

fn sources() -> Value {
    json!([
        {"repoURL": "https://charts.example.com", "chart": "shop", "targetRevision": "1.x"},
        {"repoURL": "https://git.example.com/values.git", "ref": "values"},
    ])
}

/// An Application with four versions: 7 (an old one, without a source), 8 (several
/// sources), 9 and 10, the one in place.
fn application() -> Value {
    json!({
        "apiVersion": "argoproj.io/v1alpha1",
        "kind": "Application",
        "metadata": {"name": "shop", "namespace": "argocd", "uid": UID, "resourceVersion": "4711"},
        "spec": {
            "source": {"repoURL": "https://git.example.com/shop.git", "path": "new"},
            "syncPolicy": {
                "syncOptions": ["CreateNamespace=true"],
                "retry": {"limit": 2},
            },
        },
        "status": {
            "operationState": {"phase": "Succeeded"},
            "history": [
                {"id": 7, "revision": "aaa", "deployedAt": "2026-12-20T10:00:00Z"},
                {"id": 8, "revisions": ["1.4.0", "bbb"], "deployedAt": "2026-12-21T10:00:00Z",
                    "source": {"repoURL": ""}, "sources": sources()},
                {"id": 9, "revision": "ccc", "deployedAt": "2026-12-22T10:00:00Z",
                    "source": source()},
                {"id": 10, "revision": "ddd", "deployedAt": "2026-12-23T10:00:00Z",
                    "source": source()},
            ],
        },
    })
}

/// A server that holds `read` and takes every change.
fn holding(read: &Value) -> FakeApiServer {
    let server = FakeApiServer::new();
    server.always(
        RouteMatch::get(PATH),
        FakeResponse::json(200, &read.to_string()),
    );
    server.always(
        RouteMatch::new(Method::PATCH, PATH),
        FakeResponse::json(200, "{}"),
    );
    server
}

fn changes(server: &FakeApiServer) -> Vec<RecordedRequest> {
    server
        .requests()
        .into_iter()
        .filter(|sent| sent.method != Method::GET)
        .collect()
}

/// The one change that takes the Application back to `version`.
async fn sent(version: u64, prune: bool) -> Value {
    let server = holding(&application());
    let shown = read_rollback(&server, &object(), version)
        .await
        .expect("what the popup shows");
    assert_eq!((shown.from.id, shown.to.id), (10, version));
    assert!(changes(&server).is_empty(), "the popup changes nothing");
    let status = send_rollback(&server, &object(), &shown, prune, "jane@example.com").await;
    assert_eq!(status, Ok(200));
    let sent = changes(&server);
    let [patch] = sent.as_slice() else {
        panic!("{sent:?}");
    };
    assert_eq!((&patch.method, patch.path.as_str()), (&Method::PATCH, PATH));
    assert_eq!(
        patch
            .headers
            .get("content-type")
            .and_then(|value| value.to_str().ok()),
        Some("application/json-patch+json")
    );
    // The popup read it, and the button read it again.
    assert_eq!(server.requests().len(), 3);
    serde_json::from_slice(&patch.body).expect("a JSON patch")
}

#[tokio::test]
async fn a_version_comes_back_as_the_server_of_argo_cd_asks_for_it() {
    assert_eq!(
        sent(9, false).await,
        json!([
            {"op": "replace", "path": "/metadata/uid", "value": UID},
            {"op": "replace", "path": "/metadata/resourceVersion", "value": "4711"},
            {"op": "add", "path": "/operation", "value": {
                "initiatedBy": {"username": "jane@example.com"},
                "sync": {
                    "revision": "ccc",
                    // Word for word, the `null` too.
                    "source": source(),
                    "syncOptions": ["CreateNamespace=true"],
                    // No hook runs, and Argo CD writes no retry.
                    "syncStrategy": {"apply": {}},
                    "prune": false,
                },
            }},
        ])
    );
}

#[tokio::test]
async fn a_version_with_several_sources_comes_back_with_all_of_them() {
    let patch = sent(8, true).await;
    assert_eq!(
        patch.pointer("/2/value/sync"),
        Some(&json!({
            "revisions": ["1.4.0", "bbb"],
            "sources": sources(),
            "syncOptions": ["CreateNamespace=true"],
            "syncStrategy": {"apply": {}},
            "prune": true,
        }))
    );
}

#[tokio::test]
async fn each_refusal_of_argo_cd_sends_nothing() {
    let with = |pointer: &str, field: &str, value: Value| {
        let mut changed = application();
        changed
            .pointer_mut(pointer)
            .and_then(Value::as_object_mut)
            .expect("an object")
            .insert(field.to_string(), value);
        changed
    };
    let deleting = with(
        "/metadata",
        "deletionTimestamp",
        json!("2026-12-24T10:00:00Z"),
    );
    let automated = with("/spec/syncPolicy", "automated", json!({"prune": true}));
    let asked = with("", "operation", json!({"sync": {}}));
    let running = with("/status/operationState", "phase", json!("Running"));
    for (read, version, code) in [
        (&deleting, 9, Code::WriteBeingDeleted),
        (&automated, 9, Code::WriteAutoSync),
        (&application(), 6, Code::WriteRevisionGone),
        (&application(), 7, Code::WriteRevisionNoSource),
        (&asked, 9, Code::WriteSyncRunning),
        (&running, 9, Code::WriteSyncRunning),
        (&application(), 10, Code::WriteRevisionCurrent),
    ] {
        // The popup was opened before: the button is refused too.
        let shown = read_rollback(&holding(&application()), &object(), 9)
            .await
            .map(|mut shown| {
                shown.to.id = version;
                shown
            })
            .expect("the popup");
        let server = holding(read);
        let popup = read_rollback(&server, &object(), version)
            .await
            .expect_err("no popup");
        let button = send_rollback(&server, &object(), &shown, false, "jane")
            .await
            .expect_err("no rollback");
        for refused in [popup, button] {
            assert_eq!(refused.code, code);
            assert_eq!(
                refused.params.get(param::NAME).map(String::as_str),
                Some("shop")
            );
            let numbered = matches!(
                code,
                Code::WriteRevisionGone | Code::WriteRevisionNoSource | Code::WriteRevisionCurrent
            );
            assert_eq!(
                refused.params.get(param::REVISION),
                numbered.then(|| version.to_string()).as_ref()
            );
        }
        assert!(changes(&server).is_empty(), "{code:?}");
    }
}

/// Argo CD turned the automatic sync off (3.1): the version can come back.
#[tokio::test]
async fn an_automatic_sync_turned_off_refuses_nothing() {
    let mut read = application();
    read["spec"]["syncPolicy"]["automated"] = json!({"enabled": false, "prune": true});
    let shown = read_rollback(&holding(&read), &object(), 9).await;
    assert_eq!(shown.map(|shown| shown.to.id), Ok(9));
}

#[tokio::test]
async fn an_application_that_changed_since_the_popup_is_left_alone() {
    let shown = read_rollback(&holding(&application()), &object(), 9)
        .await
        .expect("the popup");
    // Somebody deployed a newer version in between.
    let mut newer = application();
    newer["status"]["history"]
        .as_array_mut()
        .expect("the history")
        .push(json!({"id": 11, "revision": "eee", "source": source()}));
    let server = holding(&newer);
    let refused = send_rollback(&server, &object(), &shown, false, "jane")
        .await
        .expect_err("a conflict");
    assert_eq!(refused.code, Code::WriteConflict);
    assert!(changes(&server).is_empty());

    // Written between the read and the patch: the server says so.
    let server = FakeApiServer::new();
    server.always(
        RouteMatch::get(PATH),
        FakeResponse::json(200, &application().to_string()),
    );
    server.on(
        RouteMatch::new(Method::PATCH, PATH),
        FakeResponse::kube_status(409, "Conflict", "the object has been modified"),
    );
    let refused = send_rollback(&server, &object(), &shown, false, "jane")
        .await
        .expect_err("a conflict");
    assert_eq!(
        (refused.code, refused.status),
        (Code::WriteConflict, Some(409))
    );

    // Another Application of the same name.
    let mut other = application();
    other["metadata"]["uid"] = json!("another");
    let server = holding(&other);
    let refused = send_rollback(&server, &object(), &shown, false, "jane")
        .await
        .expect_err("a conflict");
    assert_eq!(refused.code, Code::WriteConflict);
    assert!(changes(&server).is_empty());
}
