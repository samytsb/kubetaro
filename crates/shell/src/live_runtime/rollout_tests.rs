//! The versions of a Deployment and its rollback, from the detail to the cluster, over the
//! in-process fake cluster: opening the detail reads the Deployment and its ReplicaSets;
//! the popup reads them again; the button sends one JSON `PATCH`, the one of `kubectl
//! rollout undo` with the uid shown. A 403 gives the `kubectl auth can-i` command of the
//! request refused, a 409 its code, and a paused rollout has no popup.

use http::Method;
use kd_api::codes::param;
use kd_api::protected::ProtectedAction;
use kd_api::rollout::{ArgoTracking, RollbackFacts, RolloutHistory, RolloutState};
use kd_api::{Code, Command, Event, EventMessage, Kind, ObjectKey, ResourceId};
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use serde_json::{Value, json};

use super::protected_tests::{
    CONTEXT, ask, capture_turn, is_protected_answer, next_matching, press, send, writes,
};
use super::tests::{Fixture, dataset_pods, pods_cluster, start_live, wait_live};
use crate::live::LiveHost;

const DEPLOYMENT: &str = "/apis/apps/v1/namespaces/payments/deployments/api";
const REPLICA_SETS: &str = "/apis/apps/v1/namespaces/payments/replicasets";
const UID: &str = "0b7c1d4e-0000-4000-8000-0000000000b1";

fn template(image: &str, hash: Option<&str>) -> Value {
    let mut labels = json!({"app": "api"});
    if let Some(hash) = hash {
        labels["pod-template-hash"] = json!(hash);
    }
    json!({"metadata": {"labels": labels},
        "spec": {"containers": [{"name": "api", "image": image}]}})
}

/// The Deployment at `api:2`, applied by Argo CD.
fn deployment(paused: bool) -> Value {
    json!({
        "apiVersion": "apps/v1", "kind": "Deployment",
        "metadata": {"name": "api", "namespace": "payments", "uid": UID,
            "resourceVersion": "41", "creationTimestamp": "2026-12-01T08:00:00Z",
            "annotations": {
                "deployment.kubernetes.io/revision": "2",
                "argocd.argoproj.io/tracking-id": "shop:apps/Deployment:payments/api"}},
        "spec": {"replicas": 2, "paused": paused, "selector": {"matchLabels": {"app": "api"}},
            "template": template("api:2", None)},
    })
}

fn replica_set(revision: u64, pods: u64) -> Value {
    let hash = format!("h{revision}");
    json!({
        "metadata": {"name": format!("api-{hash}"), "namespace": "payments",
            "creationTimestamp": format!("2026-12-0{revision}T08:00:00Z"),
            "annotations": {"deployment.kubernetes.io/revision": revision.to_string()},
            "ownerReferences": [{"apiVersion": "apps/v1", "kind": "Deployment", "name": "api",
                "uid": UID, "controller": true}]},
        "spec": {"replicas": pods, "template": template(&format!("api:{revision}"), Some(&hash))},
        "status": {"replicas": pods, "readyReplicas": pods},
    })
}

fn cluster(paused: bool) -> FakeApiServer {
    let server = pods_cluster("jane", &dataset_pods(1));
    server.always(
        RouteMatch::get(DEPLOYMENT),
        FakeResponse::json(200, &deployment(paused).to_string()),
    );
    server
}

fn versions() -> FakeResponse {
    let list = json!({"kind": "ReplicaSetList", "metadata": {},
        "items": [replica_set(1, 0), replica_set(2, 2)]});
    FakeResponse::json(200, &list.to_string())
}

fn key() -> ObjectKey {
    let deployments = ResourceId::of("apps", "deployments");
    ObjectKey::namespaced(Kind::Resource(deployments), "payments", "api")
}

fn connected(fixture: &Fixture, server: &FakeApiServer) -> LiveHost {
    let host = start_live(fixture.config(Some(CONTEXT)), server);
    let kinds = host.kinds();
    wait_live(&host, |status| {
        status.connection.identity.is_confirmed()
            && kinds
                .load()
                .get(ResourceId::of("apps", "deployments"))
                .is_some()
    });
    host
}

/// Opens the detail and returns what the host says of its versions once they are read. The
/// uid of the Deployment is known then: its detail is read too.
fn open(host: &LiveHost, seen: &mut Vec<EventMessage>) -> RolloutState {
    send(host, Command::OpenDetail { key: key() });
    let read = next_matching(
        host,
        seen,
        |event| matches!(event, Event::RolloutUpdated { state, .. } if *state != RolloutState::Reading),
    );
    let known = |message: &EventMessage| {
        matches!(&message.body, Event::DetailUpdated { detail }
            if detail.metadata.created_at != kd_api::UnixMillis::default())
    };
    if !seen.iter().any(known) {
        next_matching(host, seen, |event| {
            matches!(event, Event::DetailUpdated { detail }
                if detail.metadata.created_at != kd_api::UnixMillis::default())
        });
    }
    match read {
        Event::RolloutUpdated { deployment, state } => {
            assert_eq!(deployment, key());
            state
        }
        other => panic!("{other:?}"),
    }
}

fn rollback(revision: Option<u64>) -> ProtectedAction {
    ProtectedAction::Rollback {
        object: key(),
        revision,
    }
}

/// The popup once it says the version: its number and its facts.
fn popup(
    host: &LiveHost,
    seen: &mut Vec<EventMessage>,
    revision: Option<u64>,
) -> (u64, RollbackFacts) {
    let first = ask(host, seen, &rollback(revision));
    assert!(first.write.is_some_and(|facts| facts.rollback.is_none()));
    match next_matching(host, seen, is_protected_answer) {
        Event::ConfirmationRequired { request } => (
            request.request,
            *request
                .write
                .and_then(|facts| facts.rollback)
                .expect("what it changes"),
        ),
        other => panic!("{other:?}"),
    }
}

fn code_and_command(event: &Event) -> (Code, Option<&str>) {
    let (Event::WriteFailed { code, params, .. } | Event::ActionUnavailable { code, params, .. }) =
        event
    else {
        panic!("{event:?}");
    };
    (*code, params.get(param::COMMAND).map(String::as_str))
}

#[test]
fn a_rollback_sends_the_patch_of_kubectl_after_its_popup() {
    // Not while another test counts the log lines of its requests.
    let _turn = capture_turn();
    let server = cluster(false);
    server.always(RouteMatch::get(REPLICA_SETS), versions());
    let patch = || RouteMatch::new(Method::PATCH, DEPLOYMENT);
    server.on(patch(), FakeResponse::json(200, "{}"));
    server.on(patch(), FakeResponse::kube_status(403, "Forbidden", "no"));
    server.on(patch(), FakeResponse::kube_status(409, "Conflict", "no"));
    let fixture = Fixture::new();
    let host = connected(&fixture, &server);
    let mut seen = Vec::new();

    // The detail: two versions, the second one runs, Argo CD manages the Deployment.
    let RolloutState::Read { history } = open(&host, &mut seen) else {
        panic!("{:?}", seen.last());
    };
    let RolloutHistory {
        uid,
        paused,
        revisions,
        argo_cd,
        ..
    } = &history;
    assert_eq!((uid.as_str(), *paused), (UID, false));
    let shown: Vec<(u64, bool, u32)> = revisions
        .iter()
        .map(|version| (version.revision, version.current, version.pods))
        .collect();
    assert_eq!(shown, [(2, true, 2), (1, false, 0)]);
    let shop = Some(ArgoTracking {
        application: Some("shop".to_string()),
    });
    assert_eq!(*argo_cd, shop);

    // Without a version: the one before, as `kubectl rollout undo`.
    let (request, facts) = popup(&host, &mut seen, None);
    assert_eq!((facts.from, facts.to), (Some(2), 1));
    assert_eq!(facts.images, ["api:1"]);
    assert_eq!(facts.changes[0].path, "spec.containers[api].image");
    assert_eq!(facts.argo_cd, shop);
    assert!(writes(&server).is_empty(), "nothing before the button");
    let applied = press(&host, &mut seen, request);
    assert!(
        matches!(&applied, Event::WriteApplied { action, .. } if *action == rollback(None)),
        "{applied:?}"
    );
    let sent = writes(&server);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].path, DEPLOYMENT);
    let media_type = sent[0]
        .headers
        .get("content-type")
        .map(|value| value.as_bytes());
    assert_eq!(media_type, Some(&b"application/json-patch+json"[..]));
    let body: Value = serde_json::from_slice(&sent[0].body).expect("a JSON patch");
    assert_eq!(
        body,
        json!([
            {"op": "replace", "path": "/spec/template", "value": template("api:1", None)},
            {"op": "replace", "path": "/metadata/annotations",
                "value": {"deployment.kubernetes.io/revision": "2"}},
            {"op": "replace", "path": "/metadata/uid", "value": UID},
        ])
    );

    // Refused, then changed in between.
    let (request, _) = popup(&host, &mut seen, Some(1));
    let refused = press(&host, &mut seen, request);
    let command = format!(
        "kubectl auth can-i patch deployments.apps --namespace=payments --context={CONTEXT}"
    );
    assert_eq!(
        code_and_command(&refused),
        (Code::WriteForbidden, Some(command.as_str()))
    );
    let (request, _) = popup(&host, &mut seen, Some(1));
    let conflict = press(&host, &mut seen, request);
    assert_eq!(code_and_command(&conflict), (Code::WriteConflict, None));

    // A version it does not keep, and the one it runs: no popup stays, nothing is sent.
    for (revision, code) in [
        (7, Code::WriteRevisionGone),
        (2, Code::WriteRevisionCurrent),
    ] {
        ask(&host, &mut seen, &rollback(Some(revision)));
        let answer = next_matching(&host, &mut seen, is_protected_answer);
        assert_eq!(code_and_command(&answer), (code, None));
    }
    host.shutdown().expect("host stops");
    assert_eq!(writes(&server).len(), 3);
}

#[test]
fn a_paused_rollout_has_no_popup_and_a_refused_list_says_the_command() {
    let _turn = capture_turn();
    let server = cluster(true);
    // For the versions only: "Why?" lists the ReplicaSets too, without a selector, and may come
    // first.
    let of_the_versions = || RouteMatch::get(REPLICA_SETS).query("labelSelector", "app=api");
    server.on(
        of_the_versions(),
        FakeResponse::kube_status(403, "Forbidden", "no"),
    );
    server.always(of_the_versions(), versions());
    server.always(RouteMatch::get(REPLICA_SETS), versions());
    let fixture = Fixture::new();
    let host = connected(&fixture, &server);
    let mut seen = Vec::new();
    let RolloutState::Failed { code, params } = open(&host, &mut seen) else {
        panic!("{:?}", seen.last());
    };
    let command = format!(
        "kubectl auth can-i list replicasets.apps --namespace=payments --context={CONTEXT}"
    );
    assert_eq!(code, Code::WriteForbidden);
    assert_eq!(params.get(param::COMMAND), Some(&command));
    ask(&host, &mut seen, &rollback(None));
    let answer = next_matching(&host, &mut seen, is_protected_answer);
    assert_eq!(code_and_command(&answer), (Code::WriteRolloutPaused, None));
    host.shutdown().expect("host stops");
    assert!(writes(&server).is_empty());
}
