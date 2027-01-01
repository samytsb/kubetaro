//! The requests an operator carries out, over `FakeApiServer`: the refresh and the resync
//! are one merge `PATCH` of one annotation with the uid shown; the sync is one `GET`, then
//! one merge `PATCH` of the `operation` field; the renewal is one `GET`, then one `PUT` of
//! the `/status` of the Certificate. The answers map to the `write.*` codes; an object
//! replaced since the popup, or an operation that runs already, sends no change.

use http::Method;
use kd_api::codes::param;
use kd_api::{Code, UnixMillis};
use kd_core::confirmed::{Refused, WriteObject, WriteStep};
use kd_core::live::TransportError;
use kd_core::live::fake::{FakeApiServer, FakeResponse, RecordedRequest, RouteMatch};
use kd_core::operate::{OperatorChange, read_sync, send_operation};
use serde_json::{Value, json};

const UID: &str = "0b7c1d4e-5f60-4a1b-9c2d-3e4f5a6b7c8d";
const APPLICATION: &str = "/apis/argoproj.io/v1alpha1/namespaces/argocd/applications/shop";
const EXTERNAL_SECRET: &str =
    "/apis/external-secrets.io/v1/namespaces/payments/externalsecrets/shop";
const CERTIFICATE: &str = "/apis/cert-manager.io/v1/namespaces/payments/certificates/shop";
const CERTIFICATE_STATUS: &str =
    "/apis/cert-manager.io/v1/namespaces/payments/certificates/shop/status";

/// 2026-12-17T09:30:00Z.
const AT: UnixMillis = 1_797_499_800_000;

fn object(group: &str, version: &str, plural: &str, kind: &str, namespace: &str) -> WriteObject {
    WriteObject {
        group: group.to_string(),
        version: version.to_string(),
        plural: plural.to_string(),
        namespace: Some(namespace.to_string()),
        name: "shop".to_string(),
        uid: UID.to_string(),
        kind_name: kind.to_string(),
    }
}

fn application() -> WriteObject {
    object(
        "argoproj.io",
        "v1alpha1",
        "applications",
        "Application",
        "argocd",
    )
}

fn external_secret() -> WriteObject {
    object(
        "external-secrets.io",
        "v1",
        "externalsecrets",
        "ExternalSecret",
        "payments",
    )
}

fn certificate() -> WriteObject {
    object(
        "cert-manager.io",
        "v1",
        "certificates",
        "Certificate",
        "payments",
    )
}

fn sync(prune: bool) -> OperatorChange {
    OperatorChange::Sync {
        prune,
        user: "jane@example.com".to_string(),
        shown: Some(vec![Some("main".to_string())]),
    }
}

fn application_json() -> Value {
    json!({
        "apiVersion": "argoproj.io/v1alpha1",
        "kind": "Application",
        "metadata": {"name": "shop", "namespace": "argocd", "uid": UID, "resourceVersion": "4711"},
        "spec": {
            "source": {"repoURL": "https://bot:s3cret@git.example.com/shop.git", "path": "deploy",
                "targetRevision": "main"},
            "syncPolicy": {
                "syncOptions": ["CreateNamespace=true", "ServerSideApply=true"],
                "retry": {"limit": 2, "backoff": {"duration": "5s"}},
            },
        },
        "status": {
            "sync": {"status": "OutOfSync", "revision": "4f1c2a4e9b7d4e3fa1c28d9e0f1a2b3c4d5e6f70"},
            "operationState": {"phase": "Succeeded"},
            "resources": [
                {"kind": "Deployment", "namespace": "shop", "name": "web", "status": "Synced"},
                {"kind": "ConfigMap", "namespace": "shop", "name": "old", "status": "OutOfSync",
                    "requiresPruning": true},
                {"kind": "ClusterRole", "name": "old", "status": "OutOfSync",
                    "requiresPruning": true},
            ],
        },
    })
}

fn certificate_json() -> Value {
    json!({
        "apiVersion": "cert-manager.io/v1",
        "kind": "Certificate",
        "metadata": {"name": "shop", "namespace": "payments", "uid": UID,
            "resourceVersion": "99", "generation": 3},
        "spec": {"secretName": "shop-tls"},
        "status": {
            "conditions": [{"type": "Ready", "status": "True", "reason": "Ready"}],
            "revision": 4,
        },
    })
}

fn header<'a>(sent: &'a RecordedRequest, name: &str) -> Option<&'a str> {
    sent.headers.get(name).and_then(|value| value.to_str().ok())
}

fn body(sent: &RecordedRequest) -> Value {
    serde_json::from_slice(&sent.body).unwrap_or(Value::Null)
}

fn ok() -> FakeResponse {
    FakeResponse::json(200, "{}")
}

/// A server that answers `read` on `path`.
fn holding(path: &str, read: &Value) -> FakeApiServer {
    let server = FakeApiServer::new();
    server.always(
        RouteMatch::get(path),
        FakeResponse::json(200, &read.to_string()),
    );
    server
}

/// The changes sent (not the reads).
fn changes(server: &FakeApiServer) -> Vec<RecordedRequest> {
    server
        .requests()
        .into_iter()
        .filter(|sent| sent.method != Method::GET)
        .collect()
}

#[tokio::test]
async fn a_refresh_and_a_resync_are_one_annotation_each() {
    let annotation = |name: &str, value: &str| {
        format!(r#"{{"metadata":{{"annotations":{{"{name}":"{value}"}},"uid":"{UID}"}}}}"#)
    };
    for (object, path, change, expected) in [
        (
            application(),
            APPLICATION,
            OperatorChange::Refresh { hard: false },
            annotation("argocd.argoproj.io/refresh", "normal"),
        ),
        (
            application(),
            APPLICATION,
            OperatorChange::Refresh { hard: true },
            annotation("argocd.argoproj.io/refresh", "hard"),
        ),
        (
            external_secret(),
            EXTERNAL_SECRET,
            OperatorChange::Resync { at: AT + 999 },
            annotation("force-sync", "1797499800"),
        ),
    ] {
        let server = FakeApiServer::new();
        server.always(RouteMatch::new(Method::PATCH, path), ok());
        assert_eq!(send_operation(&server, &object, &change).await, Ok(200));
        let sent = server.requests();
        assert_eq!(sent.len(), 1, "one request, no read: {sent:?}");
        assert_eq!(
            (sent[0].method.clone(), sent[0].path.as_str()),
            (Method::PATCH, path)
        );
        assert_eq!(sent[0].query, None);
        assert_eq!(sent[0].accept(), Some("application/json"));
        assert_eq!(
            header(&sent[0], "content-type"),
            Some("application/merge-patch+json")
        );
        assert_eq!(String::from_utf8_lossy(&sent[0].body), expected);
    }
}

#[tokio::test]
async fn a_sync_reads_the_application_then_sets_its_operation() {
    for prune in [false, true] {
        let server = holding(APPLICATION, &application_json());
        server.always(RouteMatch::new(Method::PATCH, APPLICATION), ok());
        assert_eq!(
            send_operation(&server, &application(), &sync(prune)).await,
            Ok(200)
        );
        let sent = server.requests();
        assert_eq!(sent.len(), 2, "{sent:?}");
        assert_eq!(
            (sent[0].method.clone(), sent[0].query.as_deref()),
            (Method::GET, None)
        );
        let patch = &sent[1];
        assert_eq!(
            (patch.method.clone(), patch.path.as_str()),
            (Method::PATCH, APPLICATION)
        );
        assert_eq!(patch.query, None);
        assert_eq!(
            header(patch, "content-type"),
            Some("application/merge-patch+json")
        );
        // The options and the retry of the spec, and no revision: the one of the spec.
        assert_eq!(
            body(patch),
            json!({
                "metadata": {"uid": UID, "resourceVersion": "4711"},
                "operation": {
                    "initiatedBy": {"username": "jane@example.com"},
                    "sync": {
                        "prune": prune,
                        "syncStrategy": {"hook": {}},
                        "syncOptions": ["CreateNamespace=true", "ServerSideApply=true"],
                    },
                    "retry": {"limit": 2, "backoff": {"duration": "5s"}},
                },
            })
        );
    }
}

#[tokio::test]
async fn a_sync_that_is_not_the_one_shown_sends_nothing() {
    let mut replaced = application_json();
    replaced["metadata"]["uid"] = json!("another");
    let mut moved = application_json();
    moved["spec"]["source"]["targetRevision"] = json!("release-2");
    let mut asked = application_json();
    asked["operation"] = json!({"sync": {}});
    let mut running = application_json();
    running["status"]["operationState"]["phase"] = json!("Running");
    for (read, code) in [
        (replaced, Code::WriteConflict),
        (moved, Code::WriteConflict),
        (asked, Code::WriteSyncRunning),
        (running, Code::WriteSyncRunning),
    ] {
        let server = holding(APPLICATION, &read);
        let refused = send_operation(&server, &application(), &sync(false))
            .await
            .expect_err("refused");
        assert_eq!((refused.code, refused.step), (code, WriteStep::Read));
        assert!(changes(&server).is_empty(), "{code}: nothing is sent");
    }
    // A group names no revision: the one of the spec is taken as it is.
    let mut moved = application_json();
    moved["spec"]["source"]["targetRevision"] = json!("release-2");
    let server = holding(APPLICATION, &moved);
    server.always(RouteMatch::new(Method::PATCH, APPLICATION), ok());
    let group = OperatorChange::Sync {
        prune: false,
        user: "jane".to_string(),
        shown: None,
    };
    assert_eq!(
        send_operation(&server, &application(), &group).await,
        Ok(200)
    );
}

#[tokio::test]
async fn the_popup_of_a_sync_reads_what_it_deploys_and_what_a_prune_deletes() {
    let server = holding(APPLICATION, &application_json());
    let facts = read_sync(&server, &application()).await.expect("the facts");
    assert_eq!(server.requests().len(), 1);
    assert_eq!(facts.sources.len(), 1);
    let source = &facts.sources[0];
    // Never the credentials an URL can carry.
    assert_eq!(source.repository, "https://git.example.com/shop.git");
    assert_eq!(source.target.as_deref(), Some("main"));
    assert_eq!(
        source.compared.as_deref(),
        Some("4f1c2a4e9b7d4e3fa1c28d9e0f1a2b3c4d5e6f70")
    );
    assert_eq!(facts.prunable, ["ConfigMap shop/old", "ClusterRole old"]);
    assert_eq!(facts.prunable_count(), 2);

    // Several sources, one with no revision and one whose password is longer than what the
    // popup shows of a text; more to prune than the popup names.
    let mut several = application_json();
    let password = "witness".repeat(40);
    several["spec"] = json!({"sources": [
        {"repoURL": "https://charts.example.com", "chart": "shop", "targetRevision": "1.4.x"},
        {"repoURL": "git@git.example.com:shop.git", "path": "values"},
        {"repoURL": format!("https://bot:{password}@git.example.com/shop.git?key=witness")},
    ]});
    several["status"]["sync"] = json!({"revisions": ["1.4.2", "9b7d4e3f"]});
    several["status"]["resources"] = (0..8)
        .map(|index| {
            json!({"kind": "ConfigMap", "namespace": "shop", "name": format!("old-{index}"),
                "requiresPruning": true})
        })
        .collect();
    let server = holding(APPLICATION, &several);
    let facts = read_sync(&server, &application()).await.expect("the facts");
    let shown: Vec<(&str, Option<&str>, Option<&str>)> = facts
        .sources
        .iter()
        .map(|source| {
            (
                source.repository.as_str(),
                source.target.as_deref(),
                source.compared.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        shown,
        [
            ("https://charts.example.com", Some("1.4.x"), Some("1.4.2")),
            ("git@git.example.com:shop.git", None, Some("9b7d4e3f")),
            ("https://git.example.com/shop.git?…", None, None),
        ]
    );
    assert_eq!((facts.prunable.len(), facts.more), (5, 3));

    // One that runs has no popup.
    let mut running = application_json();
    running["status"]["operationState"]["phase"] = json!("Terminating");
    let server = holding(APPLICATION, &running);
    let refused = read_sync(&server, &application())
        .await
        .expect_err("refused");
    assert_eq!(refused.code, Code::WriteSyncRunning);
}

#[tokio::test]
async fn a_renewal_puts_the_status_as_cmctl_does() {
    let renewed = |generation: u64| {
        json!({
            "type": "Issuing",
            "status": "True",
            "reason": "ManuallyTriggered",
            "message": "Certificate re-issuance manually triggered",
            "lastTransitionTime": "2026-12-17T09:30:00Z",
            "observedGeneration": generation,
        })
    };
    // The condition is added, or it replaces the one of the last issuance.
    let mut issued_before = certificate_json();
    issued_before["status"]["conditions"] = json!([
        {"type": "Issuing", "status": "False", "reason": "Failed", "message": "denied"},
        {"type": "Ready", "status": "True", "reason": "Ready"},
    ]);
    for (read, position) in [(certificate_json(), 1), (issued_before, 0)] {
        let server = holding(CERTIFICATE, &read);
        server.always(RouteMatch::new(Method::PUT, CERTIFICATE_STATUS), ok());
        let outcome =
            send_operation(&server, &certificate(), &OperatorChange::Renew { at: AT }).await;
        assert_eq!(outcome, Ok(200));
        let sent = server.requests();
        assert_eq!(sent.len(), 2, "{sent:?}");
        assert_eq!(
            (sent[0].method.clone(), sent[0].path.as_str()),
            (Method::GET, CERTIFICATE)
        );
        let put = &sent[1];
        assert_eq!(
            (put.method.clone(), put.path.as_str()),
            (Method::PUT, CERTIFICATE_STATUS)
        );
        assert_eq!(put.query, None);
        assert_eq!(header(put, "content-type"), Some("application/json"));
        // The whole object read (its resourceVersion too), one condition apart.
        let mut expected = read.clone();
        let conditions = expected["status"]["conditions"]
            .as_array_mut()
            .expect("the conditions");
        if position < conditions.len() && conditions[position]["type"] == json!("Issuing") {
            conditions[position] = renewed(3);
        } else {
            conditions.push(renewed(3));
        }
        assert_eq!(body(put), expected);
    }

    // A Certificate that has no status yet.
    let mut fresh = certificate_json();
    fresh.as_object_mut().expect("an object").remove("status");
    let server = holding(CERTIFICATE, &fresh);
    server.always(RouteMatch::new(Method::PUT, CERTIFICATE_STATUS), ok());
    let outcome = send_operation(&server, &certificate(), &OperatorChange::Renew { at: AT }).await;
    assert_eq!(outcome, Ok(200));
    assert_eq!(
        body(&changes(&server)[0])["status"],
        json!({"conditions": [renewed(3)]})
    );

    // Being issued already: nothing is sent.
    let mut issuing = certificate_json();
    issuing["status"]["conditions"] = json!([{"type": "Issuing", "status": "True"}]);
    let server = holding(CERTIFICATE, &issuing);
    let refused = send_operation(&server, &certificate(), &OperatorChange::Renew { at: AT })
        .await
        .expect_err("refused");
    assert_eq!(refused.code, Code::WriteRenewRunning);
    assert!(changes(&server).is_empty());
}

#[tokio::test]
async fn the_answers_map_to_the_write_codes() {
    let invalid = json!({
        "kind": "Status", "message": "invalid", "reason": "Invalid",
        "details": {"causes": [{"reason": "FieldValueInvalid", "message": "no", "field": "operation"}]}
    })
    .to_string();
    let replaced = json!({
        "kind": "Status", "message": "invalid", "reason": "Invalid",
        "details": {"causes": [{"reason": "FieldValueInvalid", "message": "field is immutable",
            "field": "metadata.uid"}]}
    })
    .to_string();
    let lost = TransportError::ConnectionLost {
        server: "https://k8s.test:6443".to_string(),
        reason: "connection closed before the response".to_string(),
    };
    let answers = || {
        [
            (
                FakeResponse::kube_status(403, "Forbidden", "is forbidden"),
                Code::WriteForbidden,
            ),
            (
                FakeResponse::kube_status(404, "NotFound", "not found"),
                Code::WriteNotFound,
            ),
            (
                FakeResponse::kube_status(409, "Conflict", "the object has been modified"),
                Code::WriteConflict,
            ),
            (FakeResponse::json(422, &replaced), Code::WriteConflict),
            (FakeResponse::json(422, &invalid), Code::WriteInvalid),
            (
                FakeResponse::kube_status(500, "InternalError", "etcd"),
                Code::WriteFailed,
            ),
            (FakeResponse::fail(lost.clone()), Code::WriteNoAnswer),
        ]
    };
    let cases: [(WriteObject, &str, Method, &str, Value, OperatorChange); 4] = [
        (
            application(),
            APPLICATION,
            Method::PATCH,
            APPLICATION,
            application_json(),
            OperatorChange::Refresh { hard: false },
        ),
        (
            application(),
            APPLICATION,
            Method::PATCH,
            APPLICATION,
            application_json(),
            sync(false),
        ),
        (
            external_secret(),
            EXTERNAL_SECRET,
            Method::PATCH,
            EXTERNAL_SECRET,
            Value::Null,
            OperatorChange::Resync { at: AT },
        ),
        (
            certificate(),
            CERTIFICATE,
            Method::PUT,
            CERTIFICATE_STATUS,
            certificate_json(),
            OperatorChange::Renew { at: AT },
        ),
    ];
    for (object, read_path, method, path, read, change) in cases {
        for (response, code) in answers() {
            let server = holding(read_path, &read);
            server.always(RouteMatch::new(method.clone(), path), response);
            let refused = send_operation(&server, &object, &change)
                .await
                .expect_err("refused");
            assert_eq!(
                (refused.code, refused.step),
                (code, WriteStep::Write),
                "{change:?}"
            );
            assert_eq!(changes(&server).len(), 1, "{code}: sent once");
            named(&refused, &object);
            assert_eq!(
                refused.causes.len(),
                usize::from(code == Code::WriteInvalid),
                "{code}"
            );
        }
    }
}

/// The parameters of a refusal name the object.
fn named(refused: &Refused, object: &WriteObject) {
    for (name, value) in [
        (param::KIND, Some(object.kind_name.as_str())),
        (param::NAMESPACE, object.namespace.as_deref()),
        (param::NAME, Some(object.name.as_str())),
    ] {
        assert_eq!(
            refused.params.get(name).map(String::as_str),
            value,
            "{name}"
        );
    }
}

/// Gatekeeper refuses with a 403 of its own: the right is there.
#[tokio::test]
async fn a_rule_that_refuses_with_a_403_is_no_missing_right() {
    let message =
        "admission webhook \"validation.gatekeeper.sh\" denied the request: [kd-it-deny] no";
    let server = holding(APPLICATION, &application_json());
    server.always(
        RouteMatch::new(Method::PATCH, APPLICATION),
        FakeResponse::kube_status(403, "Forbidden", message),
    );
    let refused = send_operation(&server, &application(), &sync(false))
        .await
        .expect_err("refused");
    assert_eq!(
        (refused.code, refused.status),
        (Code::WriteInvalid, Some(403))
    );
    let said = refused.params.get(param::MESSAGE).map(String::as_str);
    assert_eq!(said, Some(message));
}

#[tokio::test]
async fn a_read_that_fails_changes_nothing() {
    for (response, code) in [
        (
            FakeResponse::kube_status(403, "Forbidden", "is forbidden"),
            Code::ReadForbidden,
        ),
        (
            FakeResponse::kube_status(404, "NotFound", "not found"),
            Code::WriteNotFound,
        ),
        (
            FakeResponse::kube_status(500, "InternalError", "etcd is slow"),
            Code::ReadFailed,
        ),
        (FakeResponse::json(200, "not json"), Code::ReadFailed),
    ] {
        for (object, path, change) in [
            (application(), APPLICATION, sync(false)),
            (certificate(), CERTIFICATE, OperatorChange::Renew { at: AT }),
        ] {
            let server = FakeApiServer::new();
            server.always(RouteMatch::get(path), response.clone());
            let refused = send_operation(&server, &object, &change)
                .await
                .expect_err("refused");
            assert_eq!((refused.code, refused.step), (code, WriteStep::Read));
            assert!(changes(&server).is_empty());
            named(&refused, &object);
        }
    }
    // The connection lost while reading: nothing may have been applied.
    let server = FakeApiServer::new();
    server.always(
        RouteMatch::get(APPLICATION),
        FakeResponse::fail(TransportError::ConnectionLost {
            server: "https://k8s.test:6443".to_string(),
            reason: "closed".to_string(),
        }),
    );
    let refused = send_operation(&server, &application(), &sync(false))
        .await
        .expect_err("refused");
    assert_ne!(refused.code, Code::WriteNoAnswer);

    // A name that cannot go in a path sends nothing at all.
    for (object, change) in [
        (application(), OperatorChange::Refresh { hard: false }),
        (application(), sync(false)),
        (certificate(), OperatorChange::Renew { at: AT }),
    ] {
        let server = FakeApiServer::new();
        let wrong = WriteObject {
            name: "../secrets".to_string(),
            ..object
        };
        let refused = send_operation(&server, &wrong, &change)
            .await
            .expect_err("refused");
        assert_eq!(refused.code, Code::ProtectedInvalidTarget);
        assert!(server.requests().is_empty());
    }
}
