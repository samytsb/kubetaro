//! Why a workload does not get the Pods it should: the road of a scale-up, from the
//! ScaledObject of KEDA and the HorizontalPodAutoscaler to the workload, its new Pods and the
//! room on the Nodes, and the step that blocks.
//!
//! # What the UI receives
//!
//! While the detail of one of them is open, the host reads what stands on that road and sends
//! [`crate::Event::ScalingUpdated`] with a [`ScalingState`]. The UI asks for nothing. For a
//! Pod that waits for room on a Node, the same event carries [`Scaling::room`] alone.
//!
//! # What it says, and what it does not
//!
//! - [`Scaling::blocks`] is in the order of what matters: the first one is the cause, the
//!   others are other leads. A block is [`ScalingBlock::certain`] when what the cluster says
//!   proves it, a lead otherwise.
//! - No block is an answer too: [`Scaling::verdict`] says whether the Pods are enough, on
//!   their way, or whether nothing the app can read explains them.
//! - A step that could not be read says so ([`StepState::Unknown`]) and proves nothing.
//! - An autoscaler of the Nodes that cannot be seen is [`NewNodes::NotSeen`], never "nothing
//!   will add a Node".
//! - Of a trigger of KEDA: its type and its name, never its metadata, which can hold a
//!   connection string.

use serde::{Deserialize, Serialize};

use crate::compliance::NamedRule;
use crate::deletion::Said;
use crate::key::{Kind, ObjectKey};
use crate::resources::ResourceId;
use crate::resources::cert_manager::ChainRead;
use crate::time::UnixMillis;

/// Most metrics of one autoscaler shown; [`AutoscalerHop::more_metrics`] counts the others.
pub const MAX_METRICS: usize = 10;

/// Most triggers of one ScaledObject shown; [`KedaHop::more_triggers`] counts the others.
pub const MAX_TRIGGERS: usize = 10;

/// Most Pods that wait for room named; [`RoomHop::count`] counts them all.
pub const MAX_WAITING_PODS: usize = 20;

/// Most groups of Nodes shown: the NodePools of Karpenter, or the groups of the
/// cluster-autoscaler.
pub const MAX_NODE_GROUPS: usize = 10;

/// The tolerance of an autoscaler that sets none: 10 %.
pub const DEFAULT_TOLERANCE_PERMILLE: u32 = 100;

/// The group of KEDA.
pub const KEDA_GROUP: &str = "keda.sh";

/// The group of Karpenter.
pub const KARPENTER_GROUP: &str = "karpenter.sh";

/// The id of the HorizontalPodAutoscalers kind.
pub fn autoscalers() -> ResourceId {
    ResourceId::of("autoscaling", "horizontalpodautoscalers")
}

/// The id of the ScaledObjects kind of KEDA.
pub fn scaled_objects() -> ResourceId {
    ResourceId::of(KEDA_GROUP, "scaledobjects")
}

/// The id of the ScaledJobs kind of KEDA.
pub fn scaled_jobs() -> ResourceId {
    ResourceId::of(KEDA_GROUP, "scaledjobs")
}

/// The id of the NodePools kind of Karpenter.
pub fn node_pools() -> ResourceId {
    ResourceId::of(KARPENTER_GROUP, "nodepools")
}

/// The id of the NodeClaims kind of Karpenter.
pub fn node_claims() -> ResourceId {
    ResourceId::of(KARPENTER_GROUP, "nodeclaims")
}

/// Whether an object of `kind` scales others: a HorizontalPodAutoscaler, a ScaledObject or a
/// ScaledJob. Its road is always followed.
pub fn has_scaling(kind: Kind) -> bool {
    matches!(kind, Kind::Resource(id)
        if id == autoscalers() || id == scaled_objects() || id == scaled_jobs())
}

/// Whether an object of `kind` can be scaled: a Deployment, a StatefulSet, a ReplicaSet or a
/// Rollout. Its road is followed when an autoscaler drives it or when it lacks Pods.
pub fn may_scale(kind: Kind) -> bool {
    [
        ("apps", "deployments"),
        ("apps", "statefulsets"),
        ("apps", "replicasets"),
        ("argoproj.io", "rollouts"),
    ]
    .into_iter()
    .any(|(group, plural)| kind == Kind::Resource(ResourceId::of(group, plural)))
}

/// Where the reading of the road stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ScalingState {
    /// It is being read for the first time.
    Reading,
    /// It was read.
    Read {
        /// What it says.
        scaling: Box<Scaling>,
    },
    /// The object itself cannot be read: nothing can be followed.
    Unread {
        /// Why (never [`ChainRead::Listed`]).
        read: ChainRead,
    },
    /// The object does not exist any more.
    Gone,
    /// Nothing to follow: no autoscaler drives this workload and it lacks no Pod, or this Pod
    /// does not wait for room.
    Nothing,
}

/// The road of a scale-up, as read at one moment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scaling {
    /// The object the road was asked from.
    pub start: ObjectKey,
    /// When it was read.
    pub read_at: UnixMillis,
    /// The ScaledObject that owns the autoscaler, or the ScaledJob.
    pub keda: Option<KedaHop>,
    /// The HorizontalPodAutoscaler.
    pub autoscaler: Option<AutoscalerHop>,
    /// The workload.
    pub target: Option<TargetHop>,
    /// The Pods that wait for room on a Node, when there are some.
    pub room: Option<RoomHop>,
    /// What it comes to.
    pub verdict: Verdict,
    /// What blocks: the cause, then the other leads.
    pub blocks: Vec<ScalingBlock>,
    /// The steps, in the order of the road.
    pub road: Vec<RoadStep>,
    /// Why it does not go down, when a metric is well under its target.
    pub down: Option<DownNote>,
    /// The steps that could not be read.
    pub unread: Vec<ChainRead>,
    /// The lists read in part, where what was looked for was not in that part.
    pub cut: Vec<CutList>,
}

/// A list the cluster holds more of than the app reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CutList {
    /// What it lists, as Kubernetes writes it ("ReplicaSets").
    pub kinds: String,
    /// How many were read, the first ones by name.
    pub read: u32,
}

impl Scaling {
    /// What blocks the scale-up, when something does.
    pub fn cause(&self) -> Option<&ScalingBlock> {
        self.blocks.first()
    }

    /// The state of `step`, when the road has it.
    pub fn step(&self, step: Step) -> Option<StepState> {
        self.road
            .iter()
            .find(|found| found.step == step)
            .map(|found| found.state)
    }
}

/// What the road comes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// Something blocks: the first of [`Scaling::blocks`].
    Blocked,
    /// Every metric is at its target or under it: the Pods are enough.
    Enough,
    /// A metric is over its target, by less than the tolerance.
    Tolerated,
    /// More Pods were asked for, and they are being created or started.
    Growing,
    /// KEDA sees nothing to do: the workload stays at its lowest.
    Idle,
    /// A step could not be read, or a list was read in part, and nothing else explains it.
    NotKnown,
    /// Every step was read, and none explains it.
    Unexplained,
}

/// One step of the road.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoadStep {
    /// Which one.
    pub step: Step,
    /// How it stands.
    pub state: StepState,
}

/// The steps, in the order of the road.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    /// KEDA looks at its triggers.
    Keda,
    /// The autoscaler finds its workload and its Pods.
    Target,
    /// It reads its metrics.
    Metric,
    /// It works out how many Pods they ask for.
    Count,
    /// It stays between its minimum and its maximum.
    Bounds,
    /// It keeps to its pace (`spec.behavior`).
    Pace,
    /// The workload creates its Pods.
    Create,
    /// Each new Pod finds room on a Node.
    Room,
}

/// How a step stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    /// Nothing stops there.
    Passed,
    /// Something blocks there.
    Blocks,
    /// Under way: Pods are being created or started.
    Waits,
    /// It could not be read.
    Unknown,
    /// Not reached: an earlier step stops everything.
    NotReached,
}

/// How bad a block is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockGravity {
    /// Something does not work.
    Broken,
    /// A setting holds it back, as it was asked to (a maximum, a pace).
    Limit,
    /// Somebody turned it off (paused, scaled to 0): said, not a problem.
    Choice,
}

/// One thing that blocks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScalingBlock {
    /// Where on the road.
    pub step: Step,
    /// What.
    pub what: BlockKind,
    /// How bad.
    pub gravity: BlockGravity,
    /// Proven by what the cluster says; `false`: a lead.
    pub certain: bool,
    /// What the cluster says of it, word for word, without anything that looks like a secret.
    pub said: Option<Said>,
}

impl ScalingBlock {
    /// Whether it is proven, or was when the list of Pods was last read: what comes from that
    /// list alone is a lead only because the list is old, and is as bad as it was (rule A8).
    pub fn was_proven(&self) -> bool {
        let of_the_list = matches!(
            self.what,
            BlockKind::NoRoom { .. } | BlockKind::WaitsForPod { .. }
        );
        self.certain || of_the_list
    }
}

/// What blocks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BlockKind {
    /// KEDA is paused: it keeps the workload at `replicas`, or as it was.
    KedaPaused {
        /// The number of Pods it is held at, when the annotation says one.
        replicas: Option<u32>,
    },
    /// KEDA is told not to add Pods.
    KedaPausedOut,
    /// The ScaledObject is not ready.
    KedaNotReady,
    /// Triggers of KEDA fail: their places in [`KedaHop::triggers`] (empty: the cluster does
    /// not say which).
    TriggersFail {
        /// [`TriggerHop::index`] of each.
        indexes: Vec<u32>,
    },
    /// The triggers failed for so long that KEDA holds a number of Pods set for that case.
    KedaFallback {
        /// `spec.fallback.replicas`.
        replicas: Option<u32>,
    },
    /// The workload does not exist.
    TargetMissing,
    /// The autoscaler cannot read the workload.
    TargetUnread,
    /// The selector of the workload cannot be used.
    SelectorInvalid,
    /// Other autoscalers look after the same Pods: this one does nothing.
    SharedPods {
        /// Their names, when the app could list them.
        others: Vec<String>,
    },
    /// The workload is at 0, which turns the autoscaler off.
    TurnedOff,
    /// The controller wrote nothing in the autoscaler yet.
    NoAnswer,
    /// A container has no request of the resource its percentage is counted on.
    RequestMissing {
        /// `cpu` or `memory`.
        resource: String,
        /// The container.
        container: String,
        /// The Pod the controller names.
        pod: Option<String>,
    },
    /// The API that serves the metric is absent or does not answer.
    MetricsApi {
        /// Its APIService (`v1beta1.metrics.k8s.io`).
        api: String,
        /// The APIService exists.
        exists: bool,
    },
    /// A metric could not be read.
    MetricUnread {
        /// Its name, when the cluster says it.
        metric: Option<String>,
    },
    /// The workload is at the maximum.
    AtMaximum {
        /// `spec.maxReplicas`.
        maximum: u32,
        /// How many Pods the metrics ask for, when it can be worked out.
        wants: Option<u32>,
    },
    /// `selectPolicy: Disabled`: it is told never to add Pods.
    ScaleUpOff,
    /// The policies let it add only so many Pods at once.
    HeldByPolicy,
    /// It waits for the metric to stay high before it adds Pods.
    HeldByWindow {
        /// The stabilization window.
        seconds: u32,
    },
    /// The cluster refuses the new number of Pods.
    UpdateRefused,
    /// The cluster refuses to create the Pods.
    CreationRefused {
        /// Why.
        refusal: Refusal,
    },
    /// The workload was created with `spec.paused`: it gets its first Pod once it is resumed.
    PausedFromStart,
    /// A StatefulSet creates its Pods one after another, and this one is not ready.
    WaitsForPod {
        /// The Pod.
        pod: ObjectKey,
    },
    /// Pods find no room on a Node.
    NoRoom {
        /// How many.
        pods: u32,
    },
}

/// Why the cluster refuses to create a Pod.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "by", rename_all = "snake_case")]
pub enum Refusal {
    /// A ResourceQuota is used up.
    Quota {
        /// Its name.
        quota: String,
        /// What is short.
        lines: Vec<QuotaLine>,
    },
    /// A ResourceQuota wants each container to say what it asks for.
    QuotaNeeds {
        /// Its name.
        quota: String,
        /// What has to be set (`limits.cpu`).
        fields: Vec<String>,
    },
    /// A LimitRange.
    LimitRange,
    /// The Pod Security level of the Namespace.
    PodSecurity {
        /// The level (`restricted`).
        level: String,
    },
    /// An admission webhook.
    Webhook {
        /// Its name.
        name: String,
        /// The rules it applied, when it is that of Kyverno or of Gatekeeper.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        rules: Vec<NamedRule>,
    },
    /// The ServiceAccount of the Pods does not exist.
    ServiceAccount {
        /// Its name.
        name: String,
    },
    /// Something else: the message says it.
    Other,
}

/// One resource of a ResourceQuota that is short, as the cluster writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuotaLine {
    /// `requests.cpu`, `pods`.
    pub resource: String,
    /// What the Pod asks for.
    pub requested: String,
    /// What is used already.
    pub used: String,
    /// The most allowed.
    pub limited: String,
}

/// The object of KEDA.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KedaHop {
    /// The ScaledObject or the ScaledJob.
    pub key: ObjectKey,
    /// How it was read ([`ChainRead::Listed`]: the cluster answered).
    pub read: ChainRead,
    /// Its `Ready` condition; `None`: it says nothing, or `Unknown`.
    pub ready: Option<bool>,
    /// Its `Active` condition: a trigger sees something to do.
    pub active: Option<bool>,
    /// What an annotation stops.
    pub paused: Option<KedaPause>,
    /// It is in fallback: the triggers failed for too long.
    pub fallback: bool,
    /// The fewest Pods (`minReplicaCount`).
    pub minimum: u32,
    /// The most Pods, or Jobs (`maxReplicaCount`).
    pub maximum: u32,
    /// The Pods kept while nothing is to do (`idleReplicaCount`).
    pub idle: Option<u32>,
    /// Its triggers, at most [`MAX_TRIGGERS`].
    pub triggers: Vec<TriggerHop>,
    /// How many more it has.
    pub more_triggers: u32,
    /// The name of the autoscaler it owns, when it says it.
    pub autoscaler: Option<String>,
}

/// What an annotation of KEDA stops.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KedaPause {
    /// Everything; the workload is held at a number, or as it was.
    Whole {
        /// `paused-replicas`.
        replicas: Option<u32>,
    },
    /// The scale-up only.
    Out,
    /// The scale-down only.
    In,
}

/// One trigger of KEDA: never its metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TriggerHop {
    /// Its place in `spec.triggers`, from 0.
    pub index: u32,
    /// Its type (`rabbitmq`).
    pub kind: String,
    /// Its name, when it has one.
    pub name: Option<String>,
    /// The TriggerAuthentication it names, when it names one.
    pub authentication: Option<String>,
    /// Its failures in a row, when KEDA says that it fails.
    pub failures: Option<u32>,
}

/// The HorizontalPodAutoscaler.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoscalerHop {
    /// Its key.
    pub key: ObjectKey,
    /// `spec.minReplicas`.
    pub minimum: u32,
    /// `spec.maxReplicas`.
    pub maximum: u32,
    /// `status.currentReplicas`.
    pub current: u32,
    /// `status.desiredReplicas`.
    pub desired: u32,
    /// `status.lastScaleTime`.
    pub last_scale_at: Option<UnixMillis>,
    /// Its metrics, at most [`MAX_METRICS`].
    pub metrics: Vec<MetricHop>,
    /// How many more it has.
    pub more_metrics: u32,
    /// How it adds Pods.
    pub up: Pace,
    /// How it removes them.
    pub down: Pace,
}

/// Where a metric comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MetricSource {
    /// The CPU or the memory of the Pods.
    Resource,
    /// The CPU or the memory of one container.
    Container,
    /// A metric of each Pod.
    Pods,
    /// A metric of another object.
    Object,
    /// A metric from outside of the cluster.
    External,
}

/// One number of a metric.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Amount {
    /// Of the requests of the Pods.
    Percent(u32),
    /// As the cluster writes it (`250m`, `12`).
    Quantity(String),
}

/// One metric of the autoscaler.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetricHop {
    /// Where it comes from.
    pub source: MetricSource,
    /// Its name (`cpu`).
    pub name: String,
    /// The container it is about, for [`MetricSource::Container`].
    pub container: Option<String>,
    /// What it is aimed at.
    pub target: Option<Amount>,
    /// What it is now; `None`: it could not be read.
    pub now: Option<Amount>,
    /// Both are an average over the Pods.
    pub per_pod: bool,
    /// `now` in thousandths of `target`.
    pub ratio_permille: Option<u32>,
    /// How many Pods it asks for, before the bounds and the pace.
    pub wants: Option<u32>,
}

/// How an autoscaler goes in one direction (`spec.behavior`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pace {
    /// `stabilizationWindowSeconds`.
    pub window_seconds: u32,
    /// `selectPolicy: Disabled`.
    pub off: bool,
    /// What it may change at once.
    pub policies: Vec<PacePolicy>,
    /// Below this gap to the target nothing changes, in thousandths.
    pub tolerance_permille: u32,
}

/// One policy of a [`Pace`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PacePolicy {
    /// The value is a percentage; else a number of Pods.
    pub percent: bool,
    /// `value`.
    pub value: u32,
    /// `periodSeconds`.
    pub period_seconds: u32,
}

/// The workload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetHop {
    /// Its key; `None` when the cluster does not serve its kind.
    pub key: Option<ObjectKey>,
    /// `Deployment`.
    pub kind_name: String,
    /// Its name.
    pub name: String,
    /// How it was read ([`ChainRead::Listed`]: the cluster answered).
    pub read: ChainRead,
    /// Whether it exists, once the cluster answered.
    pub exists: bool,
    /// The Pods it wants (`spec.replicas`).
    pub wanted: u32,
    /// The Pods it has (`status.replicas`).
    pub created: u32,
    /// Those that are ready.
    pub ready: u32,
    /// `spec.paused`: a Deployment that has a version still scales while it is paused, so this
    /// is only said ([`BlockKind::PausedFromStart`] otherwise).
    pub paused: bool,
}

/// The Pods that wait for room on a Node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoomHop {
    /// Their keys, the one that waits for the longest first, at most [`MAX_WAITING_PODS`].
    pub pods: Vec<ObjectKey>,
    /// How many there are.
    pub count: u32,
    /// Since when the first one waits.
    pub since: Option<UnixMillis>,
    /// What the scheduler says of the first one, word for word.
    pub message: Option<String>,
    /// How many Nodes the scheduler looked at.
    pub nodes: Option<u32>,
    /// Why they are of no use, the most frequent first.
    pub reasons: Vec<NodeReason>,
    /// Whether something adds a Node.
    pub new_nodes: NewNodes,
    /// The groups of Nodes something can add to, at most [`MAX_NODE_GROUPS`].
    pub groups: Vec<NodeGroup>,
}

/// One reason why Nodes are of no use to a Pod.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeReason {
    /// How many Nodes, or groups of Nodes; `None` when the reason is about the Pod itself.
    pub count: Option<u32>,
    /// Which one.
    pub why: NodeCause,
    /// What goes with it: the taint, the resource, or the text of [`NodeCause::Other`].
    pub detail: Option<String>,
}

/// Why a Node, or a group of Nodes, is of no use to a Pod.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeCause {
    /// Not enough CPU left.
    Cpu,
    /// Not enough memory left.
    Memory,
    /// Not enough of another resource ([`NodeReason::detail`]).
    Resource,
    /// It has its most Pods.
    Pods,
    /// A taint the Pod does not tolerate ([`NodeReason::detail`]).
    Taint,
    /// It does not match the node selector or the node affinity of the Pod.
    NodeAffinity,
    /// It does not match the affinity between Pods.
    PodAffinity,
    /// The anti-affinity between Pods keeps the Pod away.
    PodAntiAffinity,
    /// The spread of the Pods (`topologySpreadConstraints`).
    Spread,
    /// It is cordoned.
    Cordoned,
    /// The volume of the Pod is in another zone.
    VolumeZone,
    /// No volume there can be bound to the claim of the Pod.
    VolumeMissing,
    /// It has its most volumes.
    VolumeLimit,
    /// The claim of the Pod is not ready.
    Claim,
    /// The port of the host is taken.
    Port,
    /// The group is at its largest.
    GroupMaximum,
    /// The last try to add a Node to the group failed: it waits before the next one.
    GroupBackoff,
    /// The group is not ready.
    GroupNotReady,
    /// The limit of the whole cluster is reached.
    ClusterLimit,
    /// Another one: [`NodeReason::detail`] has its text.
    Other,
}

/// What adds Nodes to the cluster.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeScaler {
    /// The cluster-autoscaler.
    ClusterAutoscaler,
    /// Karpenter.
    Karpenter,
}

/// Whether something adds a Node for the Pods that wait.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "answer", rename_all = "snake_case")]
pub enum NewNodes {
    /// A Node is on its way.
    Coming {
        /// What adds it.
        by: NodeScaler,
        /// Its NodeClaim, or its group, when it is known.
        name: Option<String>,
    },
    /// A Node was asked for and does not arrive.
    Stuck {
        /// What adds it.
        by: NodeScaler,
        /// Its NodeClaim, when it has one.
        claim: Option<ObjectKey>,
        /// Where it stops.
        step: NodeStep,
        /// What the cluster says of it.
        said: Option<Said>,
    },
    /// It was asked, and no Node will be added for this Pod.
    Refused {
        /// What adds Nodes.
        by: NodeScaler,
        /// Why, for each group of Nodes.
        reasons: Vec<NodeReason>,
        /// What it says, word for word.
        said: Option<Said>,
    },
    /// Every group of Nodes is at its limit ([`RoomHop::groups`]).
    Full {
        /// What adds Nodes.
        by: NodeScaler,
    },
    /// There is one, and it says nothing of this Pod.
    Silent {
        /// Which one.
        by: NodeScaler,
    },
    /// The app sees none. A managed cluster can hide the one it has.
    NotSeen,
    /// What would tell it could not be read.
    Unread,
}

/// Where a Node that was asked for stops.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeStep {
    /// The machine is not launched.
    Launch,
    /// The machine runs and did not join the cluster.
    Register,
    /// The Node is there and not ready for Pods.
    Initialize,
}

/// A group of Nodes something can add to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeGroup {
    /// Its name: a NodePool, or the name of the group in the cluster-autoscaler.
    pub name: String,
    /// The NodePool.
    pub key: Option<ObjectKey>,
    /// It can take no more Nodes.
    pub full: bool,
    /// Its Nodes, when it says them.
    pub nodes: Option<u32>,
    /// The most it may have, when it says it.
    pub maximum: Option<u32>,
    /// Its limits, for a NodePool.
    pub limits: Vec<GroupLimit>,
    /// What is wrong with it.
    pub said: Option<Said>,
}

/// One limit of a NodePool, as the cluster writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupLimit {
    /// `cpu`.
    pub resource: String,
    /// What its Nodes add up to.
    pub used: String,
    /// The most it may have.
    pub limit: String,
}

/// Why an autoscaler does not remove Pods while a metric is well under its target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "why", rename_all = "snake_case")]
pub enum DownNote {
    /// It is at its minimum.
    AtMinimum {
        /// `spec.minReplicas`.
        minimum: u32,
    },
    /// `selectPolicy: Disabled`, or KEDA is told so.
    Off,
    /// It waits for the metric to stay low.
    Window {
        /// The stabilization window.
        seconds: u32,
    },
    /// One Pod fewer would be too few: the number is rounded up.
    Rounds,
}
