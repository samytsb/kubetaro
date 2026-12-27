//! When the road of a scale-up is read, without a thread and without a cluster: the answers
//! come from a fake API server, read here and now.

use std::cell::RefCell;

use kd_api::Scope;
use kd_api::freshness::Freshness;
use kd_api::resources::{KindCategory, ResourceId, ResourceKind};
use kd_api::scaling::{BlockKind, Verdict, autoscalers};
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use kd_core::model::pod::PodPhase;
use kd_core::model::{
    Condition, ConditionStatus, Meta, OwnerRef, Pairs, Pod, RawMessage, Sym, Uid,
};
use kd_core::scaling::{read, read_room};
use serde_json::{Value, json};

use super::*;

const NOW: UnixMillis = 1_800_000_000_000;
const HPA: &str = "/apis/autoscaling/v2/namespaces/shop/horizontalpodautoscalers/web";
const HPAS: &str = "/apis/autoscaling/v2/namespaces/shop/horizontalpodautoscalers";
const WEB: &str = "/apis/apps/v1/namespaces/shop/deployments/web";
const EVENTS: &str = "/api/v1/namespaces/shop/events";

fn hpa_key() -> ObjectKey {
    ObjectKey::namespaced(Kind::Resource(autoscalers()), "shop", "web")
}

fn web_key() -> ObjectKey {
    let deployments = Kind::Resource(ResourceId::of("apps", "deployments"));
    ObjectKey::namespaced(deployments, "shop", "web")
}

fn pod_key() -> ObjectKey {
    ObjectKey::namespaced(Kind::Pod, "shop", "web-7d9f-0")
}

struct Sink(RefCell<Vec<Event>>);

impl EventSink for Sink {
    fn waiting(&self) -> usize {
        0
    }

    fn try_send(&self, message: EventMessage) -> Option<EventMessage> {
        self.0.borrow_mut().push(message.body);
        None
    }
}

/// The Pods of `web`: `true` for one that waits for room.
fn state(pods: &[bool]) -> State {
    let mut state = State::new();
    for (index, waits) in pods.iter().enumerate() {
        let condition = |name: &str, status: ConditionStatus| Condition {
            condition_type: Sym::from(name),
            status,
            ..Condition::default()
        };
        let uid = format!("0b7c1d4e-5f60-4a1b-9c2d-00000000000{index}");
        state.upsert_pod(Pod {
            meta: Meta {
                name: Sym::from(format!("web-7d9f-{index}").as_str()),
                namespace: Some(Sym::from("shop")),
                uid: Uid::parse(&uid).expect("a uid"),
                labels: Pairs(vec![(Sym::from("pod-template-hash"), Sym::from("7d9f"))]),
                owner_references: vec![OwnerRef {
                    kind: Sym::from("ReplicaSet"),
                    name: Sym::from("web-7d9f"),
                    uid: Uid::NIL,
                    controller: true,
                }],
                ..Meta::default()
            },
            phase: Some(if *waits {
                PodPhase::Pending
            } else {
                PodPhase::Running
            }),
            conditions: vec![if *waits {
                Condition {
                    reason: Some(Sym::from("Unschedulable")),
                    message: Some(RawMessage::sanitized(
                        "0/1 nodes are available: 1 Insufficient cpu.",
                    )),
                    ..condition("PodScheduled", ConditionStatus::False)
                }
            } else {
                condition("Ready", ConditionStatus::True)
            }],
            ..Pod::default()
        });
    }
    let scope = Scope {
        kind: Kind::Pod,
        namespace: None,
    };
    state.set_freshness(scope, Freshness::Live);
    state
}

fn ok(object: &Value) -> FakeResponse {
    FakeResponse::json(200, &object.to_string())
}

fn list(items: &Value) -> FakeResponse {
    ok(&json!({"metadata": {}, "items": items}))
}

/// The autoscaler `web` and its Deployment, whose metric is under its target.
fn cluster() -> FakeApiServer {
    let server = FakeApiServer::new();
    let says = |kind: &str, status: &str, reason: &str| json!({"type": kind, "status": status, "reason": reason, "message": ""});
    let hpa = json!({"kind": "HorizontalPodAutoscaler",
        "metadata": {"name": "web", "namespace": "shop", "uid": "hpa-1"},
        "spec": {"scaleTargetRef": {"apiVersion": "apps/v1", "kind": "Deployment",
                "name": "web"}, "minReplicas": 1, "maxReplicas": 5,
            "metrics": [{"type": "Resource", "resource": {"name": "cpu",
                "target": {"type": "Utilization", "averageUtilization": 70}}}]},
        "status": {"currentReplicas": 1, "desiredReplicas": 1,
            "currentMetrics": [{"type": "Resource", "resource": {"name": "cpu",
                "current": {"averageUtilization": 41}}}],
            "conditions": [says("AbleToScale", "True", "ReadyForNewScale"),
                says("ScalingActive", "True", "ValidMetricFound"),
                says("ScalingLimited", "False", "DesiredWithinRange")]}});
    let web = json!({"kind": "Deployment", "metadata": {"name": "web", "uid": "web-1"},
        "spec": {"replicas": 1}, "status": {"replicas": 1, "readyReplicas": 1}});
    for (path, response) in [
        (HPA, ok(&hpa)),
        (HPAS, list(&json!([hpa]))),
        (WEB, ok(&web)),
        (EVENTS, list(&json!([]))),
    ] {
        server.always(RouteMatch::get(path), response);
    }
    server
}

/// One host, its cluster and the Pods it sees.
struct Desk {
    host: ScalingHost,
    server: FakeApiServer,
    state: State,
    kinds: KindList,
    key: ObjectKey,
}

impl Desk {
    fn new(key: ObjectKey, pods: &[bool]) -> Desk {
        let mut host = ScalingHost::new();
        assert_eq!(host.navigated(Some(&key)), None);
        Desk {
            host,
            server: cluster(),
            state: state(pods),
            kinds: KindList::default(),
            key,
        }
    }

    fn tick(&mut self, now: UnixMillis) -> Option<ScalingTask> {
        self.host.tick(now, true, &self.state, &self.kinds)
    }

    /// Runs `task` and what follows it, and gives how many reads were sent.
    async fn run(&mut self, task: ScalingTask, now: UnixMillis) -> usize {
        let mut next = Some(task);
        let mut reads = 0;
        while let Some(task) = next.take() {
            reads += 1;
            let input = match task {
                ScalingTask::Read {
                    id,
                    start,
                    kinds,
                    refused,
                } => ScalingInput::Read {
                    id,
                    outcome: read(&self.server, &start, &kinds, &refused).await,
                },
                ScalingTask::Room {
                    id,
                    pod,
                    kinds,
                    refused,
                } => {
                    let room = read_room(&self.server, &pod.key, &pod.uid, &kinds, &refused);
                    ScalingInput::Room {
                        id,
                        room: Box::new(room.await),
                    }
                }
                ScalingTask::Cancel => panic!("nothing to forget"),
            };
            next = self.host.apply(input, &self.state, &self.kinds, now);
        }
        reads
    }

    /// The read that is due at `now`, with what follows it.
    async fn read(&mut self, now: UnixMillis) -> usize {
        let task = self.tick(now).expect("a read is due");
        self.run(task, now).await
    }

    /// What was said since the last call: `reading`, `nothing`, `gone`, `unread`, `enough`,
    /// `no room`, or the verdict.
    fn said(&mut self) -> Vec<String> {
        let sink = Sink(RefCell::new(Vec::new()));
        self.host.flush(Generation::default(), &sink);
        let word = |state: ScalingState| match state {
            ScalingState::Reading => "reading".to_string(),
            ScalingState::Nothing => "nothing".to_string(),
            ScalingState::Gone => "gone".to_string(),
            ScalingState::Unread { .. } => "unread".to_string(),
            ScalingState::Read { scaling } => match scaling.cause().map(|block| &block.what) {
                Some(BlockKind::NoRoom { .. }) => "no room".to_string(),
                Some(other) => format!("{other:?}"),
                None if scaling.verdict == Verdict::Enough => "enough".to_string(),
                None => format!("{:?}", scaling.verdict),
            },
        };
        sink.0
            .take()
            .into_iter()
            .map(|event| match event {
                Event::ScalingUpdated { object, state } => {
                    assert_eq!(object, self.key);
                    word(state)
                }
                other => panic!("{other:?}"),
            })
            .collect()
    }
}

#[tokio::test]
async fn opening_an_autoscaler_reads_its_road_once_then_every_thirty_seconds() {
    let mut desk = Desk::new(hpa_key(), &[false]);
    assert_eq!(desk.said(), ["reading"]);
    assert_eq!(desk.read(NOW).await, 1, "no Pod waits: no second read");
    assert_eq!(desk.said(), ["enough"]);
    assert_eq!(desk.tick(NOW + READ_INTERVAL_MS), None);
    assert_eq!(desk.tick(NOW + AGAIN_MS - 1), None);
    assert!(desk.tick(NOW + AGAIN_MS).is_some());
    assert_eq!(desk.said(), [""; 0], "the same road is not said twice");
}

#[tokio::test]
async fn a_clock_set_back_does_not_hold_the_next_read() {
    let mut desk = Desk::new(web_key(), &[false]);
    desk.read(NOW).await;
    let _ = desk.said();
    let before = NOW - 3_600_000;
    assert!(desk.tick(before).is_some());
    let mut desk = Desk::new(pod_key(), &[false]);
    assert_eq!(desk.tick(NOW), None);
    desk.state = state(&[true]);
    assert!(desk.tick(before).is_some(), "the Pod waits for room");
}

#[tokio::test]
async fn a_pod_that_starts_to_wait_is_read_about_before_anything_is_said() {
    let mut desk = Desk::new(web_key(), &[false]);
    desk.read(NOW).await;
    assert_eq!(desk.said(), ["reading", "enough"]);
    desk.state = state(&[false, true]);
    let later = NOW + LOOK_MS;
    assert_eq!(desk.tick(later), None, "it settles first");
    assert_eq!(desk.said(), [""; 0]);
    assert_eq!(desk.read(later + SETTLE_MS + READ_INTERVAL_MS).await, 2);
    assert_eq!(desk.said(), ["no room"]);
}

#[tokio::test]
async fn a_pod_costs_nothing_until_it_waits_for_room() {
    let mut desk = Desk::new(pod_key(), &[false]);
    assert_eq!(desk.tick(NOW), None);
    assert_eq!(desk.said(), [""; 0]);
    desk.state = state(&[true]);
    let later = NOW + LOOK_MS;
    assert_eq!(desk.read(later).await, 2);
    assert_eq!(desk.said(), ["reading", "no room"]);
    // It got its Node: said at once, with what the app watches.
    desk.state = state(&[false]);
    let _ = desk.tick(later + LOOK_MS);
    assert_eq!(desk.said(), ["nothing"]);
}

#[tokio::test]
async fn a_change_of_the_autoscaler_is_read_from_the_detail_of_its_workload() {
    let mut desk = Desk::new(web_key(), &[false]);
    desk.read(NOW).await;
    let feed = |key: ObjectKey| KindFeed::Delete(key);
    let other = ObjectKey::namespaced(Kind::Resource(autoscalers()), "shop", "other");
    let later = NOW + READ_INTERVAL_MS + SETTLE_MS;
    desk.host.kind_feed(&feed(other), NOW);
    assert_eq!(desk.tick(later), None);
    desk.host.kind_feed(&feed(hpa_key()), NOW);
    assert!(desk.tick(later).is_some());
}

#[tokio::test]
async fn leaving_the_detail_forgets_the_read_in_flight() {
    let mut desk = Desk::new(hpa_key(), &[false]);
    let Some(ScalingTask::Read {
        id, start, kinds, ..
    }) = desk.tick(NOW)
    else {
        panic!("a read is due");
    };
    assert_eq!(desk.host.navigated(None), Some(ScalingTask::Cancel));
    let outcome = read(&desk.server, &start, &kinds, &Refusals::default()).await;
    let late = ScalingInput::Read { id, outcome };
    assert_eq!(desk.host.apply(late, &desk.state, &desk.kinds, NOW), None);
    assert_eq!(desk.said(), ["reading"], "nothing after it closed");
    // A kind that does not scale is not followed.
    let node = ObjectKey::cluster(Kind::Resource(ResourceId::of("", "nodes")), "n1");
    assert_eq!(desk.host.navigated(Some(&node)), None);
    assert_eq!(desk.tick(NOW + AGAIN_MS), None);
}

#[tokio::test]
async fn offline_nothing_is_read_and_a_new_session_reads_again() {
    let mut desk = Desk::new(hpa_key(), &[false]);
    let offline = desk.host.tick(NOW, false, &desk.state, &desk.kinds);
    assert_eq!(offline, None);
    desk.read(NOW).await;
    desk.host.session_ended();
    assert!(desk.tick(NOW + READ_INTERVAL_MS).is_some());
}

#[tokio::test]
async fn a_refused_start_is_asked_once_while_its_detail_is_open() {
    let mut desk = Desk::new(hpa_key(), &[false]);
    desk.server = FakeApiServer::new();
    let refused = FakeResponse::kube_status(403, "Forbidden", "no");
    desk.server.always(RouteMatch::get(HPA), refused);
    desk.read(NOW).await;
    assert_eq!(desk.said(), ["reading", "unread"]);
    // Somebody acts on it: the road is read again, and says the same without asking.
    let acted = NOW + READ_INTERVAL_MS;
    desk.host.acted(acted);
    desk.read(acted + SETTLE_MS).await;
    assert_eq!(desk.server.requests().len(), 1);
    desk.host.session_ended();
    desk.read(acted + AGAIN_MS).await;
    assert_eq!(desk.server.requests().len(), 2);
}

/// The kinds of a cluster are given with each read: a later discovery counts.
#[tokio::test]
async fn the_kinds_the_cluster_serves_go_with_the_read() {
    let mut desk = Desk::new(hpa_key(), &[false]);
    desk.kinds.kinds.push(ResourceKind {
        id: autoscalers(),
        kind: Kind::Resource(autoscalers()),
        name: "HorizontalPodAutoscaler".to_string(),
        group: "autoscaling".to_string(),
        version: "v2".to_string(),
        plural: "horizontalpodautoscalers".to_string(),
        namespaced: true,
        can_list: true,
        can_watch: true,
        category: KindCategory::Config,
        dedicated_page: false,
    });
    let Some(ScalingTask::Read { kinds, .. }) = desk.tick(NOW) else {
        panic!("a read is due");
    };
    assert_eq!(kinds.kinds.len(), 1);
}
