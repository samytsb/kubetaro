//! The orders of `kubectl argo rollouts` and the analyses of an open Rollout, over
//! `FakeApiServer`: each body that is sent, each refusal that sends nothing, and the older
//! CRD without the subresource `status`.

use http::Method;
use kd_api::Code;
use kd_api::argo_rollout::{RolloutFacts, RolloutOrder, StepChange};
use kd_api::codes::param;
use kd_core::argo_rollout::{read_order, read_runs, send_order};
use kd_core::confirmed::WriteObject;
use kd_core::live::fake::{FakeApiServer, FakeResponse, RecordedRequest, RouteMatch};
use serde_json::{Value, json};

const UID: &str = "0b7c1d4e-5f60-4a1b-9c2d-3e4f5a6b7c8d";
const PATH: &str = "/apis/argoproj.io/v1alpha1/namespaces/shop/rollouts/api";
const STATUS: &str = "/apis/argoproj.io/v1alpha1/namespaces/shop/rollouts/api/status";
const APPLICATIONS: &str = "/apis/argoproj.io/v1alpha1/applications";
const RUNS: &str = "/apis/argoproj.io/v1alpha1/namespaces/shop/analysisruns";
const SETS: &str = "/apis/apps/v1/namespaces/shop/replicasets";
/// 2026-12-25T09:30:00Z.
const NOW: i64 = 1_798_191_000_000;

fn object() -> WriteObject {
    WriteObject {
        group: "argoproj.io".to_string(),
        version: "v1alpha1".to_string(),
        plural: "rollouts".to_string(),
        namespace: Some("shop".to_string()),
        name: "api".to_string(),
        uid: UID.to_string(),
        kind_name: "Rollout".to_string(),
    }
}

/// A canary in the pause of its step 2 of 5.
fn canary() -> Value {
    json!({
        "apiVersion": "argoproj.io/v1alpha1",
        "kind": "Rollout",
        "metadata": {"name": "api", "namespace": "shop", "uid": UID, "resourceVersion": "4711",
            "generation": 13, "annotations": {"rollout.argoproj.io/revision": "13"}},
        "spec": {
            "replicas": 10,
            "strategy": {"canary": {
                "maxUnavailable": 1,
                "trafficRouting": {"nginx": {"stableIngress": "api"}},
                "steps": [
                    {"setWeight": 20}, {"pause": {}},
                    {"setWeight": 50}, {"analysis": {"templates": [{"templateName": "rate"}]}},
                    {"pause": {}},
                ],
            }},
        },
        "status": {
            "observedGeneration": "13", "phase": "Paused", "controllerPause": true,
            "currentPodHash": "new", "stableRS": "old", "currentStepIndex": 1,
            "pauseConditions": [
                {"reason": "CanaryPauseStep", "startTime": "2026-12-25T09:30:00Z"}],
        },
    })
}

fn blue_green() -> Value {
    let mut rollout = canary();
    rollout["spec"]["strategy"] = json!({"blueGreen": {"activeService": "web",
        "prePromotionAnalysis": {"templates": [{"templateName": "smoke"}]}}});
    rollout["status"]["blueGreen"] = json!({"activeSelector": "old", "previewSelector": "new"});
    rollout["status"]["pauseConditions"][0]["reason"] = json!("BlueGreenPause");
    rollout
}

fn with(mut rollout: Value, pointer: &str, value: Value) -> Value {
    let (parent, name) = pointer.rsplit_once('/').expect("a pointer");
    rollout
        .pointer_mut(parent)
        .and_then(Value::as_object_mut)
        .expect("an object")
        .insert(name.to_string(), value);
    rollout
}

/// The canary between two steps: no pause.
fn moving(index: u32) -> Value {
    let mut rollout = with(canary(), "/status/currentStepIndex", json!(index));
    rollout["status"]["phase"] = json!("Progressing");
    rollout["status"]["controllerPause"] = json!(false);
    rollout["status"]["pauseConditions"] = json!([]);
    rollout
}

fn aborted() -> Value {
    with(moving(0), "/status/abort", json!(true))
}

fn held(rollout: Value) -> Value {
    with(rollout, "/spec/paused", json!(true))
}

/// A server that holds `read` and takes every change, on `/status` too when `subresource`.
fn holding(read: &Value, subresource: bool) -> FakeApiServer {
    let server = FakeApiServer::new();
    let ok = || FakeResponse::json(200, "{}");
    server.always(
        RouteMatch::get(PATH),
        FakeResponse::json(200, &read.to_string()),
    );
    server.always(RouteMatch::new(Method::PATCH, PATH), ok());
    server.always(
        RouteMatch::new(Method::PATCH, STATUS),
        if subresource {
            ok()
        } else {
            FakeResponse::kube_status(404, "NotFound", "the server could not find it")
        },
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

/// What the popup of `order` says for `rollout`.
async fn shown(rollout: &Value, order: RolloutOrder) -> RolloutFacts {
    let server = holding(rollout, true);
    let facts = read_order(&server, &object(), order)
        .await
        .expect("what the popup shows");
    assert_eq!(server.requests().len(), 1, "one GET, and nothing else");
    facts
}

/// Every change `order` sends for `rollout`: the path after the object, and the body.
async fn sent(rollout: &Value, order: RolloutOrder, subresource: bool) -> Vec<(String, Value)> {
    let facts = shown(rollout, order).await;
    let server = holding(rollout, subresource);
    let status = send_order(&server, &object(), order, &facts, NOW).await;
    assert_eq!(status, Ok(200), "{order:?}");
    changes(&server)
        .into_iter()
        .map(|patch| {
            assert_eq!(patch.method, Method::PATCH);
            assert_eq!(
                patch
                    .headers
                    .get("content-type")
                    .and_then(|value| value.to_str().ok()),
                Some("application/merge-patch+json")
            );
            (
                patch.path.trim_start_matches(PATH).to_string(),
                serde_json::from_slice(&patch.body).expect("JSON"),
            )
        })
        .collect()
}

fn on_status(body: Value) -> Vec<(String, Value)> {
    vec![("/status".to_string(), body)]
}

#[tokio::test]
async fn a_promotion_ends_the_pause_or_goes_to_the_next_step() {
    let version = json!({"resourceVersion": "4711"});
    assert_eq!(
        sent(&canary(), RolloutOrder::Promote, true).await,
        on_status(json!({"metadata": version, "status": {"pauseConditions": null}}))
    );
    assert_eq!(
        sent(&blue_green(), RolloutOrder::Promote, true).await,
        on_status(json!({"metadata": version, "status": {"pauseConditions": null}}))
    );
    // Between two pauses, the step it is at is passed.
    assert_eq!(
        sent(&moving(3), RolloutOrder::Promote, true).await,
        on_status(json!({"metadata": version,
            "status": {"pauseConditions": null, "currentStepIndex": 4}}))
    );
    // An analysis that said neither yes nor no.
    let mut undecided = with(canary(), "/status/currentStepIndex", json!(3));
    undecided["status"]["canary"] =
        json!({"currentStepAnalysisRunStatus": {"name": "api-1", "status": "Inconclusive"}});
    assert_eq!(
        sent(&undecided, RolloutOrder::Promote, true).await,
        on_status(json!({"metadata": version, "status": {
            "pauseConditions": null, "controllerPause": false, "currentStepIndex": 4}}))
    );
}

/// `spec.paused`, set by `kubectl argo rollouts pause`: the object is changed after the
/// status. A controller that looks in between forgets that it had paused, and would begin the
/// same pause again: the step is passed, not only its pause.
#[tokio::test]
async fn a_promotion_takes_the_pause_of_the_spec_away() {
    let step = canary()["status"]["currentStepIndex"]
        .as_u64()
        .expect("a step");
    assert_eq!(
        sent(&held(canary()), RolloutOrder::Promote, true).await,
        [
            (
                "/status".to_string(),
                json!({"metadata": {"resourceVersion": "4711"}, "status": {
                    "pauseConditions": null, "controllerPause": false,
                    "currentStepIndex": step + 1}})
            ),
            (
                String::new(),
                json!({"metadata": {"uid": UID}, "spec": {"paused": false}})
            ),
        ]
    );
    // Nothing comes, and the spec holds it: only the spec changes.
    let idle = held(with(moving(5), "/status/stableRS", json!("new")));
    assert_eq!(
        sent(&idle, RolloutOrder::Promote, true).await,
        [(
            String::new(),
            json!({"metadata": {"uid": UID}, "spec": {"paused": false}})
        )]
    );
}

#[tokio::test]
async fn the_other_orders_are_word_for_word_those_of_the_plugin() {
    assert_eq!(
        sent(&canary(), RolloutOrder::PromoteFull, true).await,
        on_status(json!({"metadata": {"resourceVersion": "4711"},
            "status": {"promoteFull": true}}))
    );
    assert_eq!(
        sent(&canary(), RolloutOrder::Abort, true).await,
        on_status(json!({"status": {"abort": true}}))
    );
    assert_eq!(
        sent(&aborted(), RolloutOrder::Retry, true).await,
        on_status(json!({"status": {"abort": false}}))
    );
    assert_eq!(
        sent(&canary(), RolloutOrder::Restart, true).await,
        [(
            String::new(),
            json!({"metadata": {"uid": UID}, "spec": {"restartAt": "2026-12-25T09:30:00Z"}})
        )]
    );
}

/// An older CRD has no subresource: the change goes to the object, after the 404.
#[tokio::test]
async fn without_the_subresource_the_object_itself_is_changed() {
    let promoted = sent(&held(canary()), RolloutOrder::Promote, false).await;
    assert_eq!(promoted.len(), 2, "one change of the object does it all");
    assert_eq!(
        promoted[1],
        (
            String::new(),
            json!({"metadata": {"resourceVersion": "4711"}, "spec": {"paused": false},
                "status": {"pauseConditions": null}})
        )
    );
    let aborts = sent(&canary(), RolloutOrder::Abort, false).await;
    assert_eq!(
        aborts[1],
        (String::new(), json!({"status": {"abort": true}}))
    );
}

#[tokio::test]
async fn the_popup_says_what_happens_to_the_traffic() {
    let promote = shown(&canary(), RolloutOrder::Promote).await;
    assert_eq!(promote.weight, Some((20, 50)));
    assert_eq!(
        promote.step,
        Some(StepChange {
            from: Some(2),
            to: Some(3),
            count: 5
        })
    );
    assert_eq!((promote.revision, promote.stops_at), (Some(13), Some(5)));
    assert!(promote.canary && !promote.by_pods && !promote.skips_analyses);

    // `maxTrafficWeight`: the popup knows what the whole is.
    let thousand = with(
        canary(),
        "/spec/strategy/canary/trafficRouting/maxTrafficWeight",
        json!(1000),
    );
    let full = shown(&thousand, RolloutOrder::PromoteFull).await;
    assert_eq!((full.weight, full.max_weight), (Some((20, 1000)), 1000));
    assert_eq!(promote.max_weight, 100);

    let full = shown(&canary(), RolloutOrder::PromoteFull).await;
    assert_eq!((full.weight, full.stops_at), (Some((20, 100)), None));
    assert!(full.skips_analyses);

    let abort = shown(&canary(), RolloutOrder::Abort).await;
    assert_eq!(abort.weight, Some((20, 0)));

    let retry = shown(&aborted(), RolloutOrder::Retry).await;
    assert_eq!((retry.weight, retry.stops_at), (Some((0, 20)), Some(2)));

    let restart = shown(&canary(), RolloutOrder::Restart).await;
    assert_eq!(
        (restart.pods, restart.at_a_time.as_deref()),
        (10, Some("1"))
    );

    let switch = shown(&blue_green(), RolloutOrder::Promote).await;
    assert!(!switch.canary && !switch.switched && switch.weight.is_none());
    let after = with(
        blue_green(),
        "/status/blueGreen/activeSelector",
        json!("new"),
    );
    assert!(shown(&after, RolloutOrder::Abort).await.switched);
}

#[tokio::test]
async fn each_refusal_sends_nothing() {
    let idle = with(moving(5), "/status/stableRS", json!("new"));
    let deleting = with(
        canary(),
        "/metadata/deletionTimestamp",
        json!("2026-12-24T10:00:00Z"),
    );
    let empty = with(canary(), "/spec/replicas", json!(0));
    let mut no_pause = blue_green();
    no_pause["status"]["pauseConditions"] = json!([]);
    for (read, order, code) in [
        (&deleting, RolloutOrder::Promote, Code::WriteBeingDeleted),
        (&idle, RolloutOrder::Promote, Code::WriteRolloutIdle),
        (&idle, RolloutOrder::PromoteFull, Code::WriteRolloutIdle),
        (&idle, RolloutOrder::Abort, Code::WriteRolloutIdle),
        (&aborted(), RolloutOrder::Promote, Code::WriteRolloutAborted),
        (&aborted(), RolloutOrder::Abort, Code::WriteRolloutAborted),
        (&canary(), RolloutOrder::Retry, Code::WriteRolloutNotAborted),
        (&no_pause, RolloutOrder::Promote, Code::WriteRolloutNoStep),
        (
            &held(canary()),
            RolloutOrder::PromoteFull,
            Code::WriteRolloutHeld,
        ),
        (&empty, RolloutOrder::Restart, Code::WriteRolloutNoPods),
    ] {
        let server = holding(read, true);
        let popup = read_order(&server, &object(), order)
            .await
            .expect_err("no popup");
        // The popup was opened before: the button is refused too.
        let button = send_order(&server, &object(), order, &RolloutFacts::default(), NOW)
            .await
            .expect_err("no order")
            .refused;
        for refused in [popup, button] {
            assert_eq!(refused.code, code, "{order:?}");
            assert_eq!(
                refused.params.get(param::NAME).map(String::as_str),
                Some("api")
            );
        }
        assert!(changes(&server).is_empty(), "{code:?}");
    }
}

#[tokio::test]
async fn a_rollout_that_moved_since_the_popup_is_not_promoted() {
    let facts = shown(&canary(), RolloutOrder::Promote).await;
    // Its step ended meanwhile, or another version came.
    let newer = with(canary(), "/status/currentPodHash", json!("newer"));
    for read in [&moving(2), &newer] {
        let server = holding(read, true);
        let refused = send_order(&server, &object(), RolloutOrder::Promote, &facts, NOW)
            .await
            .expect_err("a conflict");
        assert_eq!(refused.refused.code, Code::WriteConflict);
        assert!(changes(&server).is_empty());
    }
    // An abort is about the version, not about its step.
    let facts = shown(&canary(), RolloutOrder::Abort).await;
    let server = holding(&moving(2), true);
    let sent = send_order(&server, &object(), RolloutOrder::Abort, &facts, NOW).await;
    assert_eq!(sent, Ok(200));
    let refused = send_order(
        &holding(&newer, true),
        &object(),
        RolloutOrder::Abort,
        &facts,
        NOW,
    )
    .await
    .expect_err("another version");
    assert_eq!(refused.refused.code, Code::WriteConflict);
}

#[tokio::test]
async fn a_refused_change_is_said_and_not_sent_to_the_object() {
    let facts = shown(&canary(), RolloutOrder::Abort).await;
    let server = FakeApiServer::new();
    server.always(
        RouteMatch::get(PATH),
        FakeResponse::json(200, &canary().to_string()),
    );
    server.on(
        RouteMatch::new(Method::PATCH, STATUS),
        FakeResponse::kube_status(403, "Forbidden", "cannot patch rollouts/status"),
    );
    let refused = send_order(&server, &object(), RolloutOrder::Abort, &facts, NOW)
        .await
        .expect_err("refused");
    assert!(refused.on_status, "the right of rollouts/status");
    assert_eq!(
        (refused.refused.code, refused.refused.status),
        (Code::WriteForbidden, Some(403))
    );
    assert_eq!(changes(&server).len(), 1);
}

/// The manifest holds the pause, and an Application that heals itself holds the manifest.
#[tokio::test]
async fn a_pause_argo_cd_would_put_back_is_not_taken_away() {
    let mut rollout = held(canary());
    rollout["metadata"]["annotations"]["argocd.argoproj.io/tracking-id"] =
        json!("shop:argoproj.io/Rollout:shop/api");
    rollout["metadata"]["managedFields"] = json!([{"manager": "argocd-controller",
        "fieldsV1": {"f:spec": {"f:paused": {}}}}]);
    let application = |automated: Value| {
        json!({"items": [{
            "metadata": {"name": "shop", "namespace": "argocd"},
            "spec": {"syncPolicy": {"automated": automated}},
            "status": {"resources": [{"group": "argoproj.io", "kind": "Rollout",
                "namespace": "shop", "name": "api"}]},
        }]})
    };
    let ask = async |rollout: &Value, answer: FakeResponse| {
        let server = holding(rollout, true);
        server.always(RouteMatch::get(APPLICATIONS), answer);
        let read = read_order(&server, &object(), RolloutOrder::Promote).await;
        (read, server.requests_to(APPLICATIONS).len())
    };
    let heals = || {
        FakeResponse::json(
            200,
            &application(json!({"prune": true, "selfHeal": true})).to_string(),
        )
    };
    let (read, asked) = ask(&rollout, heals()).await;
    let refused = read.expect_err("undone");
    assert_eq!((refused.code, asked), (Code::WriteRolloutUndone, 1));
    assert_eq!(
        refused.params.get(param::APPLICATION).map(String::as_str),
        Some("shop")
    );
    // It does not heal itself, or nobody may read it: the promotion goes on.
    for answer in [
        FakeResponse::json(200, &application(json!({"prune": true})).to_string()),
        FakeResponse::kube_status(403, "Forbidden", "no"),
    ] {
        let (read, asked) = ask(&rollout, answer).await;
        assert!(read.is_ok() && asked == 1, "{read:?}");
    }
    // The manifest does not hold the pause: Argo CD leaves it, and is not asked.
    rollout["metadata"]["managedFields"] = json!([]);
    let (read, asked) = ask(&rollout, heals()).await;
    assert!(read.is_ok() && asked == 0, "{read:?}");
}

fn run(name: &str, phase: &str, minute: u32, owner: &str) -> Value {
    json!({
        "metadata": {"name": name, "labels": {"rollouts-pod-template-hash": "new",
                "rollout-type": "Step", "step-index": "3"},
            "ownerReferences": [{"kind": "Rollout", "uid": owner, "controller": true}]},
        "spec": {"metrics": [{"name": "rate", "provider": {"prometheus": {"query": "q"}}}]},
        "status": {"phase": phase, "startedAt": format!("2026-12-25T09:{minute:02}:00Z")},
    })
}

/// A server with the two lists of an open Rollout.
fn reading(runs: FakeResponse) -> FakeApiServer {
    let server = holding(&canary(), true);
    let set = |hash: &str, revision: &str, owner: &str| {
        json!({"metadata": {"name": format!("api-{hash}"),
                "labels": {"rollouts-pod-template-hash": hash},
                "annotations": {"rollout.argoproj.io/revision": revision},
                "ownerReferences": [{"kind": "Rollout", "uid": owner, "controller": true}]},
            "spec": {"template": {"spec": {"containers": [
                {"name": "api", "image": format!("api:{revision}")}]}}}})
    };
    server.always(
        RouteMatch::get(SETS),
        FakeResponse::json(
            200,
            &json!({"items": [
                set("new", "13", UID), set("old", "12", UID), set("old", "3", "another"),
            ]})
            .to_string(),
        ),
    );
    server.always(RouteMatch::get(RUNS), runs);
    server
}

#[tokio::test]
async fn an_open_rollout_reads_its_versions_and_the_analyses_of_the_new_one() {
    let runs = json!({"items": [
        run("api-new-1", "Successful", 10, UID),
        run("api-new-2", "Running", 20, UID),
        run("other-new-1", "Failed", 30, "another"),
    ]});
    let server = reading(FakeResponse::json(200, &runs.to_string()));
    let read = read_runs(&server, &object(), true).await.expect("read");
    let names: Vec<&str> = read.runs.iter().map(|run| run.name.as_str()).collect();
    assert_eq!(names, ["api-new-2", "api-new-1"], "the last one first");
    assert_eq!(read.runs[0].templates, ["rate"]);
    assert!(read.moves() && read.refused.is_none());
    assert_eq!(
        (read.revision("new"), read.revision("old")),
        (Some(13), Some(12))
    );
    let selector = |path: &str| {
        let sent = server.requests_to(path);
        assert_eq!(sent.len(), 1);
        sent[0].query_value("labelSelector")
    };
    assert_eq!(
        selector(SETS).as_deref(),
        Some("rollouts-pod-template-hash in (new,old)")
    );
    assert_eq!(
        selector(RUNS).as_deref(),
        Some("rollouts-pod-template-hash=new")
    );
}

#[tokio::test]
async fn analyses_that_cannot_be_read_do_not_hide_the_versions() {
    let server = reading(FakeResponse::kube_status(403, "Forbidden", "no"));
    let read = read_runs(&server, &object(), true).await.expect("read");
    assert_eq!(read.versions.len(), 2);
    let refused = read.refused.expect("refused");
    assert_eq!(refused.code, Code::ReadForbidden);
    let named = [param::KIND, param::NAME].map(|name| refused.params.get(name));
    assert_eq!(named, [Some(&"AnalysisRuns".to_string()), None]);
    // Not served by the cluster: nothing is asked.
    let server = reading(FakeResponse::json(200, "{}"));
    let read = read_runs(&server, &object(), false).await.expect("read");
    assert!(read.runs.is_empty() && read.refused.is_none());
    assert!(server.requests_to(RUNS).is_empty());
}
