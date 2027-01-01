//! The scale and the restart of one workload, the cordon of a Node and the suspend of a
//! CronJob over `FakeApiServer`: exactly one `PATCH` on the path of that object, no
//! query, `application/merge-patch+json`, the body the one value and the uid shown
//! (never a resourceVersion); the answers mapped to the codes of each action, with the
//! causes of a 422 (one that names `metadata.uid` is the conflict: the object was
//! replaced); an invalid name sends nothing.

use http::Method;
use kd_api::codes::param;
use kd_api::{Code, Params};
use kd_core::live::TransportError;
use kd_core::live::fake::{FakeApiServer, FakeResponse, RecordedRequest, RouteMatch};
use kd_core::workload::{WorkloadChange, WorkloadOutcome, WorkloadRequest, send_workload};
use serde_json::json;

const PATH: &str = "/apis/apps/v1/namespaces/payments/deployments/api";
const UID: &str = "0b7c1d4e-5f60-4a1b-9c2d-3e4f5a6b7c8d";

fn request(change: WorkloadChange) -> WorkloadRequest {
    WorkloadRequest {
        group: "apps".to_string(),
        version: "v1".to_string(),
        plural: "deployments".to_string(),
        namespace: Some("payments".to_string()),
        name: "api".to_string(),
        uid: UID.to_string(),
        kind_name: "Deployment".to_string(),
        change,
    }
}

fn scale() -> WorkloadRequest {
    request(WorkloadChange::Scale { replicas: 5 })
}

fn restart() -> WorkloadRequest {
    request(WorkloadChange::Restart {
        at: "2026-12-17T09:30:00Z".to_string(),
    })
}

fn header<'a>(sent: &'a RecordedRequest, name: &str) -> Option<&'a str> {
    sent.headers.get(name).and_then(|value| value.to_str().ok())
}

fn failure(outcome: WorkloadOutcome) -> (Code, Params, Vec<kd_api::EditCause>) {
    match outcome {
        WorkloadOutcome::Failed {
            code,
            params,
            causes,
            ..
        } => (code, params, causes),
        WorkloadOutcome::Applied { status } => panic!("applied ({status})"),
    }
}

#[tokio::test]
async fn a_scale_and_a_restart_are_one_merge_patch_each() {
    let scale_body = format!(r#"{{"metadata":{{"uid":"{UID}"}},"spec":{{"replicas":5}}}}"#);
    let restart_body = format!(
        r#"{{"metadata":{{"uid":"{UID}"}},"spec":{{"template":{{"metadata":{{"annotations":{{"kubectl.kubernetes.io/restartedAt":"2026-12-17T09:30:00Z"}}}}}}}}}}"#
    );
    for (asked, body) in [(scale(), scale_body), (restart(), restart_body)] {
        let server = FakeApiServer::new();
        server.always(
            RouteMatch::new(Method::PATCH, PATH),
            FakeResponse::json(200, r#"{"kind":"Deployment","apiVersion":"apps/v1"}"#),
        );
        let outcome = send_workload(&server, &asked).await;
        assert_eq!(outcome, WorkloadOutcome::Applied { status: 200 });
        let sent = server.requests();
        assert_eq!(sent.len(), 1, "{sent:?}");
        let sent = &sent[0];
        assert_eq!(sent.method, Method::PATCH);
        assert_eq!(sent.path, PATH);
        assert_eq!(sent.query, None, "no dryRun, no fieldManager");
        assert_eq!(sent.accept(), Some("application/json"));
        assert_eq!(
            header(sent, "content-type"),
            Some("application/merge-patch+json")
        );
        assert_eq!(String::from_utf8_lossy(&sent.body), body);
        assert!(!body.contains("resourceVersion"));
    }
}

#[tokio::test]
async fn the_answers_map_to_the_codes_of_each_action() {
    let invalid = json!({
        "kind": "Status",
        "message": "Deployment.apps \"api\" is invalid: spec.replicas: Invalid value",
        "reason": "Invalid",
        "details": {"causes": [{
            "reason": "FieldValueInvalid",
            "message": "Invalid value: must be greater than or equal to 0",
            "field": "spec.replicas"
        }]}
    })
    .to_string();
    let answers = || {
        [
            FakeResponse::kube_status(403, "Forbidden", "deployments.apps \"api\" is forbidden"),
            FakeResponse::kube_status(404, "NotFound", "deployments.apps \"api\" not found"),
            FakeResponse::kube_status(
                409,
                "Conflict",
                "Precondition failed: UID in precondition: x, UID in object meta: y",
            ),
            FakeResponse::json(422, &invalid),
            FakeResponse::kube_status(500, "InternalError", "etcd"),
        ]
    };
    let scale_codes = [
        Code::ScaleForbidden,
        Code::ScaleNotFound,
        Code::ScaleConflict,
        Code::ScaleInvalid,
        Code::ScaleFailed,
    ];
    let restart_codes = [
        Code::RestartForbidden,
        Code::RestartNotFound,
        Code::RestartConflict,
        Code::RestartInvalid,
        Code::RestartFailed,
    ];
    for (asked, codes) in [(scale(), scale_codes), (restart(), restart_codes)] {
        for (response, code) in answers().into_iter().zip(codes) {
            let server = FakeApiServer::new();
            server.always(RouteMatch::new(Method::PATCH, PATH), response);
            let (got, params, causes) = failure(send_workload(&server, &asked).await);
            assert_eq!(got, code);
            assert_eq!(server.requests().len(), 1, "{code}: exactly one request");
            assert!(params.contains_key(param::MESSAGE), "{code}: {params:?}");
            assert_eq!(
                params.get(param::KIND).map(String::as_str),
                Some("Deployment")
            );
            assert_eq!(
                params.get(param::NAMESPACE).map(String::as_str),
                Some("payments")
            );
            assert_eq!(params.get(param::NAME).map(String::as_str), Some("api"));
            let invalid = matches!(code, Code::ScaleInvalid | Code::RestartInvalid);
            assert_eq!(causes.len(), usize::from(invalid), "{code}");
            if invalid {
                assert_eq!(causes[0].field.as_deref(), Some("spec.replicas"));
            }
            if matches!(code, Code::ScaleFailed | Code::RestartFailed) {
                assert_eq!(params.get(param::STATUS).map(String::as_str), Some("500"));
            }
        }
    }

    // Without an answer the change may have been applied.
    let lost = TransportError::ConnectionLost {
        server: "https://k8s.test:6443".to_string(),
        reason: "connection closed before the response".to_string(),
    };
    for (asked, code) in [
        (scale(), Code::ScaleNoAnswer),
        (restart(), Code::RestartNoAnswer),
    ] {
        let server = FakeApiServer::new();
        server.always(
            RouteMatch::new(Method::PATCH, PATH),
            FakeResponse::fail(lost.clone()),
        );
        let (got, _, _) = failure(send_workload(&server, &asked).await);
        assert_eq!(got, code);
        assert_eq!(server.requests().len(), 1);
    }
}

/// A merge patch has no uid precondition: when the object was replaced, the API server
/// refuses the uid sent as an immutable field (422 Invalid, the cause `metadata.uid`).
/// That is the conflict of each action ("it changed"), never "invalid".
/// Gatekeeper refuses with a 403 of its own: the right is there.
#[tokio::test]
async fn a_rule_that_refuses_with_a_403_is_no_missing_right() {
    let message =
        "admission webhook \"validation.gatekeeper.sh\" denied the request: [kd-it-deny] no";
    for (asked, code) in [
        (scale(), Code::ScaleInvalid),
        (restart(), Code::RestartInvalid),
    ] {
        let server = FakeApiServer::new();
        server.always(
            RouteMatch::new(Method::PATCH, PATH),
            FakeResponse::kube_status(403, "Forbidden", message),
        );
        let (got, params, _) = failure(send_workload(&server, &asked).await);
        assert_eq!(got, code);
        assert_eq!(
            params.get(param::MESSAGE).map(String::as_str),
            Some(message)
        );
    }
}

#[tokio::test]
async fn a_uid_refused_as_immutable_is_the_conflict_of_each_action() {
    let replaced = |status: u16| {
        let body = json!({
            "kind": "Status",
            "apiVersion": "v1",
            "status": "Failure",
            "message": "Deployment.apps \"api\" is invalid: metadata.uid: Invalid value: \"0b7c1d4e-5f60-4a1b-9c2d-3e4f5a6b7c8d\": field is immutable",
            "reason": "Invalid",
            "details": {"causes": [{
                "reason": "FieldValueInvalid",
                "message": "Invalid value: \"0b7c1d4e-5f60-4a1b-9c2d-3e4f5a6b7c8d\": field is immutable",
                "field": "metadata.uid"
            }]},
            "code": status
        })
        .to_string();
        FakeResponse::json(status, &body)
    };
    for (asked, path, code) in [
        (scale(), PATH, Code::ScaleConflict),
        (restart(), PATH, Code::RestartConflict),
        (node(true), NODE_PATH, Code::CordonConflict),
        (cron_job(true), CRON_JOB_PATH, Code::SuspendConflict),
    ] {
        for status in [422, 400] {
            let server = FakeApiServer::new();
            server.always(RouteMatch::new(Method::PATCH, path), replaced(status));
            let (got, params, causes) = failure(send_workload(&server, &asked).await);
            assert_eq!(got, code, "{status}");
            assert_eq!(server.requests().len(), 1, "{code}: exactly one request");
            assert_eq!(params.get(param::NAME), Some(&asked.name));
            assert_eq!(causes.len(), 1);
            assert_eq!(causes[0].field.as_deref(), Some("metadata.uid"));
        }
    }
}

#[tokio::test]
async fn an_invalid_name_sends_nothing() {
    for name in ["API", "a:b", "../secrets", ""] {
        let server = FakeApiServer::new();
        let asked = WorkloadRequest {
            name: name.to_string(),
            ..scale()
        };
        let (code, _, _) = failure(send_workload(&server, &asked).await);
        assert_eq!(code, Code::ProtectedInvalidTarget, "{name}");
        assert!(server.requests().is_empty(), "{name}: nothing is sent");
    }
}

const NODE_PATH: &str = "/api/v1/nodes/worker-1";
const CRON_JOB_PATH: &str = "/apis/batch/v1/namespaces/payments/cronjobs/backup";

fn node(unschedulable: bool) -> WorkloadRequest {
    WorkloadRequest {
        group: String::new(),
        version: "v1".to_string(),
        plural: "nodes".to_string(),
        namespace: None,
        name: "worker-1".to_string(),
        uid: UID.to_string(),
        kind_name: "Node".to_string(),
        change: WorkloadChange::Cordon { unschedulable },
    }
}

fn cron_job(suspend: bool) -> WorkloadRequest {
    WorkloadRequest {
        group: "batch".to_string(),
        version: "v1".to_string(),
        plural: "cronjobs".to_string(),
        namespace: Some("payments".to_string()),
        name: "backup".to_string(),
        uid: UID.to_string(),
        kind_name: "CronJob".to_string(),
        change: WorkloadChange::Suspend { suspend },
    }
}

#[tokio::test]
async fn a_cordon_and_a_suspend_are_one_merge_patch_of_one_value_each() {
    let body = |field: &str, value: bool| {
        format!(r#"{{"metadata":{{"uid":"{UID}"}},"spec":{{"{field}":{value}}}}}"#)
    };
    for (asked, path, body) in [
        (node(true), NODE_PATH, body("unschedulable", true)),
        (node(false), NODE_PATH, body("unschedulable", false)),
        (cron_job(true), CRON_JOB_PATH, body("suspend", true)),
        (cron_job(false), CRON_JOB_PATH, body("suspend", false)),
    ] {
        let server = FakeApiServer::new();
        server.always(
            RouteMatch::new(Method::PATCH, path),
            FakeResponse::json(200, r#"{"kind":"Node","apiVersion":"v1"}"#),
        );
        let outcome = send_workload(&server, &asked).await;
        assert_eq!(outcome, WorkloadOutcome::Applied { status: 200 });
        let sent = server.requests();
        assert_eq!(sent.len(), 1, "{sent:?}");
        let sent = &sent[0];
        assert_eq!(sent.method, Method::PATCH);
        assert_eq!(sent.path, path);
        assert_eq!(sent.query, None);
        assert_eq!(sent.accept(), Some("application/json"));
        assert_eq!(
            header(sent, "content-type"),
            Some("application/merge-patch+json")
        );
        assert_eq!(String::from_utf8_lossy(&sent.body), body);
    }
}

#[tokio::test]
async fn the_answers_of_a_cordon_and_a_suspend_map_to_their_codes() {
    let answers = || {
        [
            FakeResponse::kube_status(403, "Forbidden", "nodes \"worker-1\" is forbidden"),
            FakeResponse::kube_status(404, "NotFound", "not found"),
            FakeResponse::kube_status(409, "Conflict", "Precondition failed: UID"),
            FakeResponse::kube_status(422, "Invalid", "invalid"),
            FakeResponse::kube_status(500, "InternalError", "etcd"),
        ]
    };
    let cordon_codes = [
        Code::CordonForbidden,
        Code::CordonNotFound,
        Code::CordonConflict,
        Code::CordonInvalid,
        Code::CordonFailed,
    ];
    let suspend_codes = [
        Code::SuspendForbidden,
        Code::SuspendNotFound,
        Code::SuspendConflict,
        Code::SuspendInvalid,
        Code::SuspendFailed,
    ];
    for (asked, path, codes) in [
        (node(false), NODE_PATH, cordon_codes),
        (cron_job(true), CRON_JOB_PATH, suspend_codes),
    ] {
        for (response, code) in answers().into_iter().zip(codes) {
            let server = FakeApiServer::new();
            server.always(RouteMatch::new(Method::PATCH, path), response);
            let (got, params, _) = failure(send_workload(&server, &asked).await);
            assert_eq!(got, code);
            assert_eq!(server.requests().len(), 1, "{code}: exactly one request");
            assert_eq!(
                params.get(param::NAMESPACE).map(String::as_str),
                asked.namespace.as_deref(),
                "{code}: a Node has no namespace"
            );
        }
    }
    let lost = TransportError::ConnectionLost {
        server: "https://k8s.test:6443".to_string(),
        reason: "connection closed before the response".to_string(),
    };
    for (asked, path, code) in [
        (node(true), NODE_PATH, Code::CordonNoAnswer),
        (cron_job(false), CRON_JOB_PATH, Code::SuspendNoAnswer),
    ] {
        let server = FakeApiServer::new();
        server.always(
            RouteMatch::new(Method::PATCH, path),
            FakeResponse::fail(lost.clone()),
        );
        let (got, _, _) = failure(send_workload(&server, &asked).await);
        assert_eq!(got, code);
    }
}
