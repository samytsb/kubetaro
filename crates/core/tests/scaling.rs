//! Why a workload does not get the Pods it should, over `FakeApiServer`: what is asked, one
//! test for each step of the road that can block, the roads where nothing does, what cannot
//! be known, and what is never shown.

use std::time::Duration;

use http::Method;
use kd_api::freshness::Freshness;
use kd_api::resources::cert_manager::ChainRead;
use kd_api::resources::{KindCategory, KindList, ResourceId, ResourceKind};
use kd_api::scaling::{
    Amount, BlockGravity, BlockKind, DownNote, KedaPause, NewNodes, NodeCause, NodeScaler,
    NodeStep, Refusal, Scaling, Step, StepState, Verdict,
};
use kd_api::{Kind, ObjectKey, Scope, UnixMillis};
use kd_core::decode_pod::decode_pod;
use kd_core::kinds::engine_kind;
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use kd_core::model::{Interner, State};
use kd_core::reach::Refusals;
use kd_core::scaling::{ReadOutcome, ScalingFacts, explain, read, read_room, waiting_pod};
use serde_json::{Value, json};

/// 2026-12-26T10:00:00Z.
const TEN: &str = "2026-12-26T10:00:00Z";
const TEN_MS: UnixMillis = 1_798_279_200_000;
/// One minute later.
const NOW: UnixMillis = TEN_MS + 60_000;

const HPAS: &str = "/apis/autoscaling/v2/namespaces/shop/horizontalpodautoscalers";
const HPA: &str = "/apis/autoscaling/v2/namespaces/shop/horizontalpodautoscalers/web";
const WEB: &str = "/apis/apps/v1/namespaces/shop/deployments/web";
const EVENTS: &str = "/api/v1/namespaces/shop/events";
const STATUS: &str = "/api/v1/namespaces/kube-system/configmaps/cluster-autoscaler-status";
const SCALED: &str = "/apis/keda.sh/v1alpha1/namespaces/shop/scaledobjects";
const POOLS: &str = "/apis/karpenter.sh/v1/nodepools";
const CLAIMS: &str = "/apis/karpenter.sh/v1/nodeclaims";
const METRICS_API: &str = "/apis/apiregistration.k8s.io/v1/apiservices/v1beta1.metrics.k8s.io";

fn kind(group: &str, version: &str, plural: &str, name: &str, namespaced: bool) -> ResourceKind {
    ResourceKind {
        id: ResourceId::of(group, plural),
        kind: engine_kind(group, plural),
        name: name.to_string(),
        group: group.to_string(),
        version: version.to_string(),
        plural: plural.to_string(),
        namespaced,
        can_list: true,
        can_watch: true,
        category: KindCategory::Custom,
        dedicated_page: false,
    }
}

fn plain() -> KindList {
    KindList {
        kinds: vec![
            kind("apps", "v1", "deployments", "Deployment", true),
            kind("apps", "v1", "statefulsets", "StatefulSet", true),
            kind(
                "autoscaling",
                "v2",
                "horizontalpodautoscalers",
                "HorizontalPodAutoscaler",
                true,
            ),
        ],
        ..KindList::default()
    }
}

fn with(more: Vec<ResourceKind>) -> KindList {
    let mut kinds = plain();
    kinds.kinds.extend(more);
    kinds
}

fn with_keda() -> KindList {
    with(vec![
        kind("keda.sh", "v1alpha1", "scaledobjects", "ScaledObject", true),
        kind("keda.sh", "v1alpha1", "scaledjobs", "ScaledJob", true),
    ])
}

fn with_karpenter() -> KindList {
    with(vec![
        kind("karpenter.sh", "v1", "nodepools", "NodePool", false),
        kind("karpenter.sh", "v1", "nodeclaims", "NodeClaim", false),
    ])
}

fn ok(object: &Value) -> FakeResponse {
    let mut object = object.clone();
    if object.get("kind").is_none() {
        object["kind"] = json!("Object");
    }
    FakeResponse::json(200, &object.to_string())
}

fn list(items: &[Value]) -> FakeResponse {
    ok(&json!({"metadata": {}, "items": items}))
}

/// The first page of a list: the cluster holds more.
fn first_of(items: &[Value]) -> FakeResponse {
    ok(&json!({"metadata": {"continue": "more"}, "items": items}))
}

fn refused() -> FakeResponse {
    FakeResponse::kube_status(403, "Forbidden", "no")
}

/// The answers of the cluster; what is not there is a `404`. A later answer to the same path
/// replaces the one before.
fn server(routes: Vec<(&str, FakeResponse)>) -> FakeApiServer {
    let server = FakeApiServer::new();
    let mut kept: Vec<(&str, FakeResponse)> = Vec::new();
    for (path, response) in routes {
        kept.retain(|(known, _)| *known != path);
        kept.push((path, response));
    }
    for (path, response) in kept {
        server.always(RouteMatch::get(path), response);
    }
    server
}

fn key(group: &str, plural: &str, name: &str) -> ObjectKey {
    ObjectKey::namespaced(engine_kind(group, plural), "shop", name)
}

fn hpa_key() -> ObjectKey {
    key("autoscaling", "horizontalpodautoscalers", "web")
}

fn web_key() -> ObjectKey {
    key("apps", "deployments", "web")
}

/// `object` with `rest`, pointers and their values, over it.
fn over(mut object: Value, rest: &Value) -> Value {
    for (pointer, value) in rest.as_object().into_iter().flatten() {
        let (parent, field) = pointer.rsplit_once('/').expect("a pointer");
        let parent = object.pointer_mut(parent).expect("its parent");
        parent[field] = value.clone();
    }
    object
}

fn condition(kind: &str, status: &str, reason: &str, message: &str) -> Value {
    json!({"type": kind, "status": status, "reason": reason, "message": message,
        "lastTransitionTime": TEN})
}

/// An autoscaler of the Deployment `web` at 41 % of its CPU for a target of 70 %.
fn hpa(rest: &Value) -> Value {
    over(
        json!({
            "metadata": {"name": "web", "namespace": "shop", "uid": "hpa-1"},
            "spec": {
                "scaleTargetRef": {"apiVersion": "apps/v1", "kind": "Deployment", "name": "web"},
                "minReplicas": 2, "maxReplicas": 10,
                "metrics": [{"type": "Resource", "resource": {"name": "cpu",
                    "target": {"type": "Utilization", "averageUtilization": 70}}}],
            },
            "status": {
                "currentReplicas": 3, "desiredReplicas": 3, "lastScaleTime": TEN,
                "currentMetrics": [cpu_at(41)],
                "conditions": [
                    condition("AbleToScale", "True", "ReadyForNewScale", "ready"),
                    condition("ScalingActive", "True", "ValidMetricFound", "found"),
                    condition("ScalingLimited", "False", "DesiredWithinRange", "within"),
                ],
            },
        }),
        rest,
    )
}

fn cpu_at(percent: u32) -> Value {
    json!({"type": "Resource", "resource": {"name": "cpu",
        "current": {"averageUtilization": percent, "averageValue": "100m"}}})
}

/// The Deployment `web` with its 3 Pods.
fn web(rest: &Value) -> Value {
    over(
        json!({
            "metadata": {"name": "web", "namespace": "shop", "uid": "web-1"},
            "spec": {"replicas": 3},
            "status": {"replicas": 3, "readyReplicas": 3, "conditions": []},
        }),
        rest,
    )
}

/// The autoscaler and its Deployment.
fn both(hpa: &Value, web: &Value) -> Vec<(&'static str, FakeResponse)> {
    vec![
        (HPA, ok(hpa)),
        (HPAS, list(std::slice::from_ref(hpa))),
        (WEB, ok(web)),
    ]
}

/// A uid of its own for each name.
fn uid(name: &str) -> String {
    let own = name
        .bytes()
        .fold(7u64, |sum, byte| sum * 31 % 0xffff_ffff + u64::from(byte));
    format!("0b7c1d4e-5f60-4a1b-9c2d-{own:012x}")
}

/// A Pod of `web` as the app watches it.
fn pod(name: &str, rest: &Value) -> Value {
    over(
        json!({
            "metadata": {"name": name, "namespace": "shop", "uid": uid(name),
                "labels": {"pod-template-hash": "7d9f"},
                "ownerReferences": [{"apiVersion": "apps/v1", "kind": "ReplicaSet",
                    "name": "web-7d9f", "uid": uid("web-7d9f"), "controller": true}]},
            "spec": {"nodeName": "worker-1", "containers": [{"name": "app"}]},
            "status": {"phase": "Running",
                "conditions": [{"type": "Ready", "status": "True"}]},
        }),
        rest,
    )
}

const NO_CPU: &str = "0/4 nodes are available: 1 node(s) had untolerated taint {dedicated: \
                      gpu}, 3 Insufficient cpu. preemption: 0/4 nodes are available: 4 No \
                      preemption victims found for incoming pod.";

/// A Pod of `web` that finds no Node.
fn waits(name: &str, message: &str) -> Value {
    pod(
        name,
        &json!({
            "/spec/nodeName": null,
            "/status/phase": "Pending",
            "/status/conditions": [condition("PodScheduled", "False", "Unschedulable", message)],
        }),
    )
}

fn state_with(pods: &[Value], freshness: Freshness) -> State {
    let mut state = State::new();
    let mut interner = Interner::default();
    for pod in pods {
        state.upsert_pod(decode_pod(&pod.to_string(), &mut interner).expect("a Pod"));
    }
    let scope = Scope {
        kind: Kind::Pod,
        namespace: None,
    };
    state.set_freshness(scope, freshness);
    state
}

fn state(pods: &[Value]) -> State {
    state_with(pods, Freshness::Live)
}

fn three_pods() -> State {
    state(&["web-7d9f-a", "web-7d9f-b", "web-7d9f-c"].map(|name| pod(name, &json!({}))))
}

async fn in_time<T>(reading: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(20), reading)
        .await
        .expect("an answer in time")
}

async fn facts(server: &FakeApiServer, start: &ObjectKey, kinds: &KindList) -> ScalingFacts {
    match in_time(read(server, start, kinds, &Refusals::default())).await {
        ReadOutcome::Read(facts) => *facts,
        other => panic!("not read: {other:?}"),
    }
}

/// The two reads and what they come to, as the host does it.
async fn maybe(
    server: &FakeApiServer,
    start: &ObjectKey,
    kinds: &KindList,
    state: &State,
) -> Option<Scaling> {
    let facts = facts(server, start, kinds).await;
    let room = match waiting_pod(&facts, state) {
        Some(pod) => {
            Some(in_time(read_room(server, &pod.key, &pod.uid, kinds, &facts.refused)).await)
        }
        None => None,
    };
    explain(&facts, room.as_ref(), state, NOW)
}

async fn road_of(
    routes: Vec<(&str, FakeResponse)>,
    start: &ObjectKey,
    kinds: &KindList,
    state: &State,
) -> Scaling {
    maybe(&server(routes), start, kinds, state)
        .await
        .expect("a road")
}

/// The road from the autoscaler `hpa` of the Deployment `web`, whose Pods are all there.
async fn road(hpa: &Value) -> Scaling {
    road_of(
        both(hpa, &web(&json!({}))),
        &hpa_key(),
        &plain(),
        &three_pods(),
    )
    .await
}

fn cause(scaling: &Scaling) -> &BlockKind {
    &scaling.cause().expect("a cause").what
}

fn paths(server: &FakeApiServer) -> Vec<String> {
    server
        .requests()
        .iter()
        .map(|request| {
            assert_eq!(request.method, Method::GET, "it only reads");
            request.path.clone()
        })
        .collect()
}

// ---- nothing blocks ----

#[tokio::test]
async fn enough_pods_are_said_with_their_numbers() {
    let scaling = road(&hpa(&json!({}))).await;
    assert_eq!(scaling.verdict, Verdict::Enough);
    assert_eq!(scaling.blocks, []);
    assert!(
        scaling
            .road
            .iter()
            .all(|step| step.state == StepState::Passed)
    );
    let steps: Vec<Step> = scaling.road.iter().map(|step| step.step).collect();
    assert_eq!(
        steps,
        [
            Step::Target,
            Step::Metric,
            Step::Count,
            Step::Bounds,
            Step::Pace,
            Step::Create,
            Step::Room,
        ]
    );
    let metric = &scaling.autoscaler.expect("the autoscaler").metrics[0];
    assert_eq!(metric.now, Some(Amount::Percent(41)));
    assert_eq!(metric.target, Some(Amount::Percent(70)));
    // 3 Pods at 41 % of a target of 70 % is 1.76.
    assert_eq!(metric.wants, Some(2));
}

#[tokio::test]
async fn a_metric_just_over_its_target_is_tolerated() {
    let at = |percent: u32| hpa(&json!({"/status/currentMetrics": [cpu_at(percent)]}));
    assert_eq!(road(&at(70)).await.verdict, Verdict::Enough);
    // 10 % over is still within the tolerance.
    assert_eq!(road(&at(77)).await.verdict, Verdict::Tolerated);
    assert_eq!(road(&at(78)).await.verdict, Verdict::Unexplained);
    let own = hpa(&json!({
        "/status/currentMetrics": [cpu_at(72)],
        "/spec/behavior": {"scaleUp": {"tolerance": "0.01"}},
    }));
    assert_eq!(road(&own).await.verdict, Verdict::Unexplained);
}

#[tokio::test]
async fn pods_on_their_way_are_not_a_block_until_they_are_late() {
    let grows = |at: &str| {
        both(
            &hpa(&json!({"/status/desiredReplicas": 5, "/status/lastScaleTime": at})),
            &web(&json!({"/spec/replicas": 5})),
        )
    };
    let scaling = road_of(grows(TEN), &hpa_key(), &plain(), &three_pods()).await;
    assert_eq!(scaling.verdict, Verdict::Growing);
    assert_eq!(scaling.step(Step::Create), Some(StepState::Waits));
    let late = grows("2026-12-26T09:00:00Z");
    let scaling = road_of(late, &hpa_key(), &plain(), &three_pods()).await;
    assert_eq!(scaling.verdict, Verdict::Unexplained);
    assert_eq!(scaling.step(Step::Create), Some(StepState::Unknown));
}

#[tokio::test]
async fn a_workload_nothing_drives_and_that_lacks_nothing_has_no_road() {
    let routes = vec![(WEB, ok(&web(&json!({})))), (HPAS, list(&[]))];
    let server = server(routes);
    assert_eq!(
        maybe(&server, &web_key(), &plain(), &three_pods()).await,
        None
    );
    // The object and one list, no more.
    assert_eq!(paths(&server).len(), 2);
}

#[tokio::test]
async fn a_workload_one_drives_has_the_same_road_as_its_autoscaler() {
    let routes = both(&hpa(&json!({})), &web(&json!({})));
    let scaling = road_of(routes, &web_key(), &plain(), &three_pods()).await;
    assert_eq!(scaling.verdict, Verdict::Enough);
    assert_eq!(scaling.start, web_key());
    assert_eq!(scaling.autoscaler.expect("the autoscaler").key, hpa_key());
}

// ---- the target ----

/// While a team moves to Argo Rollouts, the Deployment and the Rollout have one name.
#[tokio::test]
async fn a_deployment_and_a_rollout_of_one_name_have_their_own_pods() {
    const ROLLOUT: &str = "/apis/argoproj.io/v1alpha1/namespaces/shop/rollouts/web";
    let object = web(&json!({}));
    let routes = vec![
        (WEB, ok(&object)),
        (ROLLOUT, ok(&object)),
        (HPAS, list(&[])),
    ];
    let server = server(routes);
    let rollouts = kind("argoproj.io", "v1alpha1", "rollouts", "Rollout", true);
    let kinds = with(vec![rollouts]);
    let deployment = facts(&server, &web_key(), &kinds).await;
    let rollout = facts(&server, &key("argoproj.io", "rollouts", "web"), &kinds).await;

    let of_deployment = state(&[waits("web-7d9f-a", NO_CPU)]);
    let of_rollout = state(&[over(
        waits("web-58c4-a", NO_CPU),
        &json!({
            "/metadata/labels": {"rollouts-pod-template-hash": "58c4"},
            "/metadata/ownerReferences/0/name": "web-58c4",
        }),
    )]);
    let waiting = |facts: &ScalingFacts, state: &State| {
        let found = waiting_pod(facts, state);
        found.map(|pod| pod.key.name)
    };
    assert_eq!(
        waiting(&deployment, &of_deployment).as_deref(),
        Some("web-7d9f-a")
    );
    assert_eq!(waiting(&deployment, &of_rollout), None);
    assert_eq!(
        waiting(&rollout, &of_rollout).as_deref(),
        Some("web-58c4-a")
    );
    assert_eq!(waiting(&rollout, &of_deployment), None);
}

#[tokio::test]
async fn an_absent_workload_is_the_cause() {
    let hpa = hpa(&json!({"/status/conditions": [
        condition("AbleToScale", "False", "FailedGetScale", "not found")]}));
    let routes = vec![(HPA, ok(&hpa)), (HPAS, list(&[]))];
    let scaling = road_of(routes, &hpa_key(), &plain(), &state(&[])).await;
    assert_eq!(cause(&scaling), &BlockKind::TargetMissing);
    assert_eq!(scaling.step(Step::Target), Some(StepState::Blocks));
    assert_eq!(scaling.step(Step::Metric), Some(StepState::NotReached));
}

#[tokio::test]
async fn a_workload_at_zero_turns_its_autoscaler_off() {
    let hpa = hpa(&json!({"/status/conditions": [
        condition("AbleToScale", "True", "SucceededGetScale", "ok"),
        condition("ScalingActive", "False", "ScalingDisabled", "scaling is disabled")],
        "/status/currentReplicas": 0, "/status/currentMetrics": null}));
    let web = web(&json!({"/spec/replicas": 0, "/status/replicas": 0}));
    let scaling = road_of(both(&hpa, &web), &hpa_key(), &plain(), &state(&[])).await;
    assert_eq!(cause(&scaling), &BlockKind::TurnedOff);
    assert_eq!(scaling.blocks[0].gravity, BlockGravity::Choice);
    // No Pod is missing, and none has a Node.
    assert_eq!(scaling.step(Step::Create), Some(StepState::Passed));
    assert_eq!(scaling.step(Step::Room), Some(StepState::NotReached));
}

#[tokio::test]
async fn two_autoscalers_of_one_workload_are_named() {
    let mut other = hpa(&json!({}));
    other["metadata"] = json!({"name": "web-old", "namespace": "shop", "uid": "hpa-2"});
    let said = hpa(&json!({"/status/conditions": [
        condition("AbleToScale", "True", "SucceededGetScale", "ok"),
        condition("ScalingActive", "False", "AmbiguousSelector",
            "pods by selector app=web are controlled by multiple HPAs")]}));
    let shared = BlockKind::SharedPods {
        others: vec!["web-old".to_string()],
    };
    for (own, certain) in [(said, true), (hpa(&json!({})), false)] {
        let routes = vec![
            (HPA, ok(&own)),
            (HPAS, list(&[own.clone(), other.clone()])),
            (WEB, ok(&web(&json!({})))),
        ];
        let scaling = road_of(routes, &hpa_key(), &plain(), &three_pods()).await;
        assert_eq!(cause(&scaling), &shared);
        assert_eq!(scaling.blocks[0].certain, certain);
    }
}

// ---- the metric ----

fn unread_metric(reason: &str, message: &str) -> Value {
    hpa(
        &json!({"/status/currentMetrics": [], "/status/conditions": [
        condition("AbleToScale", "True", "SucceededGetScale", "ok"),
        condition("ScalingActive", "False", reason, message)]}),
    )
}

#[tokio::test]
async fn an_absent_metrics_server_is_the_cause() {
    let hpa = unread_metric(
        "FailedGetResourceMetric",
        "the HPA was unable to compute the replica count: failed to get cpu utilization: \
         unable to get metrics for resource cpu: unable to fetch metrics from resource metrics \
         API: the server could not find the requested resource (get pods.metrics.k8s.io)",
    );
    let scaling = road(&hpa).await;
    let api = "v1beta1.metrics.k8s.io".to_string();
    assert_eq!(
        cause(&scaling),
        &BlockKind::MetricsApi { api, exists: false }
    );
    assert_eq!(scaling.step(Step::Metric), Some(StepState::Blocks));
    assert_eq!(scaling.step(Step::Bounds), Some(StepState::NotReached));
    // The Pods asked for before are there all the same.
    assert_eq!(scaling.step(Step::Create), Some(StepState::Passed));
}

#[tokio::test]
async fn a_metrics_server_that_does_not_answer_says_why() {
    let hpa = unread_metric("FailedGetResourceMetric", "unable to handle the request");
    let mut routes = both(&hpa, &web(&json!({})));
    routes.push((
        METRICS_API,
        ok(
            &json!({"metadata": {"name": "v1beta1.metrics.k8s.io"}, "status": {"conditions": [
            condition("Available", "False", "MissingEndpoints", "no endpoints")]}}),
        ),
    ));
    let scaling = road_of(routes, &hpa_key(), &plain(), &three_pods()).await;
    assert!(matches!(
        cause(&scaling),
        BlockKind::MetricsApi { exists: true, .. }
    ));
    let said = scaling.blocks[0].said.as_ref().expect("what the API says");
    assert_eq!(said.reason, "MissingEndpoints");
}

#[tokio::test]
async fn a_container_without_a_request_is_named() {
    let hpa = unread_metric(
        "FailedGetResourceMetric",
        "failed to get cpu utilization: missing request for cpu in container sidecar of Pod \
         web-7d9f-a",
    );
    let server = server(both(&hpa, &web(&json!({}))));
    let scaling = maybe(&server, &hpa_key(), &plain(), &three_pods())
        .await
        .expect("a road");
    assert_eq!(
        cause(&scaling),
        &BlockKind::RequestMissing {
            resource: "cpu".to_string(),
            container: "sidecar".to_string(),
            pod: Some("web-7d9f-a".to_string()),
        }
    );
    // The message says it all: the API of the metrics is not looked at.
    assert!(!paths(&server).iter().any(|path| path == METRICS_API));
}

#[tokio::test]
async fn an_external_metric_nobody_serves_is_the_cause() {
    let hpa = over(
        unread_metric("FailedGetExternalMetric", "no matches for external metrics"),
        &json!({"/spec/metrics": [{"type": "External", "external": {
            "metric": {"name": "queue_length"},
            "target": {"type": "AverageValue", "averageValue": "20"}}}]}),
    );
    let scaling = road(&hpa).await;
    let api = "v1beta1.external.metrics.k8s.io".to_string();
    assert_eq!(
        cause(&scaling),
        &BlockKind::MetricsApi { api, exists: false }
    );
}

#[tokio::test]
async fn one_metric_of_two_that_is_not_read_is_a_lead() {
    let hpa = hpa(&json!({
        "/spec/metrics": [
            {"type": "Resource", "resource": {"name": "cpu",
                "target": {"type": "Utilization", "averageUtilization": 70}}},
            {"type": "Pods", "pods": {"metric": {"name": "requests"},
                "target": {"type": "AverageValue", "averageValue": "100"}}},
        ],
        "/status/currentMetrics": [cpu_at(41), {"type": ""}],
    }));
    let scaling = road(&hpa).await;
    let metric = Some("requests".to_string());
    assert_eq!(cause(&scaling), &BlockKind::MetricUnread { metric });
    assert!(!scaling.blocks[0].certain);
    assert_eq!(scaling.step(Step::Bounds), Some(StepState::Passed));
}

// ---- the count, the bounds and the pace ----

#[tokio::test]
async fn an_autoscaler_nobody_answered_is_a_lead() {
    let hpa = hpa(&json!({"/status": {}}));
    let scaling = road(&hpa).await;
    assert_eq!(cause(&scaling), &BlockKind::NoAnswer);
    assert!(!scaling.blocks[0].certain);
    assert_eq!(scaling.step(Step::Metric), Some(StepState::Unknown));
}

#[tokio::test]
async fn the_maximum_says_how_many_pods_would_be_needed() {
    let hpa = hpa(&json!({
        "/spec/maxReplicas": 3,
        "/status/currentMetrics": [cpu_at(140)],
        "/status/conditions": [
            condition("AbleToScale", "True", "ReadyForNewScale", "ready"),
            condition("ScalingActive", "True", "ValidMetricFound", "found"),
            condition("ScalingLimited", "True", "TooManyReplicas", "more than the maximum")],
    }));
    let scaling = road(&hpa).await;
    assert_eq!(
        cause(&scaling),
        &BlockKind::AtMaximum {
            maximum: 3,
            wants: Some(6)
        }
    );
    assert_eq!(scaling.blocks[0].gravity, BlockGravity::Limit);
    assert_eq!(scaling.verdict, Verdict::Blocked);
    assert_eq!(scaling.step(Step::Count), Some(StepState::Passed));
    assert_eq!(scaling.step(Step::Pace), Some(StepState::Passed));
}

#[tokio::test]
async fn the_pace_holds_it_back_in_three_ways() {
    let high = |able: &str, limited: Value, behavior: Value| {
        hpa(&json!({
            "/status/currentMetrics": [cpu_at(140)],
            "/spec/behavior": behavior,
            "/status/conditions": [
                condition("AbleToScale", "True", able, "said"),
                condition("ScalingActive", "True", "ValidMetricFound", "found"), limited],
        }))
    };
    let free = || condition("ScalingLimited", "False", "DesiredWithinRange", "within");
    let slow = || {
        condition(
            "ScalingLimited",
            "True",
            "ScaleUpLimit",
            "the rate is limited",
        )
    };
    let policies = json!({"scaleUp": {"policies": [
        {"type": "Pods", "value": 1, "periodSeconds": 60}]}});
    let scaling = road(&high("ReadyForNewScale", slow(), policies)).await;
    assert_eq!(cause(&scaling), &BlockKind::HeldByPolicy);
    let up = scaling.autoscaler.expect("the autoscaler").up;
    assert_eq!(
        (up.policies[0].value, up.policies[0].period_seconds),
        (1, 60)
    );

    let window = json!({"scaleUp": {"stabilizationWindowSeconds": 120}});
    let scaling = road(&high("ScaleUpStabilized", free(), window)).await;
    assert_eq!(cause(&scaling), &BlockKind::HeldByWindow { seconds: 120 });

    let off = json!({"scaleUp": {"selectPolicy": "Disabled"}});
    let scaling = road(&high("ReadyForNewScale", slow(), off)).await;
    assert_eq!(cause(&scaling), &BlockKind::ScaleUpOff);
    assert_eq!(scaling.blocks.len(), 1);
}

#[tokio::test]
async fn why_it_does_not_go_down_is_a_note() {
    assert_eq!(road(&hpa(&json!({}))).await.down, None, "it is about to");
    let at = |rest: Value| {
        let low = over(hpa(&json!({"/status/currentMetrics": [cpu_at(30)]})), &rest);
        async move { road(&low).await.down }
    };
    assert_eq!(
        at(json!({"/spec/minReplicas": 3})).await,
        Some(DownNote::AtMinimum { minimum: 3 })
    );
    let stabilized = json!({"/status/conditions": [
        condition("AbleToScale", "True", "ScaleDownStabilized", "recent"),
        condition("ScalingActive", "True", "ValidMetricFound", "found")]});
    assert_eq!(
        at(stabilized).await,
        Some(DownNote::Window { seconds: 300 })
    );
    let off = json!({"/spec/behavior": {"scaleDown": {"selectPolicy": "Disabled"}}});
    assert_eq!(at(off).await, Some(DownNote::Off));
    // 3 Pods at 50 % of a target of 70 % is 2.14: rounded up, still 3.
    assert_eq!(
        at(json!({"/status/currentMetrics": [cpu_at(50)]})).await,
        Some(DownNote::Rounds)
    );
}

// ---- the Pods are asked for and not created ----

fn short(rest: &Value) -> Value {
    over(
        web(&json!({"/spec/replicas": 5, "/status/replicas": 3})),
        rest,
    )
}

const QUOTA: &str = "pods \"web-7d9f-x\" is forbidden: exceeded quota: compute, requested: \
                     requests.cpu=500m, used: requests.cpu=4, limited: requests.cpu=4";

#[tokio::test]
async fn a_quota_refuses_the_pods_of_a_workload_nothing_drives() {
    let web = short(&json!({"/status/conditions": [
        condition("ReplicaFailure", "True", "FailedCreate", QUOTA)]}));
    let routes = vec![(WEB, ok(&web)), (HPAS, list(&[]))];
    let scaling = road_of(routes, &web_key(), &plain(), &three_pods()).await;
    let BlockKind::CreationRefused {
        refusal: Refusal::Quota { quota, lines },
    } = cause(&scaling)
    else {
        panic!("not a quota: {:?}", scaling.blocks);
    };
    assert_eq!(quota, "compute");
    assert_eq!(lines[0].limited, "4");
    let steps: Vec<Step> = scaling.road.iter().map(|step| step.step).collect();
    assert_eq!(steps, [Step::Create, Step::Room]);
    // No Node was looked for: the Pod that is missing does not exist.
    assert_eq!(scaling.step(Step::Room), Some(StepState::NotReached));

    let none = over(
        web,
        &json!({"/status/replicas": 0, "/status/readyReplicas": 0}),
    );
    let routes = vec![(WEB, ok(&none)), (HPAS, list(&[]))];
    let scaling = road_of(routes, &web_key(), &plain(), &state(&[])).await;
    assert_eq!(scaling.step(Step::Create), Some(StepState::Blocks));
    assert_eq!(scaling.step(Step::Room), Some(StepState::NotReached));
}

#[tokio::test]
async fn a_paused_deployment_leaves_it_to_its_replica_set_to_say() {
    let web = short(&json!({"/spec/paused": true}));
    let set = json!({
        "metadata": {"name": "web-7d9f", "ownerReferences": [{"uid": "web-1"}]},
        "status": {"conditions": [condition("ReplicaFailure", "True", "FailedCreate", QUOTA)]},
    });
    let routes = vec![
        (WEB, ok(&web)),
        (HPAS, list(&[])),
        ("/apis/apps/v1/namespaces/shop/replicasets", list(&[set])),
    ];
    let scaling = road_of(routes, &web_key(), &plain(), &three_pods()).await;
    assert!(matches!(cause(&scaling), BlockKind::CreationRefused { .. }));
    // A paused Deployment still scales: it is said, and is no block.
    assert!(scaling.target.expect("the workload").paused);
}

/// A Deployment scales the ReplicaSets it has while it is paused, and makes none: without the
/// annotation of a first one, it never had a Pod. A Rollout can number its first version while it
/// is paused: it has a stable one only once a version started.
#[tokio::test]
async fn a_workload_created_in_pause_has_no_pod_before_it_is_resumed() {
    let sets = "/apis/apps/v1/namespaces/shop/replicasets";
    let rollouts = with(vec![kind(
        "argoproj.io",
        "v1alpha1",
        "rollouts",
        "Rollout",
        true,
    )]);
    let none = json!({"/spec/paused": true, "/status/replicas": 0, "/status/readyReplicas": 0});
    let other = json!({"metadata": {"name": "other", "ownerReferences": [{"uid": "o-1"}]}});
    let numbered = |name: &str| json!({"/metadata/annotations": {name: "1"}});
    for (start, path, created, started) in [
        (
            web_key(),
            WEB,
            json!({}),
            numbered("deployment.kubernetes.io/revision"),
        ),
        (
            key("argoproj.io", "rollouts", "web"),
            "/apis/argoproj.io/v1alpha1/namespaces/shop/rollouts/web",
            numbered("rollout.argoproj.io/revision"),
            json!({"/status/stableRS": "5d9c7b8f6"}),
        ),
    ] {
        let routes = |object: &Value| {
            let cut = first_of(std::slice::from_ref(&other));
            vec![(path, ok(object)), (HPAS, list(&[])), (sets, cut)]
        };
        let never = routes(&over(short(&none), &created));
        let scaling = road_of(never, &start, &rollouts, &state(&[])).await;
        assert_eq!(cause(&scaling), &BlockKind::PausedFromStart, "{path}");
        assert_eq!(scaling.verdict, Verdict::Blocked);
        assert_eq!(scaling.blocks[0].gravity, BlockGravity::Choice);
        assert!(scaling.blocks[0].certain);
        assert_eq!(scaling.step(Step::Create), Some(StepState::Blocks));
        assert_eq!(scaling.step(Step::Room), Some(StepState::NotReached));
        assert_eq!(cut_lists(&scaling), [], "what would tell it is known");

        // One that had a first version: its ReplicaSets say why it has no Pod.
        let started = over(short(&none), &started);
        let scaling = road_of(routes(&started), &start, &rollouts, &state(&[])).await;
        assert_eq!(scaling.blocks, [], "{path}");
        assert_eq!(cut_lists(&scaling), [("ReplicaSets", 1)], "{path}");
    }
}

/// The lists that were cut, and how much of them was read.
fn cut_lists(scaling: &Scaling) -> Vec<(&str, u32)> {
    (scaling.cut.iter())
        .map(|list| (list.kinds.as_str(), list.read))
        .collect()
}

/// The ReplicaSet that is refused can be in the part that was not read.
#[tokio::test]
async fn a_list_that_was_cut_does_not_say_that_nothing_blocks() {
    let web = short(&json!({"/spec/paused": true}));
    let routes = |autoscalers: FakeResponse, sets: FakeResponse| {
        vec![
            (WEB, ok(&web)),
            (HPAS, autoscalers),
            ("/apis/apps/v1/namespaces/shop/replicasets", sets),
        ]
    };
    let other = json!({"metadata": {"name": "other", "ownerReferences": [{"uid": "o-1"}]}});
    let cut = routes(list(&[]), first_of(std::slice::from_ref(&other)));
    let scaling = road_of(cut, &web_key(), &plain(), &three_pods()).await;
    assert_eq!(scaling.verdict, Verdict::NotKnown);
    assert_eq!(scaling.blocks, []);
    assert_eq!(cut_lists(&scaling), [("ReplicaSets", 1)]);
    // The whole list was read: nothing to follow.
    let server = server(routes(list(&[]), list(&[other])));
    assert_eq!(
        maybe(&server, &web_key(), &plain(), &three_pods()).await,
        None
    );
    // The autoscaler was found among the first ones: nothing misses.
    let full = json!({"/status/conditions": [
        condition("ReplicaFailure", "True", "FailedCreate", QUOTA)]});
    let found = vec![
        (WEB, ok(&short(&full))),
        (HPAS, first_of(&[hpa(&json!({}))])),
    ];
    let scaling = road_of(found, &web_key(), &plain(), &three_pods()).await;
    assert!(matches!(cause(&scaling), BlockKind::CreationRefused { .. }));
    assert_eq!(scaling.cut, []);
}

/// Why the Pods are not created is in the ReplicaSets, or in the Events of a StatefulSet: an
/// account that may not read them is told so.
#[tokio::test]
async fn a_workload_that_lacks_pods_says_that_what_would_tell_why_is_refused() {
    let sets = "/apis/apps/v1/namespaces/shop/replicasets";
    let paused = json!({"/spec/paused": true});
    let rollout = "/apis/argoproj.io/v1alpha1/namespaces/shop/rollouts/web";
    let kinds = with(vec![kind(
        "argoproj.io",
        "v1alpha1",
        "rollouts",
        "Rollout",
        true,
    )]);
    let database = database(&json!({"/status/replicas": 1}));
    for (start, path, object, of, resource) in [
        (web_key(), WEB, short(&paused), sets, "replicasets.apps"),
        (
            key("argoproj.io", "rollouts", "web"),
            rollout,
            short(&json!({})),
            sets,
            "replicasets.apps",
        ),
        (
            key("apps", "statefulsets", "db"),
            "/apis/apps/v1/namespaces/shop/statefulsets/db",
            database,
            EVENTS,
            "events",
        ),
    ] {
        let routes = |object: &Value| vec![(path, ok(object)), (HPAS, list(&[])), (of, refused())];
        let scaling = road_of(routes(&object), &start, &kinds, &state(&[])).await;
        assert_eq!(scaling.verdict, Verdict::NotKnown, "{path}");
        assert_eq!(scaling.blocks, [], "{path}");
        let [
            ChainRead::Forbidden {
                verb,
                resource: read,
            },
        ] = scaling.unread.as_slice()
        else {
            panic!("{path}: {:?}", scaling.unread);
        };
        assert_eq!((verb.as_str(), read.as_str()), ("list", resource));
        // None is missing: nothing to follow, whatever may be read.
        let whole = over(object, &json!({"/spec/replicas": 1, "/status/replicas": 1}));
        let server = server(routes(&whole));
        assert_eq!(maybe(&server, &start, &kinds, &state(&[])).await, None);
    }
}

fn database(rest: &Value) -> Value {
    over(
        json!({
            "metadata": {"name": "db", "namespace": "shop", "uid": "db-1"},
            "spec": {"replicas": 3},
            "status": {"replicas": 1, "readyReplicas": 0},
        }),
        rest,
    )
}

fn database_pod(name: &str, ready: bool) -> Value {
    pod(
        name,
        &json!({
            "/metadata/ownerReferences": [{"apiVersion": "apps/v1", "kind": "StatefulSet",
                "name": "db", "uid": uid("db"), "controller": true}],
            "/status/conditions": [
                {"type": "Ready", "status": if ready { "True" } else { "False" }}],
        }),
    )
}

#[tokio::test]
async fn a_stateful_set_waits_for_its_first_pod_that_is_not_ready() {
    let start = key("apps", "statefulsets", "db");
    let path = "/apis/apps/v1/namespaces/shop/statefulsets/db";
    let pods = state(&[database_pod("db-10", false), database_pod("db-2", false)]);
    let routes = |object: Value| vec![(path, ok(&object)), (HPAS, list(&[])), (EVENTS, list(&[]))];
    let scaling = road_of(routes(database(&json!({}))), &start, &plain(), &pods).await;
    let pod = ObjectKey::namespaced(Kind::Pod, "shop", "db-2");
    assert_eq!(cause(&scaling), &BlockKind::WaitsForPod { pod });
    // One that creates them all at once does not wait.
    let parallel = database(&json!({"/spec/podManagementPolicy": "Parallel"}));
    let server = server(routes(parallel));
    assert_eq!(maybe(&server, &start, &plain(), &pods).await, None);
}

#[tokio::test]
async fn a_stateful_set_says_a_refusal_in_an_event_alone() {
    let start = key("apps", "statefulsets", "db");
    let event = |reason: &str, at: &str| {
        json!({"reason": reason, "type": "Warning", "lastTimestamp": at,
            "message": format!("create Pod db-1 in StatefulSet db failed error: {QUOTA}")})
    };
    let failed = event("FailedCreate", TEN);
    let earlier = event("SuccessfulCreate", "2026-12-26T09:00:00Z");
    let routes = vec![
        (
            "/apis/apps/v1/namespaces/shop/statefulsets/db",
            ok(&database(&json!({}))),
        ),
        (HPAS, list(&[])),
        (EVENTS, list(&[earlier, failed])),
    ];
    let scaling = road_of(routes, &start, &plain(), &state(&[])).await;
    assert!(matches!(cause(&scaling), BlockKind::CreationRefused { .. }));
    assert_eq!(
        scaling.blocks[0].said.as_ref().expect("the Event").source,
        "Event"
    );
}

/// The Events of the workload and those of the Pod that waits are two lists of one name.
#[tokio::test]
async fn two_lists_cut_at_the_same_place_have_one_line() {
    let waiting = over(
        waits("db-0", NO_CPU),
        &json!({"/metadata/ownerReferences": [{"apiVersion": "apps/v1", "kind": "StatefulSet",
            "name": "db", "uid": uid("db"), "controller": true}]}),
    );
    let routes = vec![
        (
            "/apis/apps/v1/namespaces/shop/statefulsets/db",
            ok(&database(&json!({}))),
        ),
        (HPAS, list(&[])),
        (EVENTS, first_of(&[json!({"reason": "Pulled"})])),
    ];
    let start = key("apps", "statefulsets", "db");
    let scaling = road_of(routes, &start, &plain(), &state(&[waiting])).await;
    assert_eq!(cut_lists(&scaling), [("Events", 1)]);
}

// ---- no room on the Nodes ----

fn event(source: &str, reason: &str, message: &str) -> Value {
    json!({"reason": reason, "message": message, "lastTimestamp": TEN,
        "source": {"component": source}})
}

/// The road from the Deployment, which nothing drives, with one Pod that waits.
async fn no_room(kinds: &KindList, more: Vec<(&'static str, FakeResponse)>) -> Scaling {
    let mut routes = vec![(WEB, ok(&web(&json!({})))), (HPAS, list(&[]))];
    routes.extend(more);
    let pods = state(&[pod("web-7d9f-a", &json!({})), waits("web-7d9f-b", NO_CPU)]);
    let scaling = road_of(routes, &web_key(), kinds, &pods).await;
    assert_eq!(cause(&scaling), &BlockKind::NoRoom { pods: 1 });
    scaling
}

fn answer(scaling: &Scaling) -> &NewNodes {
    &scaling.room.as_ref().expect("the room").new_nodes
}

#[tokio::test]
async fn the_nodes_are_counted_by_cause_and_an_unseen_autoscaler_is_said_as_such() {
    let scaling = no_room(&plain(), vec![(EVENTS, list(&[]))]).await;
    let room = scaling.room.as_ref().expect("the room");
    assert_eq!((room.nodes, room.count), (Some(4), 1));
    let reasons: Vec<_> = room
        .reasons
        .iter()
        .map(|reason| (reason.count, reason.why, reason.detail.as_deref()))
        .collect();
    assert_eq!(
        reasons,
        [
            (Some(3), NodeCause::Cpu, None),
            (Some(1), NodeCause::Taint, Some("dedicated=gpu")),
        ]
    );
    assert_eq!(room.new_nodes, NewNodes::NotSeen);
    assert_eq!(scaling.step(Step::Room), Some(StepState::Blocks));
}

#[tokio::test]
async fn a_pod_that_waits_for_room_has_its_own_road() {
    let start = ObjectKey::namespaced(Kind::Pod, "shop", "web-7d9f-b");
    let pods = state(&[pod("web-7d9f-a", &json!({})), waits("web-7d9f-b", NO_CPU)]);
    let server = server(vec![(EVENTS, list(&[]))]);
    let scaling = maybe(&server, &start, &plain(), &pods)
        .await
        .expect("a road");
    assert_eq!(cause(&scaling), &BlockKind::NoRoom { pods: 1 });
    assert_eq!(scaling.road.len(), 1);
    // Its Events and the status of the cluster-autoscaler: the Pod itself is watched.
    assert_eq!(paths(&server).len(), 2);
    let other = ObjectKey::namespaced(Kind::Pod, "shop", "web-7d9f-a");
    assert_eq!(maybe(&server, &other, &plain(), &pods).await, None);
}

#[tokio::test]
async fn the_cluster_autoscaler_says_whether_it_adds_a_node() {
    let events = |reason: &str, message: &str| {
        vec![(
            EVENTS,
            list(&[event("cluster-autoscaler", reason, message)]),
        )]
    };
    let by = NodeScaler::ClusterAutoscaler;
    let adds = events(
        "TriggeredScaleUp",
        "pod triggered scale-up: [{workers-a 3->4 (max: 5)}]",
    );
    let scaling = no_room(&plain(), adds).await;
    let name = Some("workers-a".to_string());
    assert_eq!(answer(&scaling), &NewNodes::Coming { by, name });
    assert_eq!(scaling.step(Step::Room), Some(StepState::Waits));

    let full = events(
        "NotTriggerScaleUp",
        "pod didn't trigger scale-up: 2 max node group size reached",
    );
    assert_eq!(
        answer(&no_room(&plain(), full).await),
        &NewNodes::Full { by }
    );

    let other = events(
        "NotTriggerScaleUp",
        "pod didn't trigger scale-up: 1 max node group size reached, 1 node(s) had untolerated \
         taint {dedicated: gpu}",
    );
    let scaling = no_room(&plain(), other).await;
    let NewNodes::Refused { reasons, .. } = answer(&scaling) else {
        panic!("not refused: {:?}", answer(&scaling));
    };
    assert_eq!(reasons.len(), 2);

    let status = ok(
        &json!({"kind": "ConfigMap", "data": {"status": "autoscalerStatus: Running\nnodeGroups:\n- \
        name: workers-a\n  health:\n    cloudProviderTarget: 3\n    maxSize: 3\n"}}),
    );
    let scaling = no_room(&plain(), vec![(EVENTS, list(&[])), (STATUS, status)]).await;
    assert_eq!(answer(&scaling), &NewNodes::Silent { by });
    assert!(scaling.room.expect("the room").groups[0].full);
}

#[tokio::test]
async fn karpenter_says_its_limits_and_the_claim_that_is_stuck() {
    let by = NodeScaler::Karpenter;
    let pool = |used: &str| {
        list(&[
            json!({"metadata": {"name": "default"}, "spec": {"limits": {"cpu": "100"}},
            "status": {"resources": {"cpu": used}}}),
        ])
    };
    let full = vec![
        (EVENTS, list(&[])),
        (POOLS, pool("100")),
        (CLAIMS, list(&[])),
    ];
    let scaling = no_room(&with_karpenter(), full).await;
    assert_eq!(answer(&scaling), &NewNodes::Full { by });

    let nominated = event(
        "karpenter",
        "Nominated",
        "Pod should schedule on: nodeclaim/default-x2k4p",
    );
    let claim = |created: &str| {
        list(&[
            json!({"metadata": {"name": "default-x2k4p", "creationTimestamp": created},
            "status": {"conditions": [condition("Launched", "True", "Launched", ""),
                condition("Registered", "Unknown", "NodeNotFound", "Node not registered")]}}),
        ])
    };
    let routes = |created: &str| {
        vec![
            (EVENTS, list(std::slice::from_ref(&nominated))),
            (POOLS, pool("20")),
            (CLAIMS, claim(created)),
        ]
    };
    let scaling = no_room(&with_karpenter(), routes(TEN)).await;
    assert!(matches!(answer(&scaling), NewNodes::Coming { .. }));
    let scaling = no_room(&with_karpenter(), routes("2026-12-26T09:50:00Z")).await;
    let NewNodes::Stuck {
        claim, step, said, ..
    } = answer(&scaling)
    else {
        panic!("not stuck: {:?}", answer(&scaling));
    };
    assert_eq!(claim.as_ref().expect("the claim").name, "default-x2k4p");
    assert_eq!(*step, NodeStep::Register);
    assert_eq!(said.as_ref().expect("its condition").reason, "NodeNotFound");
}

#[tokio::test]
async fn what_adds_nodes_is_not_judged_on_the_first_part_of_a_list() {
    let full = json!({"metadata": {"name": "default"}, "spec": {"limits": {"cpu": "100"}},
        "status": {"resources": {"cpu": "100"}}});
    let pools = vec![
        (EVENTS, list(&[])),
        (POOLS, first_of(&[full])),
        (CLAIMS, list(&[])),
    ];
    let scaling = no_room(&with_karpenter(), pools).await;
    assert_eq!(answer(&scaling), &NewNodes::Unread);
    assert_eq!(cut_lists(&scaling), [("NodePools", 1)]);

    // The claim Karpenter names matters, and no other one.
    let claim = |name: &str| {
        vec![
            (
                EVENTS,
                list(&[event("karpenter", "Nominated", "nodeclaim/default-x2k4p")]),
            ),
            (POOLS, list(&[])),
            (CLAIMS, first_of(&[json!({"metadata": {"name": name}})])),
        ]
    };
    let scaling = no_room(&with_karpenter(), claim("other")).await;
    assert_eq!(cut_lists(&scaling), [("NodeClaims", 1)]);
    let scaling = no_room(&with_karpenter(), claim("default-x2k4p")).await;
    assert_eq!(scaling.cut, []);

    let status = ok(&json!({"kind": "ConfigMap", "data": {"status": "nodeGroups: []\n"}}));
    for more in [vec![], vec![(STATUS, status)]] {
        let other = event("default-scheduler", "FailedScheduling", NO_CPU);
        let mut routes = vec![(EVENTS, first_of(&[other]))];
        routes.extend(more);
        let scaling = no_room(&plain(), routes).await;
        assert_eq!(answer(&scaling), &NewNodes::Unread);
        assert_eq!(cut_lists(&scaling), [("Events", 1)]);
    }
}

#[tokio::test]
async fn an_autoscaler_of_the_nodes_that_cannot_be_read_is_not_absent() {
    let routes = vec![(EVENTS, refused()), (STATUS, refused())];
    let scaling = no_room(&plain(), routes).await;
    assert_eq!(answer(&scaling), &NewNodes::Unread);
    let refused: Vec<&str> = scaling
        .unread
        .iter()
        .map(|read| match read {
            ChainRead::Forbidden { resource, .. } => resource.as_str(),
            other => panic!("not refused: {other:?}"),
        })
        .collect();
    assert_eq!(refused, ["events", "configmaps"]);
}

#[tokio::test]
async fn pods_without_room_come_before_the_maximum() {
    let hpa = hpa(&json!({
        "/spec/maxReplicas": 3, "/status/currentMetrics": [cpu_at(140)],
        "/status/conditions": [
            condition("AbleToScale", "True", "ReadyForNewScale", "ready"),
            condition("ScalingActive", "True", "ValidMetricFound", "found"),
            condition("ScalingLimited", "True", "TooManyReplicas", "more")],
    }));
    let pods = state(&[pod("web-7d9f-a", &json!({})), waits("web-7d9f-b", NO_CPU)]);
    let scaling = road_of(both(&hpa, &web(&json!({}))), &hpa_key(), &plain(), &pods).await;
    let blocks: Vec<Step> = scaling.blocks.iter().map(|block| block.step).collect();
    assert_eq!(blocks, [Step::Room, Step::Bounds]);
}

// ---- KEDA ----

const RABBIT: &str = "amqp://shop:hunter2-hunter2@rabbit.shop:5672/vhost";

fn scaled(rest: &Value) -> Value {
    over(
        json!({
            "metadata": {"name": "web", "namespace": "shop", "uid": "so-1", "annotations": {}},
            "spec": {"scaleTargetRef": {"name": "web"}, "minReplicaCount": 0,
                "maxReplicaCount": 20, "triggers": [
                    {"type": "cron", "metadata": {"timezone": "Europe/Paris"}},
                    {"type": "rabbitmq", "name": "orders",
                        "metadata": {"host": RABBIT, "queueName": "orders-to-ship"},
                        "authenticationRef": {"name": "rabbit"}}]},
            "status": {"hpaName": "keda-hpa-web", "conditions": [
                condition("Ready", "True", "ScaledObjectReady", "ready"),
                condition("Active", "True", "ScalerActive", "active")]},
        }),
        rest,
    )
}

/// The autoscaler KEDA keeps for its ScaledObject.
fn keda_hpa(rest: &Value) -> Value {
    over(
        hpa(&json!({
            "/metadata/name": "keda-hpa-web",
            "/metadata/ownerReferences": [{"apiVersion": "keda.sh/v1alpha1",
                "kind": "ScaledObject", "name": "web", "uid": "so-1", "controller": true}],
            "/spec/metrics": [{"type": "External", "external": {
                "metric": {"name": "s1-rabbitmq-orders-to-ship"},
                "target": {"type": "AverageValue", "averageValue": "20"}}}],
            "/status/currentMetrics": [{"type": "External", "external": {
                "metric": {"name": "s1-rabbitmq-orders-to-ship"},
                "current": {"averageValue": "10"}}}],
        })),
        rest,
    )
}

const SCALED_WEB: &str = "/apis/keda.sh/v1alpha1/namespaces/shop/scaledobjects/web";
const KEDA_HPA: &str = "/apis/autoscaling/v2/namespaces/shop/horizontalpodautoscalers/keda-hpa-web";

async fn keda_road(object: &Value, hpa: Option<&Value>, web: &Value) -> Scaling {
    let mut routes = vec![
        (SCALED_WEB, ok(object)),
        (SCALED, list(std::slice::from_ref(object))),
        (WEB, ok(web)),
        (EVENTS, list(&[keda_event()])),
    ];
    if let Some(hpa) = hpa {
        routes.push((KEDA_HPA, ok(hpa)));
    }
    let start = key("keda.sh", "scaledobjects", "web");
    road_of(routes, &start, &with_keda(), &three_pods()).await
}

fn keda_event() -> Value {
    json!({"reason": "KEDAScalerFailed", "type": "Warning", "lastTimestamp": TEN,
        "message": format!("error inspecting rabbitMQ: dial {RABBIT}: no such host")})
}

#[tokio::test]
async fn a_scaled_object_that_works_names_its_metric_by_its_trigger() {
    let scaling = keda_road(
        &scaled(&json!({})),
        Some(&keda_hpa(&json!({}))),
        &web(&json!({})),
    )
    .await;
    assert_eq!(scaling.verdict, Verdict::Enough);
    assert_eq!(scaling.road[0].step, Step::Keda);
    let metric = &scaling.autoscaler.as_ref().expect("the autoscaler").metrics[0];
    assert_eq!(metric.name, "orders");
    assert_eq!(metric.ratio_permille, Some(500));
    let keda = scaling.keda.expect("KEDA");
    assert_eq!(keda.triggers[1].authentication.as_deref(), Some("rabbit"));
}

#[tokio::test]
async fn a_trigger_that_fails_is_named_and_its_metadata_is_never_shown() {
    let failing = scaled(&json!({"/status/health": {
        "s1-rabbitmq-orders-to-ship": {"numberOfFailures": 7, "status": "Failing"}},
        "/status/conditions": [
            condition("Ready", "False", "TriggerError", &format!("cannot reach {RABBIT}")),
            condition("Active", "Unknown", "UnknownState", "")]}));
    let hpa = keda_hpa(
        &json!({"/status/currentMetrics": [], "/status/conditions": [
        condition("AbleToScale", "True", "SucceededGetScale", "ok"),
        condition("ScalingActive", "False", "FailedGetExternalMetric",
            &format!("unable to get orders-to-ship: {RABBIT}"))]}),
    );
    let scaling = keda_road(&failing, Some(&hpa), &web(&json!({}))).await;
    assert_eq!(
        cause(&scaling),
        &BlockKind::TriggersFail { indexes: vec![1] }
    );
    assert_eq!(scaling.blocks.len(), 1, "the metric fails because of it");
    assert_eq!(
        scaling.keda.as_ref().expect("KEDA").triggers[1].failures,
        Some(7)
    );
    let said = scaling.blocks[0].said.as_ref().expect("its message");
    assert!(said.message.contains("no such host"), "{said:?}");
    let all = serde_json::to_string(&scaling).expect("JSON") + &format!("{scaling:?}");
    for secret in ["hunter2", "amqp://", "orders-to-ship", "Europe/Paris"] {
        assert!(!all.contains(secret), "{secret} is shown: {all}");
    }
}

/// KEDA counts the failures of a trigger only when the ScaledObject has a `fallback`; without
/// one, only its condition speaks, of all the triggers at once.
#[tokio::test]
async fn a_trigger_that_is_alone_is_the_one_that_fails() {
    let hpa = keda_hpa(
        &json!({"/status/currentMetrics": [], "/status/conditions": [
        condition("AbleToScale", "True", "SucceededGetScale", "ok"),
        condition("ScalingActive", "False", "FailedGetExternalMetric", "unable to get it")]}),
    );
    let conditions = json!([
        condition(
            "Ready",
            "False",
            "TriggerError",
            "Triggers defined in ScaledObject are not working correctly"
        ),
        condition("Active", "False", "ScalerNotActive", "")
    ]);
    let alone = scaled(&json!({"/status/conditions": conditions,
        "/spec/triggers": [{"type": "rabbitmq", "metadata": {}}]}));
    let scaling = keda_road(&alone, Some(&hpa), &web(&json!({}))).await;
    assert_eq!(
        cause(&scaling),
        &BlockKind::TriggersFail { indexes: vec![0] }
    );
    assert!(scaling.blocks[0].certain);
    assert_eq!(scaling.blocks.len(), 1, "the metric fails because of it");
    for step in [Step::Metric, Step::Count, Step::Bounds, Step::Pace] {
        assert_eq!(scaling.step(step), Some(StepState::NotReached), "{step:?}");
    }
    let keda = scaling.keda.as_ref().expect("KEDA");
    assert_eq!(keda.triggers[0].failures, None, "nobody counted them");

    // One of several: nothing says which.
    let several = scaled(&json!({"/status/conditions": conditions}));
    let scaling = keda_road(&several, Some(&hpa), &web(&json!({}))).await;
    assert_eq!(cause(&scaling), &BlockKind::KedaNotReady);
}

/// A queue that cannot be reached at all: KEDA says that its check failed, as for an object it
/// cannot use, and only its Event tells the two apart.
#[tokio::test]
async fn a_trigger_that_cannot_be_reached_is_the_one_that_fails() {
    let unreachable = |triggers: Value| {
        scaled(
            &json!({"/spec/triggers": triggers, "/status": {"conditions": [
            condition("Ready", "False", "ScaledObjectCheckFailed", "no such host")]}}),
        )
    };
    let rabbit = json!({"type": "rabbitmq", "metadata": {}});
    let read = async |object: Value, events: &[Value]| {
        let routes = vec![
            (SCALED_WEB, ok(&object)),
            (WEB, ok(&web(&json!({})))),
            (EVENTS, list(events)),
        ];
        let start = key("keda.sh", "scaledobjects", "web");
        let scaling = road_of(routes, &start, &with_keda(), &three_pods()).await;
        cause(&scaling).clone()
    };
    let alone = unreachable(json!([rabbit]));
    let fails = BlockKind::TriggersFail { indexes: vec![0] };
    assert_eq!(read(alone.clone(), &[keda_event()]).await, fails);
    assert_eq!(read(alone, &[]).await, BlockKind::KedaNotReady);
    let two = unreachable(json!([rabbit, rabbit]));
    assert_eq!(read(two, &[keda_event()]).await, BlockKind::KedaNotReady);
}

#[tokio::test]
async fn nothing_that_was_read_of_a_trigger_is_kept_between_two_reads() {
    let failing = scaled(&json!({"/status/conditions": [
        condition("Ready", "False", "TriggerError", &format!("cannot reach {RABBIT}"))]}));
    let routes = vec![
        (SCALED_WEB, ok(&failing)),
        (WEB, ok(&web(&json!({})))),
        (EVENTS, list(&[keda_event()])),
    ];
    let start = key("keda.sh", "scaledobjects", "web");
    let kept = format!("{:?}", facts(&server(routes), &start, &with_keda()).await);
    for secret in ["hunter2", "amqp://", "orders-to-ship"] {
        assert!(!kept.contains(secret), "{secret} is kept: {kept}");
    }
}

#[tokio::test]
async fn a_scaled_object_that_is_paused_is_found_from_its_workload() {
    let paused = scaled(&json!({"/metadata/annotations": {
        "autoscaling.keda.sh/paused-replicas": "2"}}));
    let routes = vec![
        (WEB, ok(&web(&json!({})))),
        (HPAS, list(&[])),
        (SCALED, list(&[paused])),
    ];
    let scaling = road_of(routes, &web_key(), &with_keda(), &three_pods()).await;
    let replicas = Some(2);
    assert_eq!(cause(&scaling), &BlockKind::KedaPaused { replicas });
    assert_eq!(scaling.blocks[0].gravity, BlockGravity::Choice);
    assert_eq!(
        scaling.keda.expect("KEDA").paused,
        Some(KedaPause::Whole { replicas })
    );
}

#[tokio::test]
async fn a_fallback_and_an_object_that_is_not_ready_are_said() {
    let fallback = scaled(&json!({
        "/spec/fallback": {"failureThreshold": 3, "replicas": 6},
        "/status/conditions": [condition("Ready", "True", "ScaledObjectReady", ""),
            condition("Fallback", "True", "FallbackExists", "at least one trigger")]}));
    let scaling = keda_road(&fallback, Some(&keda_hpa(&json!({}))), &web(&json!({}))).await;
    let replicas = Some(6);
    assert_eq!(cause(&scaling), &BlockKind::KedaFallback { replicas });

    let broken = scaled(&json!({"/status": {"conditions": [
        condition("Ready", "False", "ScaledObjectCheckFailed", "already managed by an HPA")]}}));
    let scaling = keda_road(&broken, None, &web(&json!({}))).await;
    assert_eq!(cause(&scaling), &BlockKind::KedaNotReady);
    assert_eq!(scaling.autoscaler, None);
    assert_eq!(whole_road(&scaling), without_a_scaler());

    let paused = scaled(&json!({"/metadata/annotations": {
        "autoscaling.keda.sh/paused": "true"}}));
    let scaling = keda_road(&paused, None, &web(&json!({}))).await;
    let replicas = None;
    assert_eq!(cause(&scaling), &BlockKind::KedaPaused { replicas });
    assert_eq!(whole_road(&scaling), without_a_scaler());
}

fn whole_road(scaling: &Scaling) -> Vec<(Step, StepState)> {
    let steps = scaling.road.iter();
    steps.map(|step| (step.step, step.state)).collect()
}

/// The road when KEDA has no autoscaler: the workload is there, and nothing counts for it.
fn without_a_scaler() -> Vec<(Step, StepState)> {
    vec![
        (Step::Keda, StepState::Blocks),
        (Step::Target, StepState::Passed),
        (Step::Metric, StepState::NotReached),
        (Step::Count, StepState::NotReached),
        (Step::Bounds, StepState::NotReached),
        (Step::Pace, StepState::NotReached),
        (Step::Create, StepState::Passed),
        (Step::Room, StepState::Passed),
    ]
}

#[tokio::test]
async fn a_scaled_object_with_nothing_to_do_is_idle() {
    let idle = scaled(&json!({"/status/conditions": [
        condition("Ready", "True", "ScaledObjectReady", "ready"),
        condition("Active", "False", "ScalerNotActive", "nothing")]}));
    let hpa = keda_hpa(
        &json!({"/status/currentMetrics": null, "/status/conditions": [
        condition("AbleToScale", "True", "SucceededGetScale", "ok"),
        condition("ScalingActive", "False", "ScalingDisabled", "at 0")]}),
    );
    let web = web(&json!({"/spec/replicas": 0, "/status/replicas": 0}));
    let scaling = keda_road(&idle, Some(&hpa), &web).await;
    assert_eq!(scaling.verdict, Verdict::Idle);
    assert_eq!(scaling.blocks, []);
    assert_eq!(scaling.step(Step::Metric), Some(StepState::NotReached));
    assert_eq!(scaling.step(Step::Create), Some(StepState::Passed));
    assert_eq!(scaling.step(Step::Room), Some(StepState::NotReached));
}

#[tokio::test]
async fn a_scaled_job_says_what_keda_says_of_it() {
    let job = json!({
        "metadata": {"name": "ship", "namespace": "shop", "uid": "sj-1"},
        "spec": {"triggers": [{"type": "kafka", "metadata": {}}]},
        "status": {"conditions": [
            condition("Ready", "False", "ScaledJobCheckFailed", "no topic")]},
    });
    let path = "/apis/keda.sh/v1alpha1/namespaces/shop/scaledjobs/ship";
    let start = key("keda.sh", "scaledjobs", "ship");
    let routes = vec![(path, ok(&job)), (EVENTS, list(&[]))];
    let scaling = road_of(routes, &start, &with_keda(), &state(&[])).await;
    assert_eq!(cause(&scaling), &BlockKind::KedaNotReady);
    assert_eq!(scaling.road.len(), 1);

    // KEDA can leave its condition after the annotation of the pause is gone.
    let job = |annotations: Value| {
        json!({
            "metadata": {"name": "ship", "namespace": "shop", "uid": "sj-1",
                "annotations": annotations},
            "spec": {"triggers": [{"type": "kafka", "metadata": {}}]},
            "status": {"conditions": [
                condition("Ready", "False", "TriggerError", "no topic"),
                condition("Paused", "True", "ScaledJobPaused", "ScaledJob is paused")]},
        })
    };
    let paused = KedaPause::Whole { replicas: None };
    let of = |name: &str, value: &str| json!({ format!("autoscaling.keda.sh/{name}"): value });
    for (annotations, block, pause) in [
        (
            json!({}),
            BlockKind::TriggersFail { indexes: vec![0] },
            None,
        ),
        (
            of("paused", "true"),
            BlockKind::KedaPaused { replicas: None },
            Some(paused),
        ),
        (
            of("paused-replicas", "none"),
            BlockKind::KedaPaused { replicas: None },
            Some(paused),
        ),
    ] {
        let routes = vec![(path, ok(&job(annotations))), (EVENTS, list(&[]))];
        let scaling = road_of(routes, &start, &with_keda(), &state(&[])).await;
        assert_eq!(cause(&scaling), &block);
        assert_eq!(scaling.keda.expect("KEDA").paused, pause);
    }
}

// ---- what cannot be known ----

/// An autoscaler of KEDA that was not read may be there and count: only one that is not there
/// leaves its steps without anything that goes through them.
#[tokio::test]
async fn the_steps_of_an_autoscaler_of_keda_that_is_not_read_are_unknown() {
    let object = scaled(&json!({}));
    let web = web(&json!({}));
    let keda = key("keda.sh", "scaledobjects", "web");
    let cases = [
        (&keda, KEDA_HPA, refused(), StepState::Unknown),
        (&web_key(), HPAS, refused(), StepState::Unknown),
        (&web_key(), HPAS, first_of(&[]), StepState::Unknown),
        (&web_key(), HPAS, list(&[]), StepState::NotReached),
    ];
    for (start, path, answer, expected) in cases {
        let routes = vec![
            (SCALED_WEB, ok(&object)),
            (SCALED, list(std::slice::from_ref(&object))),
            (WEB, ok(&web)),
            (EVENTS, list(&[])),
            (path, answer),
        ];
        let scaling = road_of(routes, start, &with_keda(), &three_pods()).await;
        assert_eq!(scaling.autoscaler, None);
        assert_eq!(scaling.step(Step::Target), Some(StepState::Passed));
        for step in [Step::Metric, Step::Count, Step::Bounds, Step::Pace] {
            let state = scaling.step(step);
            assert_eq!(state, Some(expected), "{} {step:?}", start.name);
        }
    }
}

#[tokio::test]
async fn a_start_that_is_gone_or_refused_is_said() {
    let gone = server(Vec::new());
    let refused_routes = server(vec![(HPA, refused()), (HPAS, refused())]);
    let kinds = plain();
    let none = Refusals::default();
    assert_eq!(
        in_time(read(&gone, &hpa_key(), &kinds, &none)).await,
        ReadOutcome::Gone
    );
    assert!(matches!(
        in_time(read(&refused_routes, &hpa_key(), &kinds, &none)).await,
        ReadOutcome::Unread(ChainRead::Forbidden { .. })
    ));
}

#[tokio::test]
async fn a_step_that_is_refused_is_said_alone_and_asked_once() {
    let hpa = unread_metric("FailedGetResourceMetric", "no metrics");
    let mut routes = both(&hpa, &web(&json!({})));
    routes.retain(|(path, _)| *path != WEB);
    routes.extend([(WEB, refused()), (METRICS_API, refused())]);
    let server = server(routes);
    let kinds = plain();
    let first = facts(&server, &hpa_key(), &kinds).await;
    let scaling = explain(&first, None, &three_pods(), NOW).expect("a road");
    // The autoscaler still says what it knows.
    let metric = Some("cpu".to_string());
    assert_eq!(cause(&scaling), &BlockKind::MetricUnread { metric });
    assert_eq!(scaling.step(Step::Create), Some(StepState::Unknown));
    assert_eq!(scaling.unread.len(), 2);
    let before = paths(&server).len();
    in_time(read(&server, &hpa_key(), &kinds, &first.refused)).await;
    let again = paths(&server).split_off(before);
    assert!(!again.iter().any(|path| path == WEB || path == METRICS_API));
}

#[tokio::test]
async fn an_old_list_of_pods_proves_nothing() {
    let pods = [pod("web-7d9f-a", &json!({})), waits("web-7d9f-b", NO_CPU)];
    let old = state_with(&pods, Freshness::Cache { at: TEN_MS });
    let routes = vec![
        (WEB, ok(&web(&json!({})))),
        (HPAS, list(&[])),
        (EVENTS, list(&[])),
    ];
    let scaling = road_of(routes, &web_key(), &plain(), &old).await;
    assert!(!scaling.blocks[0].certain);
}

#[tokio::test]
async fn the_cause_stays_the_same_when_the_list_of_pods_gets_old() {
    let paused = scaled(&json!({"/metadata/annotations": {
        "autoscaling.keda.sh/paused-replicas": "2"}}));
    let pods = [pod("web-7d9f-a", &json!({})), waits("web-7d9f-b", NO_CPU)];
    for freshness in [Freshness::Live, Freshness::PossiblyStale { last_proof: 1 }] {
        let routes = vec![
            (WEB, ok(&web(&json!({})))),
            (HPAS, list(&[])),
            (SCALED, list(std::slice::from_ref(&paused))),
        ];
        let is_live = freshness.is_live();
        let state = state_with(&pods, freshness);
        let scaling = road_of(routes, &web_key(), &with_keda(), &state).await;
        assert_eq!(cause(&scaling), &BlockKind::NoRoom { pods: 1 });
        assert_eq!(scaling.blocks[0].certain, is_live);
        assert_eq!(scaling.blocks[1].gravity, BlockGravity::Choice);
    }
}
