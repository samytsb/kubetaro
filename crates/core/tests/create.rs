//! The creation of one object over `FakeApiServer`: one `POST` on the collection of its
//! kind, `dryRun=All&fieldValidation=Strict` for the check and `fieldValidation=Strict` for
//! the real one, the object of the manifest as the body with its namespace; the answers
//! mapped to the `create.*` codes; a name that is taken is refused, never changed.

use http::Method;
use kd_api::Code;
use kd_api::codes::param;
use kd_api::edit::EditCause;
use kd_core::create::{CreateOutcome, CreateRequest, send_create};
use kd_core::live::TransportError;
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use serde_json::{Value, json};

const DEPLOYMENTS: &str = "/apis/apps/v1/namespaces/payments/deployments";

fn request(dry_run: bool) -> CreateRequest {
    CreateRequest {
        group: "apps".to_string(),
        version: "v1".to_string(),
        plural: "deployments".to_string(),
        namespace: Some("payments".to_string()),
        name: "api".to_string(),
        kind_name: "Deployment".to_string(),
        secret: false,
        dry_run,
        object: json!({"apiVersion": "apps/v1", "kind": "Deployment",
            "metadata": {"name": "api"}, "spec": {"replicas": 2}}),
    }
}

fn secret() -> CreateRequest {
    CreateRequest {
        group: String::new(),
        plural: "secrets".to_string(),
        name: "db".to_string(),
        kind_name: "Secret".to_string(),
        secret: true,
        object: json!({"apiVersion": "v1", "kind": "Secret", "metadata": {"name": "db"},
            "stringData": {"password": "hunter2"}}),
        ..request(false)
    }
}

fn failure(outcome: CreateOutcome) -> (Code, kd_api::Params, Option<u16>, Vec<EditCause>) {
    match outcome {
        CreateOutcome::Failed {
            code,
            params,
            status,
            causes,
        } => (code, params, status, causes),
        CreateOutcome::Accepted { .. } => panic!("accepted"),
    }
}

#[tokio::test]
async fn the_check_and_the_creation_are_one_post_each() {
    for (dry_run, query) in [
        (true, "dryRun=All&fieldValidation=Strict"),
        (false, "fieldValidation=Strict"),
    ] {
        let server = FakeApiServer::new();
        server.always(
            RouteMatch::new(Method::POST, DEPLOYMENTS),
            FakeResponse::json(201, "{}"),
        );
        assert_eq!(
            send_create(&server, &request(dry_run)).await,
            CreateOutcome::Accepted { status: 201 }
        );
        let sent = server.requests();
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert_eq!(
            (sent[0].method.clone(), sent[0].path.as_str()),
            (Method::POST, DEPLOYMENTS)
        );
        assert_eq!(sent[0].query.as_deref(), Some(query));
        assert_eq!(sent[0].accept(), Some("application/json"));
        assert_eq!(
            sent[0]
                .headers
                .get("content-type")
                .and_then(|value| value.to_str().ok()),
            Some("application/json")
        );
        // The namespace the popup says is written in the object.
        assert_eq!(
            serde_json::from_slice::<Value>(&sent[0].body).expect("a JSON body"),
            json!({"apiVersion": "apps/v1", "kind": "Deployment",
                "metadata": {"name": "api", "namespace": "payments"}, "spec": {"replicas": 2}})
        );
    }
}

#[tokio::test]
async fn a_cluster_scoped_kind_has_no_namespace() {
    let server = FakeApiServer::new();
    server.always(
        RouteMatch::new(Method::POST, "/api/v1/namespaces"),
        FakeResponse::json(201, "{}"),
    );
    let namespace = CreateRequest {
        group: String::new(),
        plural: "namespaces".to_string(),
        namespace: None,
        name: "shop".to_string(),
        kind_name: "Namespace".to_string(),
        object: json!({"apiVersion": "v1", "kind": "Namespace", "metadata": {"name": "shop"}}),
        ..request(false)
    };
    assert_eq!(
        send_create(&server, &namespace).await,
        CreateOutcome::Accepted { status: 201 }
    );
    let sent = server.requests();
    assert_eq!(
        serde_json::from_slice::<Value>(&sent[0].body).expect("a JSON body"),
        namespace.object
    );
}

#[tokio::test]
async fn the_refusals_are_said_in_their_own_code() {
    for (status, reason, code) in [
        (403, "Forbidden", Code::CreateForbidden),
        (404, "NotFound", Code::CreateNotFound),
        (409, "AlreadyExists", Code::CreateExists),
        // Another 409 (a quota that changed meanwhile) is not a name that is taken.
        (409, "Conflict", Code::CreateFailed),
        (400, "BadRequest", Code::CreateInvalid),
        (422, "Invalid", Code::CreateInvalid),
        (500, "InternalError", Code::CreateFailed),
    ] {
        let server = FakeApiServer::new();
        server.always(
            RouteMatch::new(Method::POST, DEPLOYMENTS),
            FakeResponse::kube_status(status, reason, "deployments.apps \"api\": no"),
        );
        let (got, params, answered, _) = failure(send_create(&server, &request(false)).await);
        assert_eq!((got, answered), (code, Some(status)), "{reason}");
        assert_eq!(
            params.get(param::KIND).map(String::as_str),
            Some("Deployment")
        );
        assert_eq!(
            params.get(param::NAMESPACE).map(String::as_str),
            Some("payments")
        );
        assert_eq!(params.get(param::NAME).map(String::as_str), Some("api"));
        assert_eq!(
            params.get(param::MESSAGE).map(String::as_str),
            Some("deployments.apps \"api\": no")
        );
        assert_eq!(server.requests().len(), 1, "never sent again, never a PUT");
    }
}

/// Gatekeeper refuses with a 403 of its own: the right is there.
#[tokio::test]
async fn a_rule_that_refuses_with_a_403_is_no_missing_right() {
    let message =
        "admission webhook \"validation.gatekeeper.sh\" denied the request: [kd-it-deny] no";
    for secret in [false, true] {
        let server = FakeApiServer::new();
        server.always(
            RouteMatch::new(Method::POST, DEPLOYMENTS),
            FakeResponse::kube_status(403, "Forbidden", message),
        );
        let asked = CreateRequest {
            secret,
            ..request(false)
        };
        let (got, params, answered, _) = failure(send_create(&server, &asked).await);
        assert_eq!((got, answered), (Code::CreateInvalid, Some(403)));
        let said = params.get(param::MESSAGE).map(String::as_str);
        assert_eq!(said, (!secret).then_some(message));
    }
}

/// The server may quote a value of a Secret in what it says.
#[tokio::test]
async fn what_the_server_says_of_a_secret_is_dropped() {
    let server = FakeApiServer::new();
    let status = json!({"kind": "Status", "status": "Failure", "reason": "Invalid", "code": 422,
        "message": "stringData: Invalid value: \"hunter2\"",
        "details": {"causes": [{"field": "stringData", "reason": "FieldValueInvalid",
            "message": "Invalid value: \"hunter2\""}]}});
    server.always(
        RouteMatch::new(Method::POST, "/api/v1/namespaces/payments/secrets"),
        FakeResponse::json(422, &status.to_string()),
    );
    let (code, params, _, causes) = failure(send_create(&server, &secret()).await);
    assert_eq!(code, Code::CreateInvalid);
    assert!(!params.contains_key(param::MESSAGE), "{params:?}");
    assert_eq!(
        causes,
        [EditCause {
            field: Some("stringData".to_string()),
            reason: Some("FieldValueInvalid".to_string()),
            message: None,
        }]
    );
    assert!(!format!("{:?}", secret()).contains("hunter2"));
}

/// A connection lost once made may have carried the object; a dry run changes nothing.
#[tokio::test]
async fn an_answer_that_never_came_is_not_a_refusal() {
    let server_url = "https://k8s.test:6443".to_string();
    let timeout = || TransportError::Timeout {
        server: server_url.clone(),
    };
    let unreachable = TransportError::Unreachable {
        server: server_url.clone(),
        reason: "connection refused".to_string(),
    };
    for (error, dry_run, code) in [
        (timeout(), false, Code::CreateNoAnswer),
        (timeout(), true, Code::WatchUnreachable),
        (unreachable, false, Code::WatchUnreachable),
    ] {
        let server = FakeApiServer::new();
        server.always(
            RouteMatch::new(Method::POST, DEPLOYMENTS),
            FakeResponse::fail(error),
        );
        let (got, _, status, _) = failure(send_create(&server, &request(dry_run)).await);
        assert_eq!((got, status), (code, None));
        assert_eq!(server.requests().len(), 1);
    }
}

#[tokio::test]
async fn a_name_that_is_no_path_sends_nothing() {
    let server = FakeApiServer::new();
    for broken in [
        CreateRequest {
            namespace: Some("../kube-system".to_string()),
            ..request(false)
        },
        CreateRequest {
            version: "v1/secrets".to_string(),
            ..request(false)
        },
    ] {
        let (code, _, status, _) = failure(send_create(&server, &broken).await);
        assert_eq!((code, status), (Code::ProtectedInvalidTarget, None));
    }
    assert!(server.requests().is_empty());
}
