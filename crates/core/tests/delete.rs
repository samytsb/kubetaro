//! The delete of one object over `FakeApiServer`: exactly one `DELETE` on the path of
//! that object, with the uid precondition and `propagationPolicy: Background`; the
//! answers mapped to clear codes; the answer to the delete of a Secret never read; an
//! invalid name sends nothing.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use http::Method;
use kd_api::Code;
use kd_api::codes::param;
use kd_core::delete::{DeleteOutcome, DeleteRequest, MAX_MESSAGE_CHARS, delete_object};
use kd_core::live::TransportError;
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use serde_json::{Value, json};

const UID: &str = "0b7c1d4e-5f60-4a1b-9c2d-3e4f5a6b7c8d";

/// A Secret value that must never be read from the answer of its delete.
const WITNESS: &str = "kd-witness-deleted-secret-value";

fn request(
    group: &str,
    version: &str,
    plural: &str,
    namespace: Option<&str>,
    name: &str,
    kind_name: &str,
) -> DeleteRequest {
    DeleteRequest {
        group: group.to_string(),
        version: version.to_string(),
        plural: plural.to_string(),
        namespace: namespace.map(str::to_string),
        name: name.to_string(),
        uid: UID.to_string(),
        kind_name: kind_name.to_string(),
        force: false,
    }
}

fn pod() -> DeleteRequest {
    request("", "v1", "pods", Some("payments"), "api-0", "Pod")
}

fn header<'a>(sent: &'a kd_core::live::fake::RecordedRequest, name: &str) -> Option<&'a str> {
    sent.headers.get(name).and_then(|value| value.to_str().ok())
}

fn failure(outcome: DeleteOutcome) -> (Code, kd_api::Params, Option<u16>) {
    match outcome {
        DeleteOutcome::Failed {
            code,
            params,
            status,
        } => (code, params, status),
        DeleteOutcome::Requested { status } => panic!("requested ({status})"),
    }
}

#[tokio::test]
async fn a_forced_delete_asks_for_no_grace_and_keeps_the_uid() {
    let server = FakeApiServer::new();
    server.always(
        RouteMatch::new(Method::DELETE, "/api/v1/namespaces/payments/pods/api-0"),
        FakeResponse::json(200, r#"{"kind":"Pod","apiVersion":"v1","metadata":{}}"#),
    );
    let forced = DeleteRequest {
        force: true,
        ..pod()
    };
    let outcome = delete_object(&server, &forced).await;
    assert_eq!(outcome, DeleteOutcome::Requested { status: 200 });
    let sent = server.requests();
    assert_eq!(sent.len(), 1, "{sent:?}");
    let body: serde_json::Value = serde_json::from_slice(&sent[0].body).expect("a JSON body");
    assert_eq!(
        body,
        serde_json::json!({
            "gracePeriodSeconds": 0,
            "propagationPolicy": "Background",
            "preconditions": {"uid": UID},
        })
    );
}

#[tokio::test]
async fn a_confirmed_delete_sends_one_delete_with_the_uid_precondition() {
    let server = FakeApiServer::new();
    server.always(
        RouteMatch::new(Method::DELETE, "/api/v1/namespaces/payments/pods/api-0"),
        FakeResponse::json(200, r#"{"kind":"Pod","apiVersion":"v1","metadata":{}}"#),
    );
    let outcome = delete_object(&server, &pod()).await;
    assert_eq!(outcome, DeleteOutcome::Requested { status: 200 });
    let sent = server.requests();
    assert_eq!(sent.len(), 1, "{sent:?}");
    let sent = &sent[0];
    assert_eq!(sent.method, Method::DELETE);
    assert_eq!(sent.path, "/api/v1/namespaces/payments/pods/api-0");
    assert!(sent.query_pairs().is_empty(), "{:?}", sent.query);
    assert_eq!(sent.accept(), Some("application/json"));
    assert_eq!(header(sent, "content-type"), Some("application/json"));
    let body: Value = serde_json::from_slice(&sent.body).unwrap_or(Value::Null);
    assert_eq!(
        body,
        json!({"propagationPolicy": "Background", "preconditions": {"uid": UID}})
    );
    // Never a collection, never a dry run or a grace period: the body holds nothing else.
    let text = String::from_utf8_lossy(&sent.body).into_owned();
    assert_eq!(
        text,
        format!(r#"{{"propagationPolicy":"Background","preconditions":{{"uid":"{UID}"}}}}"#)
    );

    // The path of the object itself, for every scope and group.
    let table = [
        (
            request(
                "apps",
                "v1",
                "deployments",
                Some("payments"),
                "api",
                "Deployment",
            ),
            "/apis/apps/v1/namespaces/payments/deployments/api",
        ),
        (
            request("", "v1", "namespaces", None, "payments", "Namespace"),
            "/api/v1/namespaces/payments",
        ),
        (
            request(
                "apiextensions.k8s.io",
                "v1",
                "customresourcedefinitions",
                None,
                "certificates.cert-manager.io",
                "CustomResourceDefinition",
            ),
            "/apis/apiextensions.k8s.io/v1/customresourcedefinitions/certificates.cert-manager.io",
        ),
        (
            request(
                "",
                "v1",
                "nodes",
                None,
                "ip-10-0-1-2.eu-west-1.compute.internal",
                "Node",
            ),
            "/api/v1/nodes/ip-10-0-1-2.eu-west-1.compute.internal",
        ),
    ];
    for (asked, path) in table {
        let server = FakeApiServer::new();
        server.always(
            RouteMatch::new(Method::DELETE, path),
            FakeResponse::json(202, r#"{"kind":"Status","status":"Success"}"#),
        );
        let outcome = delete_object(&server, &asked).await;
        assert_eq!(outcome, DeleteOutcome::Requested { status: 202 }, "{path}");
        let sent = server.requests();
        assert_eq!(sent.len(), 1, "{path}: {sent:?}");
        assert_eq!(sent[0].method, Method::DELETE, "{path}");
        assert_eq!(sent[0].path, path);
        assert!(sent[0].query_pairs().is_empty(), "{path}");
        let body: Value = serde_json::from_slice(&sent[0].body).unwrap_or(Value::Null);
        assert_eq!(
            body,
            json!({"propagationPolicy": "Background", "preconditions": {"uid": UID}}),
            "{path}"
        );
    }
}

#[tokio::test]
async fn delete_answers_map_to_clear_codes() {
    let path = "/api/v1/namespaces/payments/pods/api-0";
    let long = "y".repeat(400);
    let by_a_rule =
        "admission webhook \"validation.gatekeeper.sh\" denied the request: [kd-it-deny] no";
    let cases = [
        (
            FakeResponse::kube_status(403, "Forbidden", "pods \"api-0\" is forbidden"),
            Code::DeleteForbidden,
            Some("pods \"api-0\" is forbidden".to_string()),
            None,
        ),
        (
            FakeResponse::kube_status(404, "NotFound", "pods \"api-0\" not found"),
            Code::DeleteNotFound,
            Some("pods \"api-0\" not found".to_string()),
            None,
        ),
        (
            FakeResponse::kube_status(
                409,
                "Conflict",
                "Precondition failed: UID in precondition: 0b7c, UID in object meta: 9f2a",
            ),
            Code::DeleteConflict,
            Some(
                "Precondition failed: UID in precondition: 0b7c, UID in object meta: 9f2a"
                    .to_string(),
            ),
            None,
        ),
        // A rule of Gatekeeper: no missing right.
        (
            FakeResponse::kube_status(403, "Forbidden", by_a_rule),
            Code::DeleteFailed,
            Some(by_a_rule.to_string()),
            Some("403"),
        ),
        (
            FakeResponse::kube_status(500, "InternalError", &long),
            Code::DeleteFailed,
            Some(format!("{}…", "y".repeat(MAX_MESSAGE_CHARS))),
            Some("500"),
        ),
    ];
    for (response, code, message, status) in cases {
        let server = FakeApiServer::new();
        server.always(RouteMatch::new(Method::DELETE, path), response);
        let (got, params, _) = failure(delete_object(&server, &pod()).await);
        assert_eq!(got, code);
        assert_eq!(server.requests().len(), 1, "{code}: exactly one request");
        assert_eq!(params.get(param::MESSAGE), message.as_ref(), "{code}");
        assert_eq!(
            params.get(param::STATUS).map(String::as_str),
            status,
            "{code}"
        );
        assert_eq!(params.get(param::KIND).map(String::as_str), Some("Pod"));
        assert_eq!(params.get(param::NAME).map(String::as_str), Some("api-0"));
        assert_eq!(
            params.get(param::NAMESPACE).map(String::as_str),
            Some("payments")
        );
    }

    // Without an answer: "may have been deleted" whenever the request may have reached
    // the server (a connection lost once made too); a failure while connecting keeps
    // its own code (nothing was sent).
    let server_url = "https://k8s.test:6443".to_string();
    let failures = [
        (
            TransportError::ConnectionLost {
                server: server_url.clone(),
                reason: "connection closed before the response".to_string(),
            },
            Code::DeleteNoAnswer,
        ),
        (
            TransportError::Timeout {
                server: server_url.clone(),
            },
            Code::DeleteNoAnswer,
        ),
        (TransportError::BodyInterrupted, Code::DeleteNoAnswer),
        (TransportError::Cancelled, Code::DeleteNoAnswer),
        (
            TransportError::Unreachable {
                server: server_url.clone(),
                reason: "connection refused".to_string(),
            },
            Code::WatchUnreachable,
        ),
        (
            TransportError::Tls {
                server: server_url,
                reason: "the server certificate expired".to_string(),
            },
            Code::AuthTlsFailed,
        ),
        // Nothing was read either.
        (
            TransportError::InvalidRequest {
                reason: "bad header".to_string(),
            },
            Code::DeleteFailed,
        ),
    ];
    for (error, code) in failures {
        let server = FakeApiServer::new();
        server.always(
            RouteMatch::new(Method::DELETE, path),
            FakeResponse::fail(error.clone()),
        );
        let (got, params, status) = failure(delete_object(&server, &pod()).await);
        assert_eq!(got, code, "{error:?}");
        assert_eq!(status, None, "{error:?}");
        assert_eq!(server.requests().len(), 1, "{error:?}: exactly one request");
        assert_eq!(params.get(param::NAME).map(String::as_str), Some("api-0"));
    }
}

#[tokio::test]
async fn a_secret_delete_answer_is_never_read() {
    let path = "/api/v1/namespaces/payments/secrets/db-credentials";
    let encoded = STANDARD.encode(WITNESS.as_bytes());
    let body = json!({
        "kind": "Secret",
        "apiVersion": "v1",
        "metadata": {"name": "db-credentials", "namespace": "payments", "uid": UID},
        "data": {"password": encoded, "plain": WITNESS},
    })
    .to_string();
    let server = FakeApiServer::new();
    server.always(
        RouteMatch::new(Method::DELETE, path),
        FakeResponse::json(200, &body),
    );
    let asked = request(
        "",
        "v1",
        "secrets",
        Some("payments"),
        "db-credentials",
        "Secret",
    );
    let outcome = delete_object(&server, &asked).await;
    assert_eq!(outcome, DeleteOutcome::Requested { status: 200 });
    let shown = format!("{outcome:?}");
    assert!(
        !shown.contains(WITNESS) && !shown.contains(&encoded),
        "{shown}"
    );
    assert_eq!(server.requests().len(), 1);
    // Refused with a body that names the value: only `kind` and `message` are read.
    let server = FakeApiServer::new();
    let refused = json!({"kind": "Status", "message": "denied", "data": {"password": encoded}});
    server.always(
        RouteMatch::new(Method::DELETE, path),
        FakeResponse::json(403, &refused.to_string()),
    );
    let outcome = delete_object(&server, &asked).await;
    let shown = format!("{outcome:?}");
    assert!(
        !shown.contains(WITNESS) && !shown.contains(&encoded),
        "{shown}"
    );
}

#[tokio::test]
async fn an_invalid_name_sends_nothing() {
    for name in ["API_0", "a:b", "system:node", "../secrets", ""] {
        let server = FakeApiServer::new();
        let asked = request("", "v1", "pods", Some("payments"), name, "Pod");
        let (code, _, status) = failure(delete_object(&server, &asked).await);
        assert_eq!(code, Code::ProtectedInvalidTarget, "{name}");
        assert_eq!(status, None);
        assert!(server.requests().is_empty(), "{name}: nothing is sent");
    }
    // A group, version or plural from discovery that is not one plain path segment
    // would turn the request into another one (a collection, a deletecollection).
    for (group, version, plural) in [
        ("", "v1", "pods?x="),
        ("", "v1", "pods/api-0"),
        ("", "v1", ".."),
        ("", "v1", ""),
        ("", "", "pods"),
        ("apps/v1", "v1", "deployments"),
        ("..", "v1", "deployments"),
        ("", "v1#", "pods"),
        ("", "v1", "Pods"),
    ] {
        let server = FakeApiServer::new();
        let asked = request(group, version, plural, Some("payments"), "api-0", "Pod");
        let (code, _, status) = failure(delete_object(&server, &asked).await);
        assert_eq!(
            code,
            Code::ProtectedInvalidTarget,
            "{group}/{version}/{plural}"
        );
        assert_eq!(status, None);
        assert!(
            server.requests().is_empty(),
            "{group}/{version}/{plural}: nothing is sent"
        );
    }
}
