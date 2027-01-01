//! The edit of one object over `FakeApiServer`: the YAML tab read with its base, the
//! draft planned into a JSON merge patch, then exactly one `PATCH` per step (the dry run
//! with `dryRun=All&fieldValidation=Strict`, the real one with `fieldValidation=Strict`)
//! on the path of that object, `application/merge-patch+json`, the body the patch with
//! the uid and resourceVersion read; the answers mapped to clear codes; an invalid name
//! sends nothing.

use http::Method;
use kd_api::Code;
use kd_api::codes::param;
use kd_api::resources::ResourceId;
use kd_api::{Kind, Params};
use kd_core::edit::{EditOutcome, EditRequest, plan_edit, send_edit};
use kd_core::live::TransportError;
use kd_core::live::fake::{FakeApiServer, FakeResponse, RecordedRequest, RouteMatch};
use kd_core::yaml::yaml_tab_with_base;
use serde_json::{Value, json};

const PATH: &str = "/apis/apps/v1/namespaces/payments/deployments/api";
const UID: &str = "0b7c1d4e-5f60-4a1b-9c2d-3e4f5a6b7c8d";

fn deployment() -> Value {
    json!({
        "apiVersion": "apps/v1",
        "kind": "Deployment",
        "metadata": {
            "name": "api", "namespace": "payments", "uid": UID, "resourceVersion": "4711",
            "managedFields": [{"manager": "kubectl"}]
        },
        "spec": {"replicas": 3}
    })
}

/// The plan of the draft "replicas: 5", as the host makes it.
fn planned(dry_run: bool) -> EditRequest {
    let kind = Kind::Resource(ResourceId::of("apps", "deployments"));
    let (text, base) = yaml_tab_with_base(kind, &deployment().to_string()).expect("valid JSON");
    let draft = text.as_str().replace("replicas: 3", "replicas: 5");
    let plan = plan_edit(&base, &draft).expect("a valid edit");
    EditRequest {
        group: "apps".to_string(),
        version: "v1".to_string(),
        plural: "deployments".to_string(),
        namespace: Some("payments".to_string()),
        name: "api".to_string(),
        kind_name: "Deployment".to_string(),
        secret: false,
        dry_run,
        patch: plan.patch,
    }
}

fn header<'a>(sent: &'a RecordedRequest, name: &str) -> Option<&'a str> {
    sent.headers.get(name).and_then(|value| value.to_str().ok())
}

fn failure(outcome: EditOutcome) -> (Code, Params, Vec<kd_api::EditCause>) {
    match outcome {
        EditOutcome::Failed {
            code,
            params,
            causes,
            ..
        } => (code, params, causes),
        EditOutcome::Accepted { status } => panic!("accepted ({status})"),
    }
}

/// The exact body of the patch: the change, the uid and the resourceVersion read.
const BODY: &str = r#"{"metadata":{"resourceVersion":"4711","uid":"0b7c1d4e-5f60-4a1b-9c2d-3e4f5a6b7c8d"},"spec":{"replicas":5}}"#;

#[tokio::test]
async fn the_dry_run_then_the_patch_are_one_merge_patch_each() {
    for (dry_run, query, raw_query) in [
        (
            true,
            vec![("dryRun", "All"), ("fieldValidation", "Strict")],
            "dryRun=All&fieldValidation=Strict",
        ),
        (
            false,
            vec![("fieldValidation", "Strict")],
            "fieldValidation=Strict",
        ),
    ] {
        let server = FakeApiServer::new();
        server.always(
            RouteMatch::new(Method::PATCH, PATH),
            FakeResponse::json(200, &deployment().to_string()),
        );
        let outcome = send_edit(&server, &planned(dry_run)).await;
        assert_eq!(outcome, EditOutcome::Accepted { status: 200 });
        let sent = server.requests();
        assert_eq!(sent.len(), 1, "{sent:?}");
        let sent = &sent[0];
        assert_eq!(sent.method, Method::PATCH);
        assert_eq!(sent.path, PATH);
        let pairs = sent.query_pairs();
        let pairs: Vec<(&str, &str)> = pairs
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect();
        assert_eq!(pairs, query);
        assert_eq!(sent.query.as_deref(), Some(raw_query));
        assert_eq!(sent.accept(), Some("application/json"));
        assert_eq!(
            header(sent, "content-type"),
            Some("application/merge-patch+json")
        );
        assert_eq!(String::from_utf8_lossy(&sent.body), BODY);
    }
}

#[tokio::test]
async fn the_answers_map_to_clear_codes() {
    let invalid = json!({
        "kind": "Status",
        "message": "Deployment.apps \"api\" is invalid: spec.replicas: Invalid value: -1",
        "reason": "Invalid",
        "details": {"causes": [{
            "reason": "FieldValueInvalid",
            "message": "Invalid value: -1: must be greater than or equal to 0",
            "field": "spec.replicas"
        }]}
    })
    .to_string();
    let cases = [
        (
            FakeResponse::kube_status(403, "Forbidden", "deployments.apps \"api\" is forbidden"),
            Code::EditForbidden,
            0,
        ),
        (
            FakeResponse::kube_status(404, "NotFound", "deployments.apps \"api\" not found"),
            Code::EditNotFound,
            0,
        ),
        (
            FakeResponse::kube_status(
                409,
                "Conflict",
                "Operation cannot be fulfilled: the object has been modified",
            ),
            Code::EditConflict,
            0,
        ),
        (FakeResponse::json(422, &invalid), Code::EditInvalid, 1),
        (
            FakeResponse::kube_status(400, "BadRequest", "strict decoding error: unknown field"),
            Code::EditInvalid,
            0,
        ),
        // A rule of Gatekeeper: no missing right.
        (
            FakeResponse::kube_status(
                403,
                "Forbidden",
                "admission webhook \"validation.gatekeeper.sh\" denied the request: [kd-it-deny] no",
            ),
            Code::EditInvalid,
            0,
        ),
        (
            FakeResponse::kube_status(500, "InternalError", "etcd"),
            Code::EditFailed,
            0,
        ),
    ];
    for (response, code, cause_count) in cases {
        let server = FakeApiServer::new();
        server.always(RouteMatch::new(Method::PATCH, PATH), response);
        let (got, params, causes) = failure(send_edit(&server, &planned(false)).await);
        assert_eq!(got, code);
        assert_eq!(server.requests().len(), 1, "{code}: exactly one request");
        assert!(params.contains_key(param::MESSAGE), "{code}: {params:?}");
        assert_eq!(
            params.get(param::KIND).map(String::as_str),
            Some("Deployment")
        );
        assert_eq!(params.get(param::NAME).map(String::as_str), Some("api"));
        assert_eq!(causes.len(), cause_count, "{code}");
        if code == Code::EditFailed {
            assert_eq!(params.get(param::STATUS).map(String::as_str), Some("500"));
        }
    }

    // Without an answer: the real PATCH "may have been applied"; the dry run changed
    // nothing, so it keeps the transport code.
    let lost = TransportError::ConnectionLost {
        server: "https://k8s.test:6443".to_string(),
        reason: "connection closed before the response".to_string(),
    };
    for (dry_run, code) in [(false, Code::EditNoAnswer), (true, Code::WatchUnreachable)] {
        let server = FakeApiServer::new();
        server.always(
            RouteMatch::new(Method::PATCH, PATH),
            FakeResponse::fail(lost.clone()),
        );
        let (got, _, _) = failure(send_edit(&server, &planned(dry_run)).await);
        assert_eq!(got, code, "dry run: {dry_run}");
        assert_eq!(server.requests().len(), 1);
    }
}

#[tokio::test]
async fn an_invalid_name_sends_nothing() {
    for name in ["API", "a:b", "../secrets", ""] {
        let server = FakeApiServer::new();
        let asked = EditRequest {
            name: name.to_string(),
            ..planned(true)
        };
        let (code, _, _) = failure(send_edit(&server, &asked).await);
        assert_eq!(code, Code::ProtectedInvalidTarget, "{name}");
        assert!(server.requests().is_empty(), "{name}: nothing is sent");
    }
}
