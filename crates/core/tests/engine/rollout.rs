//! The versions of a Deployment and its rollback, over `FakeApiServer`: one `GET` of the
//! Deployment, a `LIST` of the ReplicaSets of its selector, then one JSON `PATCH` with the
//! template and the annotations of the version, as `kubectl rollout undo` sends it, and the
//! uid shown. A Deployment that changed since the popup, a paused rollout, a version no
//! longer kept or already current send no change.

use http::Method;
use kd_api::Code;
use kd_api::codes::param;
use kd_api::edit::EditChangeKind;
use kd_api::rollout::RollbackFacts;
use kd_core::confirmed::{WriteObject, WriteStep};
use kd_core::live::TransportError;
use kd_core::live::fake::{FakeApiServer, FakeResponse, RecordedRequest, RouteMatch};
use kd_core::rollout::{read_history, read_rollback, send_rollback};
use serde_json::{Value, json};

const UID: &str = "0b7c1d4e-5f60-4a1b-9c2d-3e4f5a6b7c8d";
const DEPLOYMENT: &str = "/apis/apps/v1/namespaces/payments/deployments/api";
const REPLICA_SETS: &str = "/apis/apps/v1/namespaces/payments/replicasets";

fn object() -> WriteObject {
    WriteObject {
        group: "apps".to_string(),
        version: "v1".to_string(),
        plural: "deployments".to_string(),
        namespace: Some("payments".to_string()),
        name: "api".to_string(),
        uid: UID.to_string(),
        kind_name: "Deployment".to_string(),
    }
}

/// The Pod template of `image`, with the hash of a ReplicaSet when `hash` is one.
fn template(image: &str, hash: Option<&str>) -> Value {
    let mut labels = json!({"app": "api"});
    if let Some(hash) = hash {
        labels["pod-template-hash"] = json!(hash);
    }
    json!({
        "metadata": {"labels": labels},
        "spec": {"containers": [
            {"name": "api", "image": format!("registry.example.io/api:{image}"),
                "env": [{"name": "LOG_LEVEL", "value": "info"}]},
            {"name": "proxy", "image": "envoy:1.33"},
        ]},
    })
}

fn deployment() -> Value {
    json!({
        "apiVersion": "apps/v1",
        "kind": "Deployment",
        "metadata": {
            "name": "api", "namespace": "payments", "uid": UID, "resourceVersion": "9000",
            "annotations": {
                "deployment.kubernetes.io/revision": "3",
                "kubectl.kubernetes.io/last-applied-configuration": "{}",
                "kubernetes.io/change-cause": "release 2.3",
                "team": "payments",
            },
        },
        "spec": {
            "replicas": 3,
            "selector": {"matchLabels": {"app": "api"}},
            "template": template("2.3", None),
        },
    })
}

fn replica_set(revision: u64, image: &str, pods: u64) -> Value {
    let hash = format!("hash{revision}");
    json!({
        "metadata": {
            "name": format!("api-{hash}"),
            "namespace": "payments",
            "creationTimestamp": format!("2026-12-0{revision}T08:00:00Z"),
            "annotations": {
                "deployment.kubernetes.io/revision": revision.to_string(),
                "deployment.kubernetes.io/desired-replicas": "3",
                "kubernetes.io/change-cause": format!("release {image}"),
            },
            "ownerReferences": [{"apiVersion": "apps/v1", "kind": "Deployment", "name": "api",
                "uid": UID, "controller": true}],
        },
        "spec": {"replicas": pods, "template": template(image, Some(&hash))},
        "status": {"replicas": pods, "readyReplicas": pods},
    })
}

fn versions() -> Vec<Value> {
    // The API server sorts by name; one ReplicaSet of another Deployment has the label too.
    let mut stranger = replica_set(9, "9.9", 1);
    stranger["metadata"]["ownerReferences"][0]["uid"] = json!("another");
    vec![
        replica_set(1, "2.1", 0),
        stranger,
        replica_set(3, "2.3", 3),
        replica_set(2, "2.2", 0),
    ]
}

fn list(items: &[Value]) -> FakeResponse {
    let list = json!({"kind": "ReplicaSetList", "metadata": {}, "items": items});
    FakeResponse::json(200, &list.to_string())
}

fn cluster(deployment: &Value, versions: &[Value]) -> FakeApiServer {
    let server = FakeApiServer::new();
    server.always(
        RouteMatch::get(DEPLOYMENT),
        FakeResponse::json(200, &deployment.to_string()),
    );
    server.always(RouteMatch::get(REPLICA_SETS), list(versions));
    server
}

fn changes(server: &FakeApiServer) -> Vec<RecordedRequest> {
    server
        .requests()
        .into_iter()
        .filter(|sent| sent.method != Method::GET)
        .collect()
}

async fn facts(revision: Option<u64>) -> RollbackFacts {
    let server = cluster(&deployment(), &versions());
    read_rollback(&server, &object(), revision)
        .await
        .expect("the facts of the popup")
}

#[tokio::test]
async fn the_history_is_one_get_and_the_replica_sets_of_the_selector() {
    let server = cluster(&deployment(), &versions());
    let history = read_history(&server, &object()).await.expect("the history");
    let sent = server.requests();
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_eq!((sent[0].path.as_str(), &sent[0].query), (DEPLOYMENT, &None));
    assert_eq!(sent[1].path, REPLICA_SETS);
    assert_eq!(
        sent[1].query.as_deref(),
        Some("labelSelector=app%3Dapi&limit=100")
    );
    assert_eq!(history.uid, UID);
    assert!(!history.paused && history.argo_cd.is_none());
    let shown: Vec<(u64, bool, u32, &str)> = history
        .revisions
        .iter()
        .map(|version| {
            (
                version.revision,
                version.current,
                version.pods,
                version.images[0].as_str(),
            )
        })
        .collect();
    assert_eq!(
        shown,
        [
            (3, true, 3, "registry.example.io/api:2.3"),
            (2, false, 0, "registry.example.io/api:2.2"),
            (1, false, 0, "registry.example.io/api:2.1"),
        ]
    );
    assert_eq!(
        history.revisions[1].change_cause.as_deref(),
        Some("release 2.2")
    );
    // The current version changes nothing; another one its image, named by its container.
    assert!(history.revisions[0].changes.is_empty());
    let changes = &history.revisions[1].changes;
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!(changes[0].path, "spec.containers[api].image");
    assert_eq!(changes[0].kind, EditChangeKind::Changed);
    assert_eq!(
        (changes[0].before.as_deref(), changes[0].after.as_deref()),
        (
            Some("registry.example.io/api:2.3"),
            Some("registry.example.io/api:2.2")
        )
    );
}

#[tokio::test]
async fn a_long_history_is_read_page_by_page() {
    let server = FakeApiServer::new();
    server.always(
        RouteMatch::get(DEPLOYMENT),
        FakeResponse::json(200, &deployment().to_string()),
    );
    server.always(
        RouteMatch::get(REPLICA_SETS).query("continue", "next=="),
        list(&versions()[2..]),
    );
    let first = json!({"metadata": {"continue": "next=="}, "items": versions()[..2]});
    server.always(
        RouteMatch::get(REPLICA_SETS),
        FakeResponse::json(200, &first.to_string()),
    );
    let history = read_history(&server, &object()).await.expect("the history");
    assert_eq!(history.revisions.len(), 3);
    assert_eq!(
        server.requests()[2].query.as_deref(),
        Some("labelSelector=app%3Dapi&limit=100&continue=next%3D%3D")
    );
}

#[tokio::test]
async fn a_rollback_sends_the_patch_of_kubectl_with_the_uid() {
    let server = cluster(&deployment(), &versions());
    server.always(
        RouteMatch::new(Method::PATCH, DEPLOYMENT),
        FakeResponse::json(200, "{}"),
    );
    let shown = facts(Some(1)).await;
    assert_eq!((shown.from, shown.to), (Some(3), 1));
    assert_eq!(send_rollback(&server, &object(), &shown).await, Ok(200));
    let sent = changes(&server);
    assert_eq!(sent.len(), 1, "one change: {sent:?}");
    assert_eq!((sent[0].path.as_str(), &sent[0].query), (DEPLOYMENT, &None));
    assert_eq!(
        sent[0]
            .headers
            .get("content-type")
            .and_then(|value| value.to_str().ok()),
        Some("application/json-patch+json")
    );
    // The template without the hash of its ReplicaSet; the annotations of the version, and
    // those that describe the Deployment as they are ("team" was added later: it goes, as
    // with kubectl).
    let body: Value = serde_json::from_slice(&sent[0].body).expect("a JSON body");
    assert_eq!(
        body,
        json!([
            {"op": "replace", "path": "/spec/template", "value": template("2.1", None)},
            {"op": "replace", "path": "/metadata/annotations", "value": {
                "deployment.kubernetes.io/revision": "3",
                "kubectl.kubernetes.io/last-applied-configuration": "{}",
                "kubernetes.io/change-cause": "release 2.1",
            }},
            {"op": "replace", "path": "/metadata/uid", "value": UID},
        ])
    );
}

#[tokio::test]
async fn no_version_asked_is_the_one_before() {
    assert_eq!(facts(None).await.to, 2);
    // After a rollback to 2, its ReplicaSet is the version 4: the one before is 3.
    let mut rolled_back = deployment();
    rolled_back["spec"]["template"] = template("2.2", None);
    let mut held = versions();
    held[3] = replica_set(4, "2.2", 3);
    let server = cluster(&rolled_back, &held);
    let shown = read_rollback(&server, &object(), None)
        .await
        .expect("the facts");
    assert_eq!((shown.from, shown.to), (Some(4), 3));
}

#[tokio::test]
async fn what_changed_since_the_popup_sends_nothing() {
    let shown = facts(Some(2)).await;
    let mut replaced = deployment();
    replaced["metadata"]["uid"] = json!("another");
    let mut edited = deployment();
    edited["spec"]["template"] = template("2.4", None);
    let mut paused = deployment();
    paused["spec"]["paused"] = json!(true);
    let kept = versions();
    for (deployment, versions, code) in [
        (&replaced, &kept[..], Code::WriteConflict),
        (&edited, &kept[..], Code::WriteConflict),
        (&paused, &kept[..], Code::WriteRolloutPaused),
        (&deployment(), &kept[..3], Code::WriteRevisionGone),
    ] {
        let server = cluster(deployment, versions);
        let refused = send_rollback(&server, &object(), &shown)
            .await
            .expect_err("refused");
        assert_eq!((refused.code, refused.step), (code, WriteStep::Read));
        assert!(changes(&server).is_empty(), "{code}: nothing is sent");
    }
}

#[tokio::test]
async fn a_popup_with_nothing_to_offer_says_why() {
    let refusal = async |deployment: Value, versions: &[Value], revision| {
        let server = cluster(&deployment, versions);
        read_rollback(&server, &object(), revision)
            .await
            .expect_err("no popup")
    };
    let current = refusal(deployment(), &versions(), Some(3)).await;
    assert_eq!(current.code, Code::WriteRevisionCurrent);
    assert_eq!(current.params.get(param::REVISION), Some(&"3".to_string()));
    let gone = refusal(deployment(), &versions(), Some(7)).await;
    assert_eq!(gone.code, Code::WriteRevisionGone);
    assert_eq!(gone.params.get(param::REVISION), Some(&"7".to_string()));
    // The only version there is.
    let alone = refusal(deployment(), &versions()[2..3], None).await;
    assert_eq!(alone.code, Code::WriteRevisionGone);
    assert_eq!(alone.params.get(param::REVISION), None);
}

#[tokio::test]
async fn the_answers_of_the_server_have_their_codes() {
    let shown = facts(Some(2)).await;
    let status = |code: u16, details: Value| {
        let status = json!({"kind": "Status", "message": "refused", "details": details});
        FakeResponse::json(code, &status.to_string())
    };
    let uid = json!({"causes": [{"reason": "FieldValueInvalid", "field": "metadata.uid",
        "message": "field is immutable"}]});
    let template = json!({"causes": [{"reason": "FieldValueInvalid",
        "field": "spec.template.spec.containers[0].image", "message": "Required value"}]});
    for (answer, code) in [
        (status(403, Value::Null), Code::WriteForbidden),
        (status(409, Value::Null), Code::WriteConflict),
        (status(422, uid), Code::WriteConflict),
        (status(422, template), Code::WriteInvalid),
        (status(500, Value::Null), Code::WriteFailed),
        (
            FakeResponse::fail(TransportError::ConnectionLost {
                server: "https://k8s.test:6443".to_string(),
                reason: "closed".to_string(),
            }),
            Code::WriteNoAnswer,
        ),
    ] {
        let server = cluster(&deployment(), &versions());
        server.always(RouteMatch::new(Method::PATCH, DEPLOYMENT), answer);
        let refused = send_rollback(&server, &object(), &shown)
            .await
            .expect_err("refused");
        assert_eq!((refused.code, refused.step), (code, WriteStep::Write));
        assert_eq!(changes(&server).len(), 1, "no retry");
    }
}

#[tokio::test]
async fn a_list_refused_names_the_replica_sets() {
    let server = FakeApiServer::new();
    server.always(
        RouteMatch::get(DEPLOYMENT),
        FakeResponse::json(200, &deployment().to_string()),
    );
    let status = json!({"kind": "Status", "message": "forbidden"});
    server.always(
        RouteMatch::get(REPLICA_SETS),
        FakeResponse::json(403, &status.to_string()),
    );
    let refused = read_history(&server, &object()).await.expect_err("refused");
    assert_eq!(refused.code, Code::ReadForbidden);
    assert_eq!(refused.step, WriteStep::List);
    // The Deployment was read: only its ReplicaSets were refused.
    let param = |name: &str| refused.params.get(name).map(String::as_str);
    assert_eq!(param(param::KIND), Some("ReplicaSets"));
    assert_eq!(param(param::NAMESPACE), Some("payments"));
    assert_eq!(param(param::NAME), None);
}

#[tokio::test]
async fn argo_cd_is_known_by_what_it_writes_on_the_object() {
    let tracked = |change: Value| async move {
        let mut read = deployment();
        for (name, value) in change.as_object().expect("metadata") {
            read["metadata"][name] = value.clone();
        }
        let server = cluster(&read, &versions());
        read_rollback(&server, &object(), Some(2))
            .await
            .expect("the facts")
            .argo_cd
            .map(|argo| argo.application)
    };
    let shop = Some(Some("shop".to_string()));
    let id = json!({"annotations": {
        "argocd.argoproj.io/tracking-id": "shop:apps/Deployment:payments/api"}});
    assert_eq!(tracked(id).await, shop);
    let instance = json!({"labels": {"argocd.argoproj.io/instance": "shop"}});
    assert_eq!(tracked(instance).await, shop);
    // The label Argo CD uses by default is also the one of Helm: only its own field
    // manager says that Argo CD applied the object.
    let helm = json!({"labels": {"app.kubernetes.io/instance": "shop"}});
    assert_eq!(tracked(helm.clone()).await, None);
    let mut applied = helm;
    applied["managedFields"] = json!([{"manager": "argocd-controller", "operation": "Update"}]);
    assert_eq!(tracked(applied).await, shop);
    let unnamed = json!({"managedFields": [{"manager": "argocd-controller"}]});
    assert_eq!(tracked(unnamed).await, Some(None));
}
