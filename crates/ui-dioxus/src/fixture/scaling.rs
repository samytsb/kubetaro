//! Fixture data of workloads that do not scale: an autoscaler at its maximum, one that has
//! enough Pods, a Deployment whose Pods find no room while Karpenter is at its limit, a
//! ScaledObject whose trigger fails, a quota that is used up, a Pod that waits for a Node.
//! Every name is invented.

use kd_api::compliance::{NamedRule, PolicyTool};
use kd_api::deletion::Said;
use kd_api::resources::cert_manager::ChainRead;
use kd_api::resources::{KindCategory, ResourceId, ResourceKind};
use kd_api::scaling::{
    Amount, AutoscalerHop, BlockGravity, BlockKind, DownNote, GroupLimit, KedaHop, MetricHop,
    MetricSource, NewNodes, NodeCause, NodeGroup, NodeReason, NodeScaler, Pace, PacePolicy,
    QuotaLine, Refusal, RoadStep, RoomHop, Scaling, ScalingBlock, ScalingState, Step, StepState,
    TargetHop, TriggerHop, Verdict, autoscalers, node_claims, node_pools, scaled_objects,
};
use kd_api::{Kind, ObjectKey};

use super::NOW;
use crate::scaling::ScalingData;
use crate::source::Fixture;

const MINUTE: i64 = 60_000;

/// What the scheduler says of a Pod no Node takes.
pub const NO_ROOM: &str = "0/6 nodes are available: 2 node(s) had untolerated taint \
{dedicated: gpu}, 4 Insufficient cpu. preemption: 0/6 nodes are available: 6 No preemption \
victims found for incoming pod.";

/// What KEDA says of a queue it cannot reach.
pub const NO_QUEUE: &str = "error establishing rabbitmq connection: dial tcp 10.0.41.7:5672: \
connect: connection refused";

/// The Deployments.
pub fn deployments() -> Kind {
    Kind::Resource(ResourceId::of("apps", "deployments"))
}

/// The key of a namespaced object of `kind`.
pub fn key(kind: ResourceId, namespace: &str, name: &str) -> ObjectKey {
    ObjectKey::namespaced(Kind::Resource(kind), namespace, name)
}

/// What the host says once `scaling` is read.
pub fn read(scaling: Scaling) -> ScalingState {
    ScalingState::Read {
        scaling: Box::new(scaling),
    }
}

/// What the UI keeps of `scaling`.
pub fn data(scaling: Scaling) -> ScalingData {
    ScalingData {
        object: scaling.start.clone(),
        state: read(scaling),
    }
}

/// What the cluster says, `ago` before now.
pub fn said(source: &str, reason: &str, message: &str, ago: i64) -> Said {
    Said {
        source: source.to_string(),
        reason: reason.to_string(),
        message: message.to_string(),
        at: Some(NOW - ago),
    }
}

/// One thing that blocks.
pub fn block(step: Step, what: BlockKind, gravity: BlockGravity) -> ScalingBlock {
    ScalingBlock {
        step,
        what,
        gravity,
        certain: true,
        said: None,
    }
}

fn pace(window_seconds: u32, policies: &[(bool, u32)]) -> Pace {
    let policy = |(percent, value): &(bool, u32)| PacePolicy {
        percent: *percent,
        value: *value,
        period_seconds: 15,
    };
    Pace {
        window_seconds,
        off: false,
        policies: policies.iter().map(policy).collect(),
        tolerance_permille: 100,
    }
}

/// The CPU of the Pods, in percent of what they ask for.
pub fn cpu(now: u32, target: u32, wants: u32) -> MetricHop {
    MetricHop {
        source: MetricSource::Resource,
        name: "cpu".to_string(),
        container: None,
        target: Some(Amount::Percent(target)),
        now: Some(Amount::Percent(now)),
        per_pod: true,
        ratio_permille: Some(now * 1_000 / target),
        wants: Some(wants),
    }
}

/// An autoscaler with the pace every autoscaler has.
pub fn autoscaler(key: ObjectKey, bounds: (u32, u32), current: u32, desired: u32) -> AutoscalerHop {
    AutoscalerHop {
        key,
        minimum: bounds.0,
        maximum: bounds.1,
        current,
        desired,
        last_scale_at: Some(NOW - 20 * MINUTE),
        metrics: Vec::new(),
        more_metrics: 0,
        up: pace(0, &[(true, 100), (false, 4)]),
        down: pace(300, &[(true, 100)]),
    }
}

/// A Deployment with its Pods: wanted, created, ready.
pub fn deployment(namespace: &str, name: &str, pods: (u32, u32, u32)) -> TargetHop {
    TargetHop {
        key: Some(ObjectKey::namespaced(deployments(), namespace, name)),
        kind_name: "Deployment".to_string(),
        name: name.to_string(),
        read: ChainRead::Listed,
        exists: true,
        wanted: pods.0,
        created: pods.1,
        ready: pods.2,
        paused: false,
    }
}

/// The road with every step passed up to the one of `cause`, and what comes after it as
/// `after` says.
fn road(has_keda: bool, cause: Option<Step>, after: StepState) -> Vec<RoadStep> {
    let steps = [
        Step::Keda,
        Step::Target,
        Step::Metric,
        Step::Count,
        Step::Bounds,
        Step::Pace,
        Step::Create,
        Step::Room,
    ];
    (steps.into_iter())
        .filter(|step| has_keda || *step != Step::Keda)
        .map(|step| RoadStep {
            step,
            state: match cause {
                Some(cause) if step == cause => StepState::Blocks,
                Some(cause) if step > cause => after,
                _ => StepState::Passed,
            },
        })
        .collect()
}

/// The road of an autoscaler that drives a Deployment of its name.
pub fn driven(
    name: &str,
    scaler: AutoscalerHop,
    pods: (u32, u32, u32),
    cause: Option<ScalingBlock>,
    after: StepState,
) -> Scaling {
    let step = cause.as_ref().map(|cause| cause.step);
    Scaling {
        start: scaler.key.clone(),
        read_at: NOW,
        keda: None,
        target: Some(deployment("shop", name, pods)),
        autoscaler: Some(scaler),
        room: None,
        verdict: if cause.is_some() {
            Verdict::Blocked
        } else {
            Verdict::Enough
        },
        blocks: cause.into_iter().collect(),
        road: road(false, step, after),
        down: None,
        unread: Vec::new(),
        cut: Vec::new(),
    }
}

/// An autoscaler at its maximum of 10 Pods, whose metric asks for 14.
pub fn at_maximum() -> Scaling {
    let key = key(autoscalers(), "shop", "checkout");
    let mut scaler = autoscaler(key, (2, 10), 10, 10);
    scaler.metrics = vec![cpu(97, 70, 14)];
    let what = BlockKind::AtMaximum {
        maximum: 10,
        wants: Some(14),
    };
    let mut cause = block(Step::Bounds, what, BlockGravity::Limit);
    cause.said = Some(said(
        "ScalingLimited",
        "TooManyReplicas",
        "the desired replica count is more than the maximum replica count",
        20 * MINUTE,
    ));
    driven(
        "checkout",
        scaler,
        (10, 10, 10),
        Some(cause),
        StepState::Passed,
    )
}

/// An autoscaler whose Pods are enough, at its minimum.
pub fn enough() -> Scaling {
    let key = key(autoscalers(), "shop", "search");
    let mut scaler = autoscaler(key, (3, 12), 3, 3);
    scaler.metrics = vec![cpu(41, 70, 2)];
    let mut scaling = driven("search", scaler, (3, 3, 3), None, StepState::Passed);
    scaling.down = Some(DownNote::AtMinimum { minimum: 3 });
    scaling
}

fn limit(resource: &str, used: &str, limit: &str) -> GroupLimit {
    GroupLimit {
        resource: resource.to_string(),
        used: used.to_string(),
        limit: limit.to_string(),
    }
}

/// A NodePool that is at its limit.
pub fn full_pool(name: &str, limits: Vec<GroupLimit>) -> NodeGroup {
    NodeGroup {
        name: name.to_string(),
        key: Some(ObjectKey::cluster(Kind::Resource(node_pools()), name)),
        full: true,
        nodes: None,
        maximum: None,
        limits,
        said: None,
    }
}

/// Why Nodes are of no use.
pub fn reason(count: u32, why: NodeCause, detail: Option<&str>) -> NodeReason {
    NodeReason {
        count: Some(count),
        why,
        detail: detail.map(str::to_string),
    }
}

/// `names` wait for room on a Node, in a cluster of six.
pub fn waiting(names: &[&str], new_nodes: NewNodes) -> RoomHop {
    RoomHop {
        pods: (names.iter())
            .map(|name| ObjectKey::namespaced(Kind::Pod, "shop", name))
            .collect(),
        count: u32::try_from(names.len()).expect("a few Pods"),
        since: Some(NOW - 14 * MINUTE),
        message: Some(NO_ROOM.to_string()),
        nodes: Some(6),
        reasons: vec![
            reason(4, NodeCause::Cpu, None),
            reason(2, NodeCause::Taint, Some("dedicated=gpu")),
        ],
        new_nodes,
        groups: Vec::new(),
    }
}

/// Karpenter is at its limit, whatever the NodePool.
fn full() -> (NewNodes, Vec<NodeGroup>) {
    let by = NodeScaler::Karpenter;
    let groups = vec![
        full_pool(
            "default",
            vec![limit("cpu", "64", "64"), limit("memory", "212Gi", "256Gi")],
        ),
        full_pool("batch-spot", vec![limit("nodes", "5", "5")]),
    ];
    (NewNodes::Full { by }, groups)
}

/// The Pods of [`no_room`] that wait.
pub const WAITING: [&str; 3] = [
    "orders-6c8d9f7b5-x2kqp",
    "orders-6c8d9f7b5-7hw4m",
    "orders-6c8d9f7b5-tz9ld",
];

/// A Deployment that lacks 3 of its 8 Pods: no Node has room, and every NodePool is full.
pub fn no_room() -> Scaling {
    let scaler_key = key(autoscalers(), "shop", "orders");
    let mut scaler = autoscaler(scaler_key, (3, 20), 8, 8);
    scaler.metrics = vec![cpu(104, 65, 8)];
    let cause = block(
        Step::Room,
        BlockKind::NoRoom { pods: 3 },
        BlockGravity::Broken,
    );
    let mut scaling = driven("orders", scaler, (8, 8, 5), Some(cause), StepState::Passed);
    scaling.start = ObjectKey::namespaced(deployments(), "shop", "orders");
    let (new_nodes, groups) = full();
    let mut room = waiting(&WAITING, new_nodes);
    room.groups = groups;
    scaling.room = Some(room);
    scaling
}

/// The end of the road alone, for a Pod that waits: what adds Nodes says `new_nodes`.
pub fn pod_waits(new_nodes: NewNodes) -> Scaling {
    let gravity = match new_nodes {
        NewNodes::Coming { .. } => BlockGravity::Limit,
        _ => BlockGravity::Broken,
    };
    let room = waiting(&WAITING[..1], new_nodes);
    Scaling {
        start: room.pods[0].clone(),
        read_at: NOW,
        keda: None,
        autoscaler: None,
        target: None,
        blocks: vec![block(Step::Room, BlockKind::NoRoom { pods: 1 }, gravity)],
        room: Some(room),
        verdict: Verdict::Blocked,
        road: Vec::new(),
        down: None,
        unread: Vec::new(),
        cut: Vec::new(),
    }
}

/// A Pod that waits while every NodePool of Karpenter is full.
pub fn pod_waits_full() -> Scaling {
    let (new_nodes, groups) = full();
    let mut scaling = pod_waits(new_nodes);
    if let Some(room) = &mut scaling.room {
        room.groups = groups;
    }
    scaling
}

/// A Pod whose Node was asked for and does not launch.
pub fn pod_waits_stuck() -> Scaling {
    let claim = ObjectKey::cluster(Kind::Resource(node_claims()), "default-8xk2p");
    pod_waits(NewNodes::Stuck {
        by: NodeScaler::Karpenter,
        claim: Some(claim),
        step: kd_api::scaling::NodeStep::Launch,
        said: Some(said(
            "Launched",
            "InsufficientCapacityError",
            "all requested instance types were unavailable during launch",
            9 * MINUTE,
        )),
    })
}

/// A ScaledObject whose queue cannot be reached: KEDA holds 4 Pods.
pub fn keda_fails() -> Scaling {
    let start = key(scaled_objects(), "billing", "invoices");
    let scaler_key = key(autoscalers(), "billing", "keda-hpa-invoices");
    let mut cause = block(
        Step::Keda,
        BlockKind::TriggersFail { indexes: vec![0] },
        BlockGravity::Broken,
    );
    cause.said = Some(said("KEDAScalerFailed", "", NO_QUEUE, MINUTE));
    let fallback = BlockKind::KedaFallback { replicas: Some(4) };
    let trigger = |index, kind: &str, name: &str| TriggerHop {
        index,
        kind: kind.to_string(),
        name: Some(name.to_string()),
        authentication: None,
        failures: None,
    };
    let mut queue = trigger(0, "rabbitmq", "invoices-queue");
    queue.authentication = Some("rabbitmq-auth".to_string());
    queue.failures = Some(12);
    Scaling {
        start: start.clone(),
        read_at: NOW,
        keda: Some(KedaHop {
            key: start,
            read: ChainRead::Listed,
            ready: Some(true),
            active: Some(true),
            paused: None,
            fallback: true,
            minimum: 1,
            maximum: 30,
            idle: None,
            triggers: vec![queue, trigger(1, "cron", "office-hours")],
            more_triggers: 0,
            autoscaler: Some("keda-hpa-invoices".to_string()),
        }),
        autoscaler: Some(autoscaler(scaler_key, (1, 30), 4, 4)),
        target: Some(deployment("billing", "invoices", (4, 4, 4))),
        room: None,
        verdict: Verdict::Blocked,
        blocks: vec![cause, block(Step::Keda, fallback, BlockGravity::Broken)],
        road: road(true, Some(Step::Keda), StepState::Passed),
        down: None,
        unread: Vec::new(),
        cut: Vec::new(),
    }
}

/// A Deployment whose Pods a rule of Kyverno refuses.
pub fn ruled_out() -> Scaling {
    let scaler_key = key(autoscalers(), "shop", "cart");
    let mut scaler = autoscaler(scaler_key, (2, 12), 4, 6);
    scaler.metrics = vec![cpu(120, 80, 6)];
    let refusal = Refusal::Webhook {
        name: "validate.kyverno.svc-fail".to_string(),
        rules: vec![NamedRule {
            tool: PolicyTool::Kyverno,
            name: "require-requests-limits".to_string(),
        }],
    };
    let mut cause = block(
        Step::Create,
        BlockKind::CreationRefused { refusal },
        BlockGravity::Broken,
    );
    cause.said = Some(said(
        "ReplicaFailure",
        "FailedCreate",
        "admission webhook \"validate.kyverno.svc-fail\" denied the request: resource \
Pod/shop/cart-5f7d-abcde was blocked due to the following policies require-requests-limits: \
validate-resources: CPU and memory limits are required.",
        6 * MINUTE,
    ));
    let mut scaling = driven(
        "cart",
        scaler,
        (6, 4, 4),
        Some(cause),
        StepState::NotReached,
    );
    scaling.start = ObjectKey::namespaced(deployments(), "shop", "cart");
    scaling
}

/// A Deployment whose Pods a quota refuses.
pub fn quota() -> Scaling {
    let scaler_key = key(autoscalers(), "shop", "cart");
    let mut scaler = autoscaler(scaler_key, (2, 12), 4, 6);
    scaler.metrics = vec![cpu(120, 80, 6)];
    let refusal = Refusal::Quota {
        quota: "team-quota".to_string(),
        lines: vec![QuotaLine {
            resource: "requests.cpu".to_string(),
            requested: "500m".to_string(),
            used: "8".to_string(),
            limited: "8".to_string(),
        }],
    };
    let mut cause = block(
        Step::Create,
        BlockKind::CreationRefused { refusal },
        BlockGravity::Broken,
    );
    cause.said = Some(said(
        "ReplicaFailure",
        "FailedCreate",
        "pods \"cart-5f7d-abcde\" is forbidden: exceeded quota: team-quota, requested: \
requests.cpu=500m, used: requests.cpu=8, limited: requests.cpu=8",
        6 * MINUTE,
    ));
    let mut scaling = driven(
        "cart",
        scaler,
        (6, 4, 4),
        Some(cause),
        StepState::NotReached,
    );
    scaling.start = ObjectKey::namespaced(deployments(), "shop", "cart");
    scaling
}

/// An autoscaler whose workload cannot be read.
pub fn not_known() -> Scaling {
    let mut scaling = enough();
    scaling.verdict = Verdict::NotKnown;
    scaling.down = None;
    if let Some(target) = &mut scaling.target {
        target.exists = false;
        target.read = refused("deployments.apps");
    }
    if let Some(scaler) = &mut scaling.autoscaler {
        scaler.metrics.clear();
        scaler.desired = 0;
    }
    for found in &mut scaling.road {
        if !matches!(found.step, Step::Bounds | Step::Pace) {
            found.state = StepState::Unknown;
        }
    }
    scaling.unread = vec![refused("deployments.apps")];
    scaling
}

/// A 403 on `resource`.
pub fn refused(resource: &str) -> ChainRead {
    ChainRead::Forbidden {
        verb: "get".to_string(),
        resource: resource.to_string(),
    }
}

/// Adds the kinds of the road to those the cluster serves.
pub fn serve(fixture: &mut Fixture) {
    let kind = |id: ResourceId, name: &str, group: &str, plural: &str, namespaced, category| {
        ResourceKind {
            id,
            kind: Kind::Resource(id),
            name: name.to_string(),
            group: group.to_string(),
            version: "v1".to_string(),
            plural: plural.to_string(),
            namespaced,
            can_list: true,
            can_watch: true,
            category,
            dedicated_page: false,
        }
    };
    let mut kinds = (*fixture.kinds).clone();
    let served = [
        kind(
            ResourceId::of("apps", "deployments"),
            "Deployment",
            "apps",
            "deployments",
            true,
            KindCategory::Workloads,
        ),
        kind(
            autoscalers(),
            "HorizontalPodAutoscaler",
            "autoscaling",
            "horizontalpodautoscalers",
            true,
            KindCategory::Workloads,
        ),
        kind(
            scaled_objects(),
            "ScaledObject",
            "keda.sh",
            "scaledobjects",
            true,
            KindCategory::Custom,
        ),
        kind(
            node_pools(),
            "NodePool",
            "karpenter.sh",
            "nodepools",
            false,
            KindCategory::Custom,
        ),
        kind(
            node_claims(),
            "NodeClaim",
            "karpenter.sh",
            "nodeclaims",
            false,
            KindCategory::Custom,
        ),
    ];
    let known: Vec<Kind> = kinds.kinds.iter().map(|kind| kind.kind).collect();
    let new = (served.into_iter()).filter(|kind| !known.contains(&kind.kind));
    kinds.kinds.extend(new);
    fixture.kinds = std::sync::Arc::new(kinds);
}
