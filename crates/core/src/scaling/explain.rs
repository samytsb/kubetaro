//! From what was read to the step that blocks. See the rules of [`super`].

use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Bound;

use kd_api::deletion::Said;
use kd_api::freshness::Freshness;
use kd_api::resources::cert_manager::ChainRead;
use kd_api::scaling::{
    BlockGravity, BlockKind, DownNote, KedaPause, MAX_WAITING_PODS, NewNodes, NodeCause,
    NodeScaler, NodeStep, RoadStep, RoomHop, Scaling, ScalingBlock, Step, StepState, Verdict,
    may_scale, scaled_jobs,
};
use kd_api::{Kind, ObjectKey, UnixMillis};

use super::autoscaler::AutoscalerFacts;
use super::groups::Claim;
use super::keda::KedaFacts;
use super::read::{KarpenterEvent, RoomFacts, ScalingFacts, TargetFacts, add_cut};
use super::says;
use crate::argo_rollout::rollout_of;
use crate::issues::{deployment_of, issue_message};
use crate::model::condition::ConditionStatus;
use crate::model::pod::PodPhase;
use crate::model::{Pod, State};
use crate::reach::count;

/// How long the cluster-autoscaler gives a Node to join (`--max-node-provision-time`), and
/// Karpenter a NodeClaim: past it, the Node is not on its way any more.
const NODE_IS_LATE_MS: i64 = 15 * 60 * 1_000;

/// How long a NodeClaim may take to be launched before it is said to be stuck there.
const LAUNCH_IS_LATE_MS: i64 = 5 * 60 * 1_000;

/// How long new Pods take to be created: past it, they are missing.
const CREATION_MS: i64 = 2 * 60 * 1_000;

/// Under this share of its target, a metric asks for fewer Pods: the app says why there are
/// still as many.
const WELL_UNDER_PERMILLE: u32 = 900;

/// A Pod that waits for room on a Node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitingPod {
    /// Its key.
    pub key: ObjectKey,
    /// Its uid.
    pub uid: String,
}

struct Waiting<'s> {
    key: ObjectKey,
    pod: &'s Pod,
    since: Option<UnixMillis>,
    message: Option<&'s str>,
}

/// The Pods of the road that wait for room, the one that waits for the longest first.
fn waiting<'s>(facts: &ScalingFacts, state: &'s State) -> Vec<Waiting<'s>> {
    let mut found: Vec<Waiting<'s>> = pods(facts, state)
        .into_iter()
        .filter_map(|(key, pod)| {
            let scheduled = pod.condition("PodScheduled")?;
            let waits = pod.phase == Some(PodPhase::Pending)
                && pod.meta.deleted_at.is_none()
                && scheduled.status == ConditionStatus::False
                && scheduled.reason.as_deref() == Some("Unschedulable");
            waits.then(|| Waiting {
                key: key.clone(),
                pod,
                since: scheduled
                    .last_transition_at
                    .or(Some(pod.meta.created_at).filter(|at| *at > 0)),
                message: scheduled.message.as_ref().map(|message| message.as_str()),
            })
        })
        .collect();
    found.sort_by_key(|waiting| waiting.since.unwrap_or(UnixMillis::MAX));
    found
}

/// The Pods of the workload of the road, or the Pod it starts from.
fn pods<'s>(facts: &ScalingFacts, state: &'s State) -> Vec<(&'s ObjectKey, &'s Pod)> {
    if facts.start.kind == Kind::Pod {
        return state.pods.get_key_value(&facts.start).into_iter().collect();
    }
    let Some(target) = &facts.target else {
        return Vec::new();
    };
    let namespace = facts.start.namespace.as_deref().unwrap_or_default();
    let from = ObjectKey::namespaced(Kind::Pod, namespace, "");
    state
        .pods
        .range((Bound::Included(from), Bound::Unbounded))
        .take_while(|(key, _)| key.namespace.as_deref() == Some(namespace))
        .filter(|(_, pod)| is_owned(pod, &target.hop.kind_name, &target.hop.name))
        .collect()
}

/// Whether `pod` is one of the workload `name`: its own, or one of its ReplicaSets. A
/// Deployment and a Rollout can have the same name.
fn is_owned(pod: &Pod, kind_name: &str, name: &str) -> bool {
    pod.meta.owner_references.iter().any(|owner| {
        let owned_by = owner.name.as_str();
        match (kind_name, owner.kind.as_str()) {
            ("Deployment", "ReplicaSet") => deployment_of(owned_by, pod) == Some(name),
            ("Rollout", "ReplicaSet") => rollout_of(owned_by, pod) == Some(name),
            (_, kind) => kind == kind_name && owned_by == name,
        }
    })
}

/// The Pod to ask about: the one that waits for room for the longest. Its Events say whether
/// something adds a Node.
pub fn waiting_pod(facts: &ScalingFacts, state: &State) -> Option<WaitingPod> {
    waiting(facts, state).first().map(|waiting| WaitingPod {
        key: waiting.key.clone(),
        uid: waiting.pod.meta.uid.to_string(),
    })
}

/// What the Pods of the road say, as a number that changes when the road has to be explained
/// again.
pub fn waiting_mark(facts: &ScalingFacts, state: &State) -> u64 {
    let mut hasher = DefaultHasher::new();
    for waiting in waiting(facts, state) {
        waiting.key.name.hash(&mut hasher);
        waiting.since.hash(&mut hasher);
        waiting.message.hash(&mut hasher);
    }
    let pods = pods(facts, state);
    pods.len().hash(&mut hasher);
    pods.iter()
        .filter(|(_, pod)| pod.is_ready())
        .count()
        .hash(&mut hasher);
    matches!(freshness(facts, state), Freshness::Live).hash(&mut hasher);
    hasher.finish()
}

fn freshness(facts: &ScalingFacts, state: &State) -> Freshness {
    state.freshness_for(Kind::Pod, facts.start.namespace.as_deref())
}

/// Puts together what was read ([`super::read`], [`super::read_room`]) and the Pods of
/// `state`. `None`: there is nothing to follow (no autoscaler drives the workload and it lacks
/// no Pod, or the Pod does not wait for room).
pub fn explain(
    facts: &ScalingFacts,
    room: Option<&RoomFacts>,
    state: &State,
    now: UnixMillis,
) -> Option<Scaling> {
    let pods_are_live = matches!(freshness(facts, state), Freshness::Live);
    let room_hop = room_hop(facts, room, state, now);
    let mut found = Found {
        facts,
        blocks: Vec::new(),
        is_idle: is_idle(facts),
    };
    if let Some(keda) = &facts.keda {
        found.keda(keda);
    }
    if let Some(scaler) = &facts.autoscaler {
        found.target(scaler);
        found.metric(scaler);
        found.count(scaler);
        found.bounds(scaler);
        found.pace(scaler);
    }
    if let Some(target) = &facts.target {
        found.create(target, state, pods_are_live);
    }
    if let Some(room) = &room_hop {
        found.room(room, pods_are_live);
    }
    let mut blocks = found.blocks;
    // What is proven before a lead; what is broken, then what is limited, then what somebody
    // chose; the sort is stable, and the blocks were found in the order of the road.
    blocks.sort_by_key(|block| (!block.was_proven(), block.gravity));
    let is_driven = facts.keda.is_some() || facts.autoscaler.is_some();
    // Pods are missing, and why can be in what was not read: a list, or a part of one.
    let is_open = (facts.target.as_ref())
        .is_some_and(|target| is_short(target) && (target.unsaid || !facts.cut.is_empty()));
    if blocks.is_empty()
        && !is_driven
        && !is_open
        && (facts.start.kind == Kind::Pod || may_scale(facts.start.kind))
    {
        return None;
    }
    let mut unread = facts.unread.clone();
    let mut cut = facts.cut.clone();
    if let Some(room) = room {
        for read in &room.unread {
            if !unread.contains(read) {
                unread.push(read.clone());
            }
        }
        for list in &room.cut {
            add_cut(&mut cut, Some(list.clone()));
        }
    }
    let is_whole = unread.is_empty() && cut.is_empty();
    let verdict = verdict(facts, &blocks, is_whole, now);
    let road = road(facts, &blocks, verdict, pods_are_live);
    let down = facts
        .autoscaler
        .as_ref()
        .and_then(|scaler| down(facts, scaler));
    Some(Scaling {
        start: facts.start.clone(),
        read_at: now,
        keda: facts.keda.as_ref().map(|keda| keda.hop.clone()),
        autoscaler: facts.autoscaler.as_ref().map(|scaler| scaler.hop.clone()),
        target: facts.target.as_ref().map(|target| target.hop.clone()),
        room: room_hop,
        verdict,
        blocks,
        road,
        down,
        unread,
        cut,
    })
}

/// Whether the workload lacks Pods.
fn is_short(target: &TargetFacts) -> bool {
    target.hop.wanted > target.hop.created
}

/// KEDA sees nothing to do, and holds the workload at its lowest: the autoscaler is off, as
/// it should be.
fn is_idle(facts: &ScalingFacts) -> bool {
    let is_low = |keda: &KedaFacts| {
        let lowest = keda.hop.idle.unwrap_or(keda.hop.minimum);
        facts
            .target
            .as_ref()
            .is_none_or(|target| target.hop.wanted <= lowest)
    };
    facts.keda.as_ref().is_some_and(|keda| {
        keda.hop.active == Some(false) && keda.hop.paused.is_none() && is_low(keda)
    })
}

/// The blocks, as they are found along the road.
struct Found<'f> {
    facts: &'f ScalingFacts,
    blocks: Vec<ScalingBlock>,
    is_idle: bool,
}

impl Found<'_> {
    fn add(
        &mut self,
        step: Step,
        gravity: BlockGravity,
        certain: bool,
        what: BlockKind,
        said: Option<&Said>,
    ) {
        self.blocks.push(ScalingBlock {
            step,
            what,
            gravity,
            certain,
            said: said.cloned(),
        });
    }

    fn keda(&mut self, keda: &KedaFacts) {
        use BlockGravity::{Broken, Choice};
        let step = Step::Keda;
        match keda.hop.paused {
            Some(KedaPause::Whole { replicas }) => {
                self.add(step, Choice, true, BlockKind::KedaPaused { replicas }, None);
                // Nothing of what follows counts while it is paused.
                return;
            }
            Some(KedaPause::Out) => self.add(step, Choice, true, BlockKind::KedaPausedOut, None),
            Some(KedaPause::In) | None => {}
        }
        let indexes = keda.failing();
        let said = keda.event.as_ref().or(keda.said.as_ref());
        if !indexes.is_empty() {
            // One that fails does not stop the others: only the condition says that all do.
            let certain = keda.hop.ready == Some(false) || keda.hop.fallback;
            self.add(
                step,
                Broken,
                certain,
                BlockKind::TriggersFail { indexes },
                said,
            );
        } else if keda.hop.ready == Some(false) {
            self.add(step, Broken, true, BlockKind::KedaNotReady, said);
        }
        if keda.hop.fallback {
            let replicas = keda.fallback_replicas;
            self.add(
                step,
                Broken,
                true,
                BlockKind::KedaFallback { replicas },
                None,
            );
        }
    }

    fn target(&mut self, scaler: &AutoscalerFacts) {
        use BlockGravity::{Broken, Choice};
        let step = Step::Target;
        let able = scaler.condition("AbleToScale");
        let unread =
            able.filter(|able| able.status == Some(false) && able.said.reason == "FailedGetScale");
        let is_absent = self
            .facts
            .target
            .as_ref()
            .is_some_and(|target| target.hop.read == ChainRead::Listed && !target.hop.exists);
        if is_absent {
            let said = unread.map(|able| &able.said);
            self.add(step, Broken, true, BlockKind::TargetMissing, said);
            return;
        }
        if let Some(able) = unread {
            self.add(
                step,
                Broken,
                true,
                BlockKind::TargetUnread,
                Some(&able.said),
            );
            return;
        }
        let others = || self.facts.others.clone();
        let active = scaler
            .condition("ScalingActive")
            .filter(|active| active.status == Some(false));
        let reason = active.map(|active| active.said.reason.as_str());
        let said = active.map(|active| &active.said);
        match reason {
            Some("InvalidSelector") => {
                self.add(step, Broken, true, BlockKind::SelectorInvalid, said);
            }
            Some("AmbiguousSelector") => {
                let others = others();
                self.add(step, Broken, true, BlockKind::SharedPods { others }, said);
            }
            Some("ScalingDisabled") if !self.is_idle => {
                self.add(step, Choice, true, BlockKind::TurnedOff, said);
            }
            _ if !self.facts.others.is_empty() => {
                let others = others();
                self.add(step, Broken, false, BlockKind::SharedPods { others }, None);
            }
            _ => {}
        }
    }

    fn metric(&mut self, scaler: &AutoscalerFacts) {
        use BlockGravity::Broken;
        let step = Step::Metric;
        // The trigger of KEDA that fails says it better.
        let is_known = self.blocks.iter().any(|block| {
            block.step == Step::Keda && matches!(block.what, BlockKind::TriggersFail { .. })
        });
        let Some(active) = scaler.condition("ScalingActive") else {
            return;
        };
        let reads_none = active.status == Some(false)
            && (active.said.reason.starts_with("FailedGet")
                || active.said.reason == "InvalidMetricSourceType");
        if reads_none && !is_known {
            let api = self
                .facts
                .api
                .as_ref()
                .filter(|api| !api.exists || api.said.is_some());
            let (what, said) = match (&active.missing, api) {
                (Some(missing), _) => (
                    BlockKind::RequestMissing {
                        resource: missing.resource.clone(),
                        container: missing.container.clone(),
                        pod: missing.pod.clone(),
                    },
                    &active.said,
                ),
                (None, Some(api)) => (
                    BlockKind::MetricsApi {
                        api: api.name.clone(),
                        exists: api.exists,
                    },
                    api.said.as_ref().unwrap_or(&active.said),
                ),
                (None, None) => {
                    let mut unread = scaler.hop.metrics.iter().filter(|hop| hop.now.is_none());
                    let metric = unread.next().map(|hop| hop.name.clone());
                    // With two of them, nothing says which one the message is about.
                    let metric = metric.filter(|_| unread.next().is_none());
                    (BlockKind::MetricUnread { metric }, &active.said)
                }
            };
            self.add(step, Broken, true, what, Some(said));
        }
        if active.status == Some(true) && !is_known {
            // One that is not read stops nothing on its own: the others can add Pods.
            let unread = scaler.hop.metrics.iter().find(|hop| hop.now.is_none());
            if let Some(hop) = unread {
                let metric = Some(hop.name.clone());
                self.add(
                    step,
                    Broken,
                    false,
                    BlockKind::MetricUnread { metric },
                    None,
                );
            }
        }
    }

    fn count(&mut self, scaler: &AutoscalerFacts) {
        if scaler.conditions.is_empty() {
            self.add(
                Step::Count,
                BlockGravity::Limit,
                false,
                BlockKind::NoAnswer,
                None,
            );
        }
    }

    fn bounds(&mut self, scaler: &AutoscalerFacts) {
        let limited = limited_by(scaler, "TooManyReplicas");
        if let Some(said) = limited {
            let maximum = scaler.hop.maximum;
            let wants = most_wanted(scaler).filter(|wants| *wants > maximum);
            self.add(
                Step::Bounds,
                BlockGravity::Limit,
                true,
                BlockKind::AtMaximum { maximum, wants },
                Some(said),
            );
        }
    }

    fn pace(&mut self, scaler: &AutoscalerFacts) {
        use BlockGravity::Limit;
        let step = Step::Pace;
        let hop = &scaler.hop;
        let wants_more = most_wanted(scaler).is_some_and(|wants| wants > hop.current);
        let paused = self
            .facts
            .keda
            .as_ref()
            .is_some_and(|keda| keda.hop.paused == Some(KedaPause::Out));
        if hop.up.off {
            // KEDA writes it itself when it is paused: said there already.
            if wants_more && !paused {
                self.add(step, Limit, true, BlockKind::ScaleUpOff, None);
            }
            return;
        }
        if let Some(said) = limited_by(scaler, "ScaleUpLimit") {
            self.add(step, Limit, true, BlockKind::HeldByPolicy, Some(said));
        }
        let able = scaler.condition("AbleToScale");
        if let Some(able) = able.filter(|able| able.said.reason == "ScaleUpStabilized") {
            let seconds = hop.up.window_seconds;
            let what = BlockKind::HeldByWindow { seconds };
            self.add(step, Limit, true, what, Some(&able.said));
        }
    }

    fn create(&mut self, target: &TargetFacts, state: &State, pods_are_live: bool) {
        use BlockGravity::{Broken, Choice, Limit};
        let step = Step::Create;
        let able = self
            .facts
            .autoscaler
            .as_ref()
            .and_then(|scaler| scaler.condition("AbleToScale"))
            .filter(|able| able.status == Some(false) && able.said.reason == "FailedUpdateScale");
        if let Some(able) = able {
            self.add(
                step,
                Broken,
                true,
                BlockKind::UpdateRefused,
                Some(&able.said),
            );
        }
        if target.hop.wanted <= target.hop.created {
            return;
        }
        if target.never_started {
            self.add(step, Choice, true, BlockKind::PausedFromStart, None);
            return;
        }
        if let Some((refusal, said)) = &target.refusal {
            let refusal = refusal.clone();
            self.add(
                step,
                Broken,
                true,
                BlockKind::CreationRefused { refusal },
                Some(said),
            );
            return;
        }
        if !target.ordered {
            return;
        }
        // The first Pod that is not ready holds the next ones; one without room is said on
        // its own.
        let mut pods = pods(self.facts, state);
        pods.sort_by_key(|(key, _)| ordinal(&key.name));
        let first = pods
            .into_iter()
            .find(|(_, pod)| !pod.is_ready())
            .filter(|(_, pod)| pod.node_name.is_some());
        if let Some((key, _)) = first {
            let what = BlockKind::WaitsForPod { pod: key.clone() };
            self.add(step, Limit, pods_are_live, what, None);
        }
    }

    fn room(&mut self, room: &RoomHop, pods_are_live: bool) {
        let gravity = match room.new_nodes {
            NewNodes::Coming { .. } => BlockGravity::Limit,
            _ => BlockGravity::Broken,
        };
        self.add(
            Step::Room,
            gravity,
            pods_are_live,
            BlockKind::NoRoom { pods: room.count },
            None,
        );
    }
}

/// `web-12`: 12.
fn ordinal(name: &str) -> u32 {
    name.rsplit_once('-')
        .and_then(|(_, ordinal)| ordinal.parse().ok())
        .unwrap_or(u32::MAX)
}

/// What the condition `ScalingLimited` says when it is `True` for `reason`.
fn limited_by<'f>(scaler: &'f AutoscalerFacts, reason: &str) -> Option<&'f Said> {
    scaler
        .condition("ScalingLimited")
        .filter(|limited| limited.status == Some(true) && limited.said.reason == reason)
        .map(|limited| &limited.said)
}

/// How many Pods the metric that asks for the most asks for.
fn most_wanted(scaler: &AutoscalerFacts) -> Option<u32> {
    scaler.hop.metrics.iter().filter_map(|hop| hop.wants).max()
}

/// The Pods that wait for room, and whether something adds a Node.
fn room_hop(
    facts: &ScalingFacts,
    room: Option<&RoomFacts>,
    state: &State,
    now: UnixMillis,
) -> Option<RoomHop> {
    let waiting = waiting(facts, state);
    let first = waiting.first()?;
    let said = first.message.map(says::no_node).unwrap_or_default();
    let new_nodes = room.map_or(NewNodes::Unread, |room| new_nodes(room, now));
    Some(RoomHop {
        pods: waiting
            .iter()
            .take(MAX_WAITING_PODS)
            .map(|waiting| waiting.key.clone())
            .collect(),
        count: count(waiting.len()),
        since: first.since,
        message: first.message.and_then(issue_message),
        nodes: said.nodes,
        reasons: said.reasons,
        new_nodes,
        groups: room.map(|room| room.groups.clone()).unwrap_or_default(),
    })
}

fn is_late(at: Option<UnixMillis>, after: i64, now: UnixMillis) -> bool {
    at.is_some_and(|at| now.saturating_sub(at) > after)
}

/// Whether everything about the room was read, to its end.
fn is_whole(room: &RoomFacts) -> bool {
    room.unread.is_empty() && room.cut.is_empty()
}

/// Whether something adds a Node for the Pod that was asked about.
fn new_nodes(room: &RoomFacts, now: UnixMillis) -> NewNodes {
    // Both can run in one cluster: the one that spoke last of this Pod.
    let karpenter_is_newer = room.karpenter.as_ref().is_some_and(|karpenter| {
        room.autoscaler
            .as_ref()
            .is_none_or(|autoscaler| karpenter.said.at >= autoscaler.said.at)
    });
    if karpenter_is_newer || (room.has_karpenter && room.autoscaler.is_none()) {
        return by_karpenter(room, now);
    }
    let by = NodeScaler::ClusterAutoscaler;
    let Some(event) = &room.autoscaler else {
        return match (is_whole(room), room.has_status) {
            // One of the two that would have shown it was refused, or read in part.
            (false, _) => NewNodes::Unread,
            (true, true) => NewNodes::Silent { by },
            (true, false) => NewNodes::NotSeen,
        };
    };
    if event.adds {
        let stops = event.group.as_ref().and_then(|name| {
            let group = room.groups.iter().find(|group| &group.name == name)?;
            group.said.clone()
        });
        if stops.is_some() || is_late(event.said.at, NODE_IS_LATE_MS, now) {
            return NewNodes::Stuck {
                by,
                claim: None,
                step: NodeStep::Launch,
                said: stops,
            };
        }
        return NewNodes::Coming {
            by,
            name: event.group.clone(),
        };
    }
    let is_full = !event.reasons.is_empty()
        && event.reasons.iter().all(|reason| {
            matches!(
                reason.why,
                NodeCause::GroupMaximum | NodeCause::ClusterLimit
            )
        });
    if is_full {
        return NewNodes::Full { by };
    }
    NewNodes::Refused {
        by,
        reasons: event.reasons.clone(),
        said: Some(event.said.clone()),
    }
}

fn by_karpenter(room: &RoomFacts, now: UnixMillis) -> NewNodes {
    let by = NodeScaler::Karpenter;
    let Some(event) = &room.karpenter else {
        return match (room.all_full, is_whole(room)) {
            (true, _) => NewNodes::Full { by },
            (false, true) => NewNodes::Silent { by },
            (false, false) => NewNodes::Unread,
        };
    };
    match &event.what {
        KarpenterEvent::Refused { full: true } => NewNodes::Full { by },
        KarpenterEvent::Refused { full: false } => NewNodes::Refused {
            by,
            reasons: Vec::new(),
            said: Some(event.said.clone()),
        },
        KarpenterEvent::NoCapacity => NewNodes::Stuck {
            by,
            claim: None,
            step: NodeStep::Launch,
            said: Some(event.said.clone()),
        },
        KarpenterEvent::Nominated(name) => {
            let claim = name
                .as_ref()
                .and_then(|name| room.claims.iter().find(|claim| &claim.name == name));
            match claim.and_then(|claim| stuck(claim, now)) {
                Some(stuck) => stuck,
                None => NewNodes::Coming {
                    by,
                    name: name.clone(),
                },
            }
        }
    }
}

/// The step a NodeClaim does not pass, once it says that it failed or takes too long.
fn stuck(claim: &Claim, now: UnixMillis) -> Option<NewNodes> {
    let step = claim.step?;
    let has_failed = step == NodeStep::Launch
        && claim
            .said
            .as_ref()
            .is_some_and(|said| said.reason.contains("Failed"));
    let after = match step {
        NodeStep::Launch => LAUNCH_IS_LATE_MS,
        // Karpenter removes a machine that did not join after 15 minutes: a third of it is
        // already more than a Node takes.
        NodeStep::Register | NodeStep::Initialize => NODE_IS_LATE_MS / 3,
    };
    (has_failed || is_late(claim.created_at, after, now)).then(|| NewNodes::Stuck {
        by: NodeScaler::Karpenter,
        claim: Some(ObjectKey::cluster(
            Kind::Resource(kd_api::scaling::node_claims()),
            &claim.name,
        )),
        step,
        said: claim.said.clone(),
    })
}

/// What the road comes to.
fn verdict(
    facts: &ScalingFacts,
    blocks: &[ScalingBlock],
    is_whole: bool,
    now: UnixMillis,
) -> Verdict {
    if !blocks.is_empty() {
        return Verdict::Blocked;
    }
    if is_idle(facts) {
        return Verdict::Idle;
    }
    let unexplained = if is_whole {
        Verdict::Unexplained
    } else {
        Verdict::NotKnown
    };
    let Some(scaler) = &facts.autoscaler else {
        return match facts.start.kind {
            // Its triggers work, and it creates Jobs, not Pods of a workload.
            Kind::Resource(id) if id == scaled_jobs() && is_whole => Verdict::Enough,
            _ => unexplained,
        };
    };
    let hop = &scaler.hop;
    let is_short = facts.target.as_ref().is_some_and(is_short);
    let asks_more = facts
        .target
        .as_ref()
        .filter(|target| target.hop.exists)
        .is_some_and(|target| hop.desired > target.hop.wanted);
    if is_short || asks_more {
        return if is_late(hop.last_scale_at, CREATION_MS, now) || hop.last_scale_at.is_none() {
            unexplained
        } else {
            Verdict::Growing
        };
    }
    let ratios: Option<Vec<u32>> = hop.metrics.iter().map(|hop| hop.ratio_permille).collect();
    match ratios.and_then(|ratios| ratios.into_iter().max()) {
        Some(highest) if highest <= 1_000 => Verdict::Enough,
        Some(highest) if highest <= 1_000 + hop.up.tolerance_permille => Verdict::Tolerated,
        _ => unexplained,
    }
}

/// The steps of the road, each as it stands.
fn road(
    facts: &ScalingFacts,
    blocks: &[ScalingBlock],
    verdict: Verdict,
    pods_are_live: bool,
) -> Vec<RoadStep> {
    let mut steps: Vec<Step> = Vec::new();
    if facts.keda.is_some() {
        steps.push(Step::Keda);
    }
    // KEDA has yet to make its autoscaler, or took it away for a pause: the steps are there, and
    // nothing goes through them. A ScaledJob drives no workload.
    if facts.autoscaler.is_some() || (facts.keda.is_some() && facts.target.is_some()) {
        steps.extend([
            Step::Target,
            Step::Metric,
            Step::Count,
            Step::Bounds,
            Step::Pace,
        ]);
    }
    if facts.target.is_some() {
        steps.push(Step::Create);
    }
    if facts.target.is_some() || facts.start.kind == Kind::Pod {
        steps.push(Step::Room);
    }
    let stops_at = blocks
        .iter()
        .filter(|block| stops_controller(block))
        .map(|block| block.step)
        .min();
    let is_refused = blocks
        .iter()
        .any(|block| matches!(block.what, BlockKind::CreationRefused { .. }));
    let has_none =
        (facts.target.as_ref()).is_some_and(|target| target.hop.exists && target.hop.created == 0);
    steps
        .into_iter()
        .map(|step| {
            let here = blocks.iter().filter(|block| block.step == step);
            let worst = here.map(|block| block.gravity).min();
            let state = match worst {
                Some(BlockGravity::Limit) if step == Step::Room => StepState::Waits,
                Some(_) => StepState::Blocks,
                // The Pods asked for before are created and placed all the same.
                // Without its autoscaler, KEDA still drives a workload that is there.
                None if step < Step::Create
                    && stops_at.is_some_and(|at| at < step)
                    && !(step == Step::Target && facts.autoscaler.is_none()) =>
                {
                    StepState::NotReached
                }
                // Nobody looks for a Node for a Pod that is refused before it exists, or that
                // nothing asks for.
                None if step == Step::Room && (is_refused || has_none) => StepState::NotReached,
                None => quiet(step, facts, verdict, pods_are_live),
            };
            RoadStep { step, state }
        })
        .collect()
}

/// Whether nothing of the autoscaler goes further than `block`.
fn stops_controller(block: &ScalingBlock) -> bool {
    block.certain
        && matches!(
            block.what,
            BlockKind::KedaPaused { .. }
                | BlockKind::TargetMissing
                | BlockKind::TargetUnread
                | BlockKind::SelectorInvalid
                | BlockKind::SharedPods { .. }
                | BlockKind::TurnedOff
                | BlockKind::RequestMissing { .. }
                | BlockKind::MetricsApi { .. }
                | BlockKind::MetricUnread { .. }
        )
}

/// How a step without a block stands.
fn quiet(step: Step, facts: &ScalingFacts, verdict: Verdict, pods_are_live: bool) -> StepState {
    let known = |is_known: bool| {
        if is_known {
            StepState::Passed
        } else {
            StepState::Unknown
        }
    };
    let status = |name: &str| {
        let scaler = facts.autoscaler.as_ref()?;
        scaler.condition(name)?.status
    };
    let says = |name: &str| status(name).is_some();
    // KEDA holds the workload at its lowest, or its autoscaler has no metric to count with.
    let is_off = verdict == Verdict::Idle || status("ScalingActive") == Some(false);
    match step {
        Step::Keda => known(
            facts
                .keda
                .as_ref()
                .is_some_and(|keda| keda.hop.read == ChainRead::Listed),
        ),
        Step::Target if facts.autoscaler.is_none() => known(
            facts
                .target
                .as_ref()
                .is_some_and(|target| target.hop.exists),
        ),
        // One that was not read may be there, and count.
        Step::Metric | Step::Count | Step::Bounds | Step::Pace if facts.autoscaler_unread => {
            StepState::Unknown
        }
        Step::Metric | Step::Count | Step::Bounds | Step::Pace if facts.autoscaler.is_none() => {
            StepState::NotReached
        }
        Step::Target => known(says("AbleToScale")),
        Step::Metric | Step::Count | Step::Bounds | Step::Pace if is_off => StepState::NotReached,
        Step::Metric | Step::Count => known(says("ScalingActive")),
        Step::Bounds | Step::Pace => known(says("ScalingLimited") || says("ScalingActive")),
        Step::Create => match &facts.target {
            Some(target) if !target.hop.exists => StepState::Unknown,
            Some(target) if is_short(target) => {
                if verdict == Verdict::Growing {
                    StepState::Waits
                } else {
                    StepState::Unknown
                }
            }
            _ => StepState::Passed,
        },
        Step::Room => {
            known(pods_are_live && facts.target.as_ref().is_none_or(|target| target.hop.exists))
        }
    }
}

/// Why the workload keeps Pods its metrics do not ask for.
fn down(facts: &ScalingFacts, scaler: &AutoscalerFacts) -> Option<DownNote> {
    let hop = &scaler.hop;
    let highest = hop
        .metrics
        .iter()
        .map(|metric| metric.ratio_permille)
        .collect::<Option<Vec<u32>>>()?
        .into_iter()
        .max()?;
    if highest >= WELL_UNDER_PERMILLE || hop.current == 0 || hop.desired < hop.current {
        return None;
    }
    if hop.current <= hop.minimum {
        return Some(DownNote::AtMinimum {
            minimum: hop.minimum,
        });
    }
    let paused = facts
        .keda
        .as_ref()
        .is_some_and(|keda| keda.hop.paused == Some(KedaPause::In));
    if hop.down.off || paused {
        return Some(DownNote::Off);
    }
    let able = scaler.condition("AbleToScale");
    if able.is_some_and(|able| able.said.reason == "ScaleDownStabilized") {
        return Some(DownNote::Window {
            seconds: hop.down.window_seconds,
        });
    }
    (most_wanted(scaler)? >= hop.current).then_some(DownNote::Rounds)
}
