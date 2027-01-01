//! What is read of a Rollout: a canary by a router and one by its Pods, a blue-green, the Pod
//! template of a Deployment, an abort, every wait; and nothing of what can hold a password.
//! The requests are in `tests/engine/argo_rollout.rs`.

use kd_api::argo_rollout::{RunMoment, RunPhase};
use serde_json::{Value, json};

use super::*;
use crate::decode_pod::decode_pod;
use crate::model::Interner;

const NEW: &str = "6d8f9c7b5";
const OLD: &str = "5f7c4d2a1";

/// A canary half-way: 20 % by nginx, in a pause without a duration at its step 5 of 8.
pub(super) fn canary() -> Value {
    json!({
        "apiVersion": "argoproj.io/v1alpha1",
        "kind": "Rollout",
        "metadata": {
            "name": "api", "namespace": "shop", "uid": "uid-api", "generation": 13,
            "annotations": {"rollout.argoproj.io/revision": "13"},
        },
        "spec": {
            "replicas": 10,
            "template": {"spec": {"containers": [
                {"name": "api", "image": "registry.example.com/api:2.15.0",
                    "env": [{"name": "TOKEN", "value": "s3cret"}]},
            ]}},
            "strategy": {"canary": {
                "canaryService": "api-canary", "stableService": "api",
                "trafficRouting": {"nginx": {"stableIngress": "api"}, "managedRoutes": []},
                "analysis": {"templates": [{"templateName": "error-budget"}],
                    "args": [{"name": "token", "value": "s3cret"}]},
                "steps": [
                    {"setWeight": 5},
                    {"pause": {"duration": "5m"}},
                    {"analysis": {"templates": [{"templateName": "success-rate"}],
                        "args": [{"name": "password", "value": "s3cret"}]}},
                    {"setWeight": 20},
                    {"pause": {}},
                    {"setWeight": 50},
                    {"analysis": {"templates": [
                        {"templateName": "success-rate"}, {"templateName": "latency"}]}},
                    {"pause": {"duration": 600}},
                ],
            }},
        },
        "status": {
            "observedGeneration": "13", "phase": "Paused", "message": "CanaryPauseStep",
            "currentPodHash": NEW, "stableRS": OLD, "currentStepIndex": 4,
            "controllerPause": true, "replicas": 10, "updatedReplicas": 2,
            "pauseConditions": [
                {"reason": "CanaryPauseStep", "startTime": "2026-12-25T09:30:00Z"}],
            "canary": {"weights": {"canary": {"weight": 20}, "stable": {"weight": 80}}},
        },
    })
}

fn blue_green() -> Value {
    json!({
        "metadata": {"name": "web", "namespace": "shop", "uid": "uid-web", "generation": 8},
        "spec": {
            "workloadRef": {"apiVersion": "apps/v1", "kind": "Deployment", "name": "web"},
            "strategy": {"blueGreen": {
                "activeService": "web", "previewService": "web-preview",
                "autoPromotionEnabled": false,
                "prePromotionAnalysis": {"templates": [{"templateName": "smoke"}]},
            }},
        },
        "status": {
            "observedGeneration": "8", "phase": "Paused", "message": "BlueGreenPause",
            "currentPodHash": NEW, "stableRS": OLD, "controllerPause": true,
            "blueGreen": {"activeSelector": OLD, "previewSelector": NEW},
            "pauseConditions": [
                {"reason": "BlueGreenPause", "startTime": "2026-12-25T09:30:00Z"}],
        },
    })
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

fn pod(name: &str, set: &str, hash: &str, ready: bool) -> Value {
    json!({
        "metadata": {
            "name": name, "namespace": "shop", "uid": "00000000-0000-4000-8000-000000000001",
            "creationTimestamp": "2026-12-25T09:00:00Z",
            "labels": {"rollouts-pod-template-hash": hash},
            "ownerReferences": [{"apiVersion": "apps/v1", "kind": "ReplicaSet", "name": set,
                "uid": "11111111-1111-4111-8111-111111111111", "controller": true}],
        },
        "spec": {"containers": [{"name": "api", "image": format!("registry.example.com/api:{hash}")}]},
        "status": {"phase": "Running", "conditions": [
            {"type": "Ready", "status": if ready { "True" } else { "False" }}]},
    })
}

fn state(pods: &[Value]) -> State {
    let mut state = State::default();
    let mut interner = Interner::new();
    for pod in pods {
        let pod = decode_pod(&pod.to_string(), &mut interner).expect("a Pod");
        state.pods.insert(pod.meta.key(Kind::Pod), pod);
    }
    state
}

fn read(rollout: &Value) -> RolloutDepth {
    let name = rollout.pointer("/metadata/name").and_then(Value::as_str);
    let key = ObjectKey::namespaced(
        Kind::Resource(ResourceId::of(GROUP, ROLLOUTS)),
        "shop",
        name.expect("a name"),
    );
    let state = state(&[
        pod("api-new-1", &format!("api-{NEW}"), NEW, true),
        pod("api-new-2", &format!("api-{NEW}"), NEW, false),
        pod("api-old-1", &format!("api-{OLD}"), OLD, true),
        // Another Rollout whose name begins the same, and one with the hash alone.
        pod("api-v2-1", &format!("api-v2-{NEW}"), NEW, true),
        pod("web-old-1", &format!("web-{OLD}"), OLD, true),
    ]);
    depth(rollout, &state, &key)
}

const START: UnixMillis = 1_798_191_000_000;

#[test]
fn a_canary_half_way_says_its_step_its_weight_and_its_pods() {
    let read = read(&canary());
    assert_eq!(
        (read.phase, read.step()),
        (RolloutPhase::Paused, Some((5, 8)))
    );
    assert_eq!(
        read.why,
        Some(Why::StepPause {
            step: 5,
            until: None
        })
    );
    assert_eq!(read.since, Some(START));
    assert_eq!((read.wanted, read.actual), (Some(20), Some(20)));
    assert!(read.in_progress && !read.by_pods && read.has_analyses);
    assert_eq!(read.router.as_deref(), Some("nginx"));
    assert_eq!((read.revision, &read.workload), (Some(13), &None));
    let Plan::Canary { steps, done, .. } = &read.plan else {
        panic!("{:?}", read.plan);
    };
    assert_eq!(*done, 4);
    let weights: Vec<u32> = steps.iter().map(|step| step.weight).collect();
    assert_eq!(weights, [5, 5, 5, 20, 20, 50, 50, 50]);
    assert_eq!(steps[1].kind, StepKind::Pause { seconds: Some(300) });
    assert_eq!(steps[4].kind, StepKind::Pause { seconds: None });
    assert_eq!(steps[7].kind, StepKind::Pause { seconds: Some(600) });
    assert_eq!(
        steps[6].kind,
        StepKind::Analysis {
            templates: vec!["success-rate".to_string(), "latency".to_string()]
        }
    );
    let [new, stable] = read.versions.as_slice() else {
        panic!("{:?}", read.versions);
    };
    assert_eq!((new.role, new.weight), (VersionRole::New, Some(20)));
    assert_eq!((new.pod_count, new.ready), (2, 1));
    assert_eq!(new.images, ["registry.example.com/api:2.15.0"]);
    assert_eq!(
        (stable.role, stable.weight),
        (VersionRole::Stable, Some(80))
    );
    assert_eq!((stable.pod_count, stable.ready), (1, 1));
    // The template asks for the new version: the older one is what its Pods say.
    assert_eq!(stable.images, [format!("registry.example.com/api:{OLD}")]);
    // Nothing typed leaves.
    let all = serde_json::to_string(&read).expect("JSON");
    assert!(!all.contains("s3cret"), "{all}");
}

#[test]
fn without_a_router_a_weight_is_the_share_of_the_pods() {
    let mut rollout = canary();
    rollout["spec"]["strategy"]["canary"]
        .as_object_mut()
        .expect("a canary")
        .remove("trafficRouting");
    rollout["status"]["updatedReplicas"] = json!(3);
    let read = read(&rollout);
    assert!(read.by_pods && read.router.is_none());
    // 3 Pods of 10, whatever the step asks for, and whatever an old status says.
    assert_eq!((read.wanted, read.actual), (Some(20), Some(30)));
    assert_eq!(read.versions[1].weight, Some(70));
}

/// A router that has said nothing: no weight is invented.
#[test]
fn a_weight_the_router_does_not_say_is_not_known() {
    let read = read(&with(canary(), "/status/canary", json!({})));
    assert_eq!((read.wanted, read.actual), (Some(20), None));
    assert!(read.versions.iter().all(|version| version.weight.is_none()));
}

#[test]
fn a_pause_that_ends_by_itself_says_when() {
    let mut rollout = with(canary(), "/status/currentStepIndex", json!(1));
    assert_eq!(
        read(&rollout).why,
        Some(Why::StepPause {
            step: 2,
            until: Some(START + 300_000)
        })
    );
    rollout["status"]["pauseConditions"][0]["reason"] = json!("InconclusiveAnalysisRun");
    assert_eq!(
        read(&rollout).why,
        Some(Why::Inconclusive { step: Some(2) })
    );
}

#[test]
fn an_abort_gives_the_traffic_back_and_says_who_asked() {
    let aborted = |message: &str| {
        let mut rollout = canary();
        rollout["status"] = json!({
            "observedGeneration": "13", "phase": "Degraded", "message": message,
            "abort": true, "abortedAt": "2026-12-25T09:30:00Z",
            "currentPodHash": NEW, "stableRS": OLD, "currentStepIndex": 0,
            "canary": {"weights": {"canary": {"weight": 0}, "stable": {"weight": 100}}},
        });
        read(&rollout)
    };
    let by_hand = aborted("RolloutAborted: Rollout aborted update to revision 13");
    assert_eq!(by_hand.why, Some(Why::Aborted { by_analysis: false }));
    assert_eq!(by_hand.phase.severity(), Severity::Failing);
    assert_eq!((by_hand.wanted, by_hand.actual), (Some(0), Some(0)));
    assert_eq!(
        (by_hand.versions[0].weight, by_hand.versions[1].weight),
        (Some(0), Some(100))
    );
    assert_eq!(by_hand.since, Some(START));
    let by_analysis = aborted(
        "RolloutAborted: Rollout aborted update to revision 13: Metric \"rate\" assessed Failed",
    );
    assert_eq!(by_analysis.why, Some(Why::Aborted { by_analysis: true }));
    assert!(
        by_analysis
            .message
            .is_some_and(|message| message.ends_with("assessed Failed"))
    );
}

#[test]
fn a_blue_green_has_an_active_and_a_preview_and_no_step() {
    let read = read(&blue_green());
    assert_eq!(read.plan, Plan::BlueGreen);
    assert_eq!((read.step(), read.wanted, read.actual), (None, None, None));
    assert_eq!(read.why, Some(Why::PreviewPause { until: None }));
    let roles: Vec<(VersionRole, Option<u32>)> = read
        .versions
        .iter()
        .map(|version| (version.role, version.weight))
        .collect();
    assert_eq!(
        roles,
        [
            (VersionRole::Preview, Some(0)),
            (VersionRole::Active, Some(100))
        ]
    );
    // Its template is in a Deployment, and the new version has no Pod: no image is invented.
    assert_eq!(
        read.workload,
        Some(("Deployment".to_string(), "web".to_string()))
    );
    assert!(read.versions[0].images.is_empty());
    assert_eq!(
        read.versions[1].images,
        [format!("registry.example.com/api:{OLD}")]
    );

    let alone = with(
        blue_green(),
        "/spec/strategy/blueGreen/autoPromotionSeconds",
        json!(60),
    );
    assert_eq!(
        self::read(&alone).why,
        Some(Why::PreviewPause {
            until: Some(START + 60_000)
        })
    );
}

#[test]
fn what_it_waits_for_when_it_moves() {
    let moving = |rollout: Value| {
        let mut rollout = with(rollout, "/status/phase", json!("Progressing"));
        let status = rollout["status"].as_object_mut().expect("a status");
        status.remove("pauseConditions");
        status.insert("controllerPause".to_string(), json!(false));
        rollout
    };
    let at = |index: u32| {
        read(&with(
            moving(canary()),
            "/status/currentStepIndex",
            json!(index),
        ))
    };
    assert_eq!(
        at(3).why,
        Some(Why::Pods {
            step: Some(4),
            ready: 1,
            pods: 2
        })
    );
    assert_eq!(at(2).why, Some(Why::Analysis { step: 3 }));
    let smoke = with(
        moving(blue_green()),
        "/status/blueGreen/prePromotionAnalysisRunStatus",
        json!({"name": "web-1", "status": "Running"}),
    );
    assert_eq!(read(&smoke).why, Some(Why::PrePromotion));
    // The controller has not read the last change: its phase is an old one.
    let unread = with(canary(), "/metadata/generation", json!(14));
    let read = read(&unread);
    assert_eq!(
        (read.phase, read.why),
        (RolloutPhase::Progressing, Some(Why::NotObserved))
    );
}

#[test]
fn why_it_is_degraded() {
    let degraded = |condition: Value| {
        let mut rollout = canary();
        rollout["status"] = json!({
            "observedGeneration": "13", "phase": "Degraded", "message": "no",
            "currentPodHash": NEW, "stableRS": OLD, "conditions": [condition],
        });
        read(&rollout).why
    };
    let at = "2026-12-25T09:30:00Z";
    assert_eq!(
        degraded(json!({"type": "Progressing", "status": "False",
            "reason": "ProgressDeadlineExceeded", "lastTransitionTime": at})),
        Some(Why::Deadline)
    );
    assert_eq!(
        degraded(json!({"type": "InvalidSpec", "status": "True", "lastTransitionTime": at})),
        Some(Why::InvalidSpec)
    );
    assert_eq!(
        degraded(json!({"type": "Available", "status": "True"})),
        Some(Why::Degraded)
    );
}

#[test]
fn a_rollout_that_is_done_or_at_its_first_version_has_one_version() {
    let done = with(
        with(canary(), "/status/stableRS", json!(NEW)),
        "/status",
        json!({
            "observedGeneration": "13", "phase": "Healthy", "currentPodHash": NEW,
            "stableRS": NEW, "currentStepIndex": 8,
        }),
    );
    let read_done = read(&done);
    assert!(!read_done.in_progress && read_done.why.is_none());
    // The router says the traffic, whatever the number of Pods is.
    assert_eq!((read_done.wanted, read_done.actual), (Some(100), Some(100)));
    let [only] = read_done.versions.as_slice() else {
        panic!("{:?}", read_done.versions);
    };
    assert_eq!((only.role, only.weight), (VersionRole::Stable, Some(100)));
    let first = with(done, "/status/stableRS", json!(""));
    assert!(!read(&first).in_progress, "there is nothing to go back to");
    assert_eq!(read(&json!({"metadata": {"name": "api"}})).versions, []);
}

/// Without a router a weight is a share of the Pods: nothing is the share of none.
#[test]
fn a_rollout_without_a_pod_has_no_weight() {
    let mut stable = canary();
    (stable["spec"]["strategy"]["canary"])
        .as_object_mut()
        .expect("a canary")
        .remove("trafficRouting");
    stable["status"] = json!({
        "observedGeneration": "13", "phase": "Healthy", "currentPodHash": NEW,
        "stableRS": NEW, "currentStepIndex": 8,
    });
    let with_pods = |pods: u32| {
        with(
            with(stable.clone(), "/status/replicas", json!(pods)),
            "/status/updatedReplicas",
            json!(pods),
        )
    };
    for none in [stable.clone(), with_pods(0)] {
        let read = read(&none);
        assert_eq!((read.wanted, read.actual), (Some(100), None));
        assert!(read.versions.iter().all(|version| version.weight.is_none()));
        assert_eq!(weight_cell(&none), Value::Null);
    }
    let some = with_pods(3);
    assert_eq!(read(&some).actual, Some(100));
    assert_eq!(weight_cell(&some), json!(100));
}

#[test]
fn the_cells_of_the_list_read_the_strategy_and_the_status_only() {
    let cells = |rollout: &Value| {
        let kept = json!({
            "spec": {"strategy": rollout["spec"]["strategy"]}, "status": rollout["status"],
        });
        (step_cell(&kept), weight_cell(&kept))
    };
    assert_eq!(cells(&canary()), (json!("5/8"), json!(20)));
    assert_eq!(cells(&blue_green()), (Value::Null, Value::Null));
    // The column says percent, whatever the whole is.
    let mut thousand = canary();
    thousand["spec"]["strategy"]["canary"]["trafficRouting"]["maxTrafficWeight"] = json!(1_000);
    thousand["status"]["canary"]["weights"]["canary"]["weight"] = json!(125);
    assert_eq!(cells(&thousand), (json!("5/8"), json!(12.5)));
    // The controller goes back to the first step, and the list does not know where it stopped.
    let mut aborted = canary();
    aborted["status"]["abort"] = json!(true);
    aborted["status"]["currentStepIndex"] = json!(0);
    assert_eq!(cells(&aborted), (Value::Null, json!(20)));
}

#[test]
fn the_durations_of_go_are_read() {
    for (written, read) in [
        (json!(90), Some(90)),
        (json!("90"), Some(90)),
        (json!("5m"), Some(300)),
        (json!("1h30m"), Some(5_400)),
        (json!("1.5m"), Some(90)),
        (json!("0"), None),
        (json!(""), None),
        (json!("later"), None),
        (json!("5 m"), None),
        (json!(-3), None),
        (json!("9999999999h"), None),
    ] {
        assert_eq!(seconds(&written), read, "{written}");
    }
}

#[test]
fn a_message_loses_the_secrets_of_its_addresses() {
    let said = |text: &str| super::said(Some(&json!(text)));
    assert_eq!(
        said("Get \"https://bot:s3cret@prom.example.com/api?token=s3cret\": refused").as_deref(),
        Some("Get \"https://prom.example.com/api?…\": refused")
    );
    assert_eq!(
        said("git https://git.example.com/a@b.git, then x://y").as_deref(),
        Some("git https://git.example.com/a@b.git, then x://y")
    );
    assert_eq!(
        said("https://bot:s3cr?t@host/x").as_deref(),
        Some("https://…"),
        "what is not an address is cut, never guessed"
    );
    assert_eq!(
        said("https://bot:witness@host/x refused Bearer kd-witness-token").as_deref(),
        Some("https://host/x refused Bearer [redacted]")
    );
    assert_eq!(said("  "), None);
}

pub(super) fn analysis() -> Value {
    json!({
        "metadata": {
            "name": "api-6d8f9c7b5-13-6", "creationTimestamp": "2026-12-25T09:29:00Z",
            "labels": {"rollouts-pod-template-hash": NEW, "rollout-type": "Step",
                "step-index": "6"},
            "ownerReferences": [{"kind": "Rollout", "name": "api", "uid": "uid-api",
                "controller": true}],
        },
        "spec": {
            "args": [{"name": "password", "value": "s3cret"}],
            "metrics": [
                {"name": "latency", "provider": {"web": {"url": "https://x?token=s3cret",
                    "headers": [{"key": "Authorization", "value": "s3cret"}]}}},
                {"name": "success-rate", "failureLimit": "2",
                    "provider": {"prometheus": {"query": "s3cret"}}},
                {"name": "later", "provider": {"plugin": {"acme/probe": {"key": "s3cret"}}}},
            ],
        },
        "status": {
            "phase": "Failed", "message": "Metric \"success-rate\" assessed Failed",
            "startedAt": "2026-12-25T09:30:00Z", "completedAt": "2026-12-25T09:35:00Z",
            "metricResults": [
                {"name": "latency", "phase": "Successful", "count": 1, "successful": 1,
                    "measurements": [{"phase": "Successful", "value": "s3cret"}]},
                {"name": "success-rate", "phase": "Failed", "count": 3, "failed": 3,
                    "measurements": [
                        {"phase": "Failed", "value": "s3cret", "metadata": {"q": "s3cret"}},
                        {"phase": "Error", "message": "dial tcp: refused"},
                        {"phase": "Failed", "value": "s3cret"}]},
            ],
        },
    })
}

#[test]
fn an_analysis_has_its_metrics_the_failed_ones_first_and_no_value() {
    let rollout = canary();
    let run = runs::analysis_run(&analysis(), &rollout, &Place::of(&rollout)).expect("a run");
    assert_eq!(run.templates, ["success-rate", "latency"]);
    assert_eq!(
        (run.moment, run.phase),
        (RunMoment::Step { step: 7 }, RunPhase::Failed)
    );
    assert_eq!(
        (run.started_at, run.ended_at),
        (Some(START), Some(START + 300_000))
    );
    let metrics: Vec<(&str, Option<&str>, RunPhase, u32, u32)> = run
        .metrics
        .iter()
        .map(|metric| {
            (
                metric.name.as_str(),
                metric.provider.as_deref(),
                metric.phase,
                metric.failed,
                metric.allowed,
            )
        })
        .collect();
    assert_eq!(
        metrics,
        [
            ("success-rate", Some("prometheus"), RunPhase::Failed, 3, 2),
            // It has not been measured.
            ("later", Some("acme/probe"), RunPhase::Pending, 0, 0),
            ("latency", Some("web"), RunPhase::Successful, 0, 0),
        ]
    );
    assert_eq!(
        run.metrics[0].measurements,
        [RunPhase::Failed, RunPhase::Error, RunPhase::Failed]
    );
    assert_eq!(run.metrics[0].message.as_deref(), Some("dial tcp: refused"));
    let all = serde_json::to_string(&run).expect("JSON");
    assert!(!all.contains("s3cret"), "{all}");
}

/// Argo Rollouts counts the measurements in error apart.
#[test]
fn the_measurements_in_error_are_counted_too() {
    let mut run = analysis();
    run["status"]["metricResults"] = json!([
        {"name": "success-rate", "phase": "Error", "error": 1, "consecutiveError": 1,
            "measurements": [{"phase": "Error", "message": "dial tcp: refused"}]},
        {"name": "latency", "phase": "Failed", "count": 1, "failed": 1,
            "measurements": [{"phase": "Failed"}]},
    ]);
    let rollout = canary();
    let run = runs::analysis_run(&run, &rollout, &Place::of(&rollout)).expect("a run");
    let counts = |name: &str| {
        let mut metrics = run.metrics.iter();
        let metric = metrics.find(|metric| metric.name == name).expect("it");
        (metric.count, metric.failed)
    };
    assert_eq!(counts("success-rate"), (1, 0));
    assert_eq!(counts("latency"), (1, 1));
}

#[test]
fn a_metric_that_only_watches_says_why_and_not_only_that_it_is_over_its_limit() {
    // Argo Rollouts writes its own count over the reason, for a dry run only.
    let mut run = analysis();
    run["status"]["metricResults"] = json!([
        {"name": "success-rate", "phase": "Error", "dryRun": true,
            "message": "Metric assessed Error due to consecutiveErrors (1) > consecutiveErrorLimit (0)",
            "measurements": [{"phase": "Error", "message": "dial tcp: refused"}]},
        {"name": "latency", "phase": "Failed", "dryRun": true,
            "message": "Metric assessed Failed due to failed (1) > failureLimit (0)",
            "measurements": [{"phase": "Error", "message": "dial tcp: refused"},
                {"phase": "Failed", "value": "s3cret"}]},
    ]);
    let rollout = canary();
    let run = runs::analysis_run(&run, &rollout, &Place::of(&rollout)).expect("a run");
    let said = |name: &str| {
        let mut metrics = run.metrics.iter();
        let metric = metrics.find(|metric| metric.name == name).expect("it");
        metric.message.as_deref()
    };
    assert_eq!(said("success-rate"), Some("dial tcp: refused"));
    // The last measurement gives no reason: the count is all there is to say.
    assert_eq!(
        said("latency"),
        Some("Metric assessed Failed due to failed (1) > failureLimit (0)")
    );
}

#[test]
fn the_annotations_it_reads_are_kept_when_an_object_is_read() {
    for name in [super::REVISION, super::WORKLOAD_GENERATION] {
        assert!(crate::model::meta::is_allowed_annotation(name), "{name}");
    }
}

#[test]
fn the_assistant_reads_no_value_of_an_analysis() {
    let mut run = analysis();
    assert_eq!(hide_analysis_values(&mut run), 6, "{run}");
    let mut rollout = canary();
    assert_eq!(hide_analysis_values(&mut rollout), 2);
    // The names stay, and the texts of the arguments of a container are not values.
    assert_eq!(
        run.pointer("/spec/args/0"),
        Some(&json!({"name": "password", "value": REDACTED}))
    );
    let mut container = json!({"containers": [{"args": ["--level", "info"]}]});
    assert_eq!(hide_analysis_values(&mut container), 0);
}
