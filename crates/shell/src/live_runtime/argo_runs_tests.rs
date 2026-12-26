//! A Rollout of Argo Rollouts, from its detail to the cluster, over the in-process fake
//! cluster: its analyses are read once when it has some and never when it has none, and an
//! order leaves in one `PATCH` of its `status` after the button of its popup. The argument of
//! an analysis is in no event and in no log line.

use std::sync::atomic::Ordering;

use http::Method;
use kd_api::argo_rollout::{
    RolloutFacts, RolloutOrder, RolloutPhase, RolloutRuns, RolloutRunsState, Why,
};
use kd_api::codes::param;
use kd_api::detail::DetailSummary;
use kd_api::protected::ProtectedAction;
use kd_api::{Code, Command, Event, EventMessage, Kind, ObjectKey, ResourceId, UnixMillis};
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use serde_json::{Value, json};

use super::protected_tests::{
    CAPTURING, CONTEXT, ask, capture_turn, captured_logs, is_protected_answer, next_matching,
    press, send, writes,
};
use super::tests::{Fixture, fake_server_with, serve, serve_events, start_live, wait_live};
use crate::live::LiveHost;

const PATH: &str = "/apis/argoproj.io/v1alpha1/namespaces/shop/rollouts/web";
const SETS: &str = "/apis/apps/v1/namespaces/shop/replicasets";
const RUNS: &str = "/apis/argoproj.io/v1alpha1/namespaces/shop/analysisruns";
const UID: &str = "0b7c1d4e-0000-4000-8000-0000000000b1";
const PASSWORD: &str = "witness-of-an-analysis-argument";

/// A canary paused at its second step, or one whose only version is in place.
fn rollout_json(paused: bool) -> Value {
    let steps = json!([
        {"analysis": {"templates": [{"templateName": "success-rate"}],
            "args": [{"name": "token", "value": PASSWORD}]}},
        {"pause": {}},
        {"setWeight": 50},
    ]);
    let mut rollout = json!({
        "apiVersion": "argoproj.io/v1alpha1", "kind": "Rollout",
        "metadata": {"name": "web", "namespace": "shop", "uid": UID, "generation": 4,
            "resourceVersion": "88", "creationTimestamp": "2026-12-01T08:00:00Z",
            "annotations": {"rollout.argoproj.io/revision": "3"}},
        "spec": {"replicas": 4, "selector": {"matchLabels": {"app": "web"}},
            "template": {"spec": {"containers": [{"name": "web", "image": "web:3"}]}},
            "strategy": {"canary": {}}},
        "status": {"phase": "Healthy", "currentPodHash": "bbb", "stableRS": "bbb",
            "observedGeneration": "4", "replicas": 4},
    });
    if paused {
        rollout["spec"]["strategy"]["canary"]["steps"] = steps;
        rollout["status"] = json!({
            "phase": "Paused", "message": "CanaryPauseStep",
            "currentPodHash": "bbb", "stableRS": "aaa", "currentStepIndex": 1,
            "observedGeneration": "4", "replicas": 4,
            "pauseConditions": [
                {"reason": "CanaryPauseStep", "startTime": "2026-12-22T10:00:00Z"}],
        });
    }
    rollout
}

fn cluster(rollout: &Value) -> FakeApiServer {
    let server = fake_server_with("jane", true, true);
    serve(&server, "/api/v1/pods", "PodList", "v1", &[]);
    serve_events(&server, &[]);
    let owner = json!([{"kind": "Rollout", "name": "web", "uid": UID, "controller": true}]);
    let set = |hash: &str, revision: &str| {
        json!({"metadata": {"name": format!("web-{hash}"), "namespace": "shop",
            "labels": {"rollouts-pod-template-hash": hash}, "ownerReferences": owner,
            "annotations": {"rollout.argoproj.io/revision": revision}},
            "spec": {"template": {"spec": {"containers": [{"image": "web"}]}}}})
    };
    let run = json!({"metadata": {"name": "web-bbb-3-0", "namespace": "shop",
        "creationTimestamp": "2026-12-22T09:55:00Z", "ownerReferences": owner,
        "labels": {"rollouts-pod-template-hash": "bbb", "step-index": "0",
            "rollout-type": "Step"}},
        "spec": {"args": [{"name": "token", "value": PASSWORD}],
            "metrics": [{"name": "success-rate", "provider": {"prometheus": {}}}]},
        "status": {"phase": "Successful", "metricResults": [
            {"name": "success-rate", "phase": "Successful", "count": 1, "successful": 1,
                "measurements": [{"phase": "Successful", "value": PASSWORD}]}]}});
    let list = |items: Value| {
        FakeResponse::json(200, &json!({"metadata": {}, "items": items}).to_string())
    };
    server.always(
        RouteMatch::get(PATH),
        FakeResponse::json(200, &rollout.to_string()),
    );
    server.always(
        RouteMatch::get(SETS),
        list(json!([set("aaa", "2"), set("bbb", "3")])),
    );
    server.always(RouteMatch::get(RUNS), list(json!([run])));
    server
}

fn connected(fixture: &Fixture, server: &FakeApiServer) -> LiveHost {
    let host = start_live(fixture.config(Some(CONTEXT)), server);
    let kinds = host.kinds();
    wait_live(&host, |status| {
        status.connection.identity.is_confirmed()
            && kinds
                .load()
                .get(ResourceId::of("argoproj.io", "rollouts"))
                .is_some()
    });
    host
}

fn web() -> ObjectKey {
    ObjectKey::namespaced(
        Kind::Resource(ResourceId::of("argoproj.io", "rollouts")),
        "shop",
        "web",
    )
}

/// Opens the detail of the Rollout, once it is read.
fn open(host: &LiveHost, seen: &mut Vec<EventMessage>) -> kd_api::argo_rollout::RolloutDepth {
    send(host, Command::OpenDetail { key: web() });
    let event = next_matching(host, seen, |event| {
        matches!(event, Event::DetailUpdated { detail }
            if detail.key == web() && detail.metadata.created_at != UnixMillis::default())
    });
    let Event::DetailUpdated { detail } = event else {
        panic!("{event:?}");
    };
    let DetailSummary::Resource(summary) = &detail.summary else {
        panic!("{:?}", detail.summary);
    };
    *summary.rollout.clone().expect("its depth")
}

fn runs(host: &LiveHost, seen: &mut Vec<EventMessage>) -> RolloutRuns {
    let event = next_matching(host, seen, |event| {
        matches!(event, Event::RolloutRunsUpdated { update }
            if matches!(update.state, RolloutRunsState::Read { .. }))
    });
    let Event::RolloutRunsUpdated { update } = event else {
        panic!("{event:?}");
    };
    assert_eq!(update.key, web());
    match update.state {
        RolloutRunsState::Read { runs } => *runs,
        RolloutRunsState::Reading => panic!("not read"),
    }
}

fn order(order: RolloutOrder) -> ProtectedAction {
    ProtectedAction::OrderRollout {
        object: web(),
        order,
    }
}

/// The popup of `wanted` once the Rollout is read: its number and what it says.
fn popup(
    host: &LiveHost,
    seen: &mut Vec<EventMessage>,
    wanted: RolloutOrder,
) -> (u64, RolloutFacts) {
    let first = ask(host, seen, &order(wanted));
    assert!(first.write.is_some_and(|facts| facts.rollout.is_none()));
    let Event::ConfirmationRequired { request } = next_matching(host, seen, is_protected_answer)
    else {
        panic!("no second popup: {:?}", seen.last());
    };
    let said = request
        .write
        .as_ref()
        .and_then(|facts| facts.rollout.clone());
    (request.request, *said.expect("what the order does"))
}

#[test]
fn the_analyses_are_read_once_and_an_order_is_one_change_of_the_status() {
    let _turn = capture_turn();
    let logs = captured_logs();
    let logged_before = logs.lock().map(|buffer| buffer.len()).unwrap_or_default();
    CAPTURING.store(true, Ordering::SeqCst);
    let server = cluster(&rollout_json(true));
    let status = format!("{PATH}/status");
    let patch = || RouteMatch::new(Method::PATCH, &status);
    server.on(patch(), FakeResponse::json(200, "{}"));
    server.on(patch(), FakeResponse::kube_status(403, "Forbidden", "no"));
    let fixture = Fixture::new();
    let host = connected(&fixture, &server);
    let mut seen = Vec::new();

    let depth = open(&host, &mut seen);
    assert_eq!(depth.phase, RolloutPhase::Paused);
    // Its number is an annotation, which the detail keeps.
    assert_eq!(depth.revision, Some(3));
    assert!(matches!(
        depth.why,
        Some(Why::StepPause {
            step: 2,
            until: None
        })
    ));
    let read = runs(&host, &mut seen);
    assert_eq!(
        (read.revision("aaa"), read.revision("bbb")),
        (Some(2), Some(3))
    );
    let [run] = read.runs.as_slice() else {
        panic!("{read:?}");
    };
    assert_eq!(run.templates, ["success-rate"]);
    for list in [SETS, RUNS] {
        assert_eq!(server.requests_to(list).len(), 1, "{list}: one read");
    }

    let (request, facts) = popup(&host, &mut seen, RolloutOrder::Promote);
    assert_eq!((facts.canary, facts.revision), (true, Some(3)));
    assert!(writes(&server).is_empty(), "nothing before the button");
    let applied = press(&host, &mut seen, request);
    assert!(matches!(applied, Event::WriteApplied { .. }), "{applied:?}");
    let sent = writes(&server);
    let [patched] = sent.as_slice() else {
        panic!("{sent:?}");
    };
    assert_eq!(
        (&patched.method, patched.path.as_str()),
        (&Method::PATCH, status.as_str())
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&patched.body).expect("a JSON patch"),
        json!({"metadata": {"resourceVersion": "88"}, "status": {"pauseConditions": null}})
    );

    // Refused: the right that lacks is the one of the status.
    let (request, _) = popup(&host, &mut seen, RolloutOrder::Abort);
    let refused = press(&host, &mut seen, request);
    let Event::WriteFailed { code, params, .. } = &refused else {
        panic!("{refused:?}");
    };
    assert_eq!(*code, Code::WriteForbidden);
    assert_eq!(
        params.get(param::COMMAND).map(String::as_str),
        Some(
            format!(
                "kubectl auth can-i patch rollouts.argoproj.io --namespace=shop \
                 --context={CONTEXT} --subresource=status"
            )
            .as_str()
        )
    );
    host.shutdown().expect("host stops");
    CAPTURING.store(false, Ordering::SeqCst);

    let events = serde_json::to_string(&seen).expect("the events as JSON");
    assert!(!events.contains(PASSWORD), "in an event");
    let logged = logs
        .lock()
        .map(|buffer| String::from_utf8_lossy(&buffer[logged_before..]).into_owned())
        .expect("the log lines");
    assert!(!logged.contains(PASSWORD), "in a log line");
}

#[test]
fn a_rollout_with_nothing_in_progress_asks_for_nothing_and_refuses_a_promotion() {
    let _turn = capture_turn();
    let server = cluster(&rollout_json(false));
    let fixture = Fixture::new();
    let host = connected(&fixture, &server);
    let mut seen = Vec::new();
    let depth = open(&host, &mut seen);
    assert!(!depth.in_progress);
    ask(&host, &mut seen, &order(RolloutOrder::Promote));
    let answer = next_matching(&host, &mut seen, is_protected_answer);
    assert!(
        matches!(
            &answer,
            Event::ActionUnavailable {
                code: Code::WriteRolloutIdle,
                ..
            }
        ),
        "{answer:?}"
    );
    host.shutdown().expect("host stops");
    assert!(writes(&server).is_empty());
    for list in [SETS, RUNS] {
        assert!(server.requests_to(list).is_empty(), "{list}: not asked");
    }
    assert!(
        !seen
            .iter()
            .any(|message| matches!(message.body, Event::RolloutRunsUpdated { .. }))
    );
}
