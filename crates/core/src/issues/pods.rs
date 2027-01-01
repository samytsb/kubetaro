//! Failing Pods, grouped by controller owner and reason.
//!
//! - The reason of a Pod is the worst of its containers (init first): `CrashLoopBackOff`,
//!   then an image pull failure, then a start error (`CreateContainerConfigError` and the
//!   like), then a container that ended in `OOMKilled` or with an error; an evicted Pod
//!   is `Evicted`; a `Pending` Pod with `PodScheduled=False` (`Unschedulable`) is
//!   unschedulable. A Pod that is being deleted, or that succeeded, is not failing.
//! - A crash loop between two back-offs is still a crash loop: a restarted container that
//!   runs again, or that just ended in error again, and whose run before ended in `OOMKilled`
//!   or with an error less than [`CRASH_LOOP_WINDOW_MS`] ago keeps its Pod in the
//!   `CrashLoopBackOff` group, so that the issue neither "resolves" nor changes its title each
//!   time the kubelet starts the container again. One that is ready counts from its second end:
//!   without a readiness probe it is ready at each run. The window is the kubelet's own: it
//!   restarts the container at most 5 min after its exit (its longest back-off), and
//!   forgets the back-off only once the container ran 10 min. A Node that starts again ends
//!   all its containers, and its kubelet forgets every back-off: what ended before is no sign
//!   of a loop.
//! - The group of a Pod is its controller owner (else its first owner): a ReplicaSet
//!   named `<deployment>-<hash>` whose Pod carries `pod-template-hash: <hash>` is folded
//!   into its Deployment; StatefulSets, DaemonSets, Jobs and ReplicationControllers are
//!   opened by the generic browser; another owner kind keeps the [`Kind::Owner`] key; a
//!   Pod without owner is its own group, and so is a static (mirror) Pod, whose owner is
//!   its Node: the control-plane Pods of one node are different components, not one
//!   workload.
//! - A failed Pod of a Job is not failing any more once a Pod of the same Job created at
//!   the same time or later succeeded: the Job retried it (Kubernetes keeps the failed
//!   Pod next to the one that completed).

use std::collections::BTreeMap;

use kd_api::issues::{
    IssueArea, IssueObject, IssueReason, IssueSeverity, UNSCHEDULABLE_ATTENTION_MS,
};
use kd_api::{Kind, ObjectKey, UnixMillis};

use super::{Draft, issue_message, resource_key};
use crate::model::pod::{ContainerState, ContainerStatus, PodPhase};
use crate::model::{ConditionStatus, Pod, State, Sym};

/// What is wrong with one Pod.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PodProblem {
    /// The group reason.
    pub(crate) reason: IssueReason,
    /// The kubelet reason as the cluster spells it (`CrashLoopBackOff`,
    /// `CreateContainerConfigError`, `OOMKilled`, `Unschedulable`).
    pub(crate) state: String,
    /// The kubelet or condition message.
    pub(crate) message: Option<String>,
    /// The time of that message.
    pub(crate) message_at: Option<UnixMillis>,
    /// When the Pod started failing, as far as the Pod tells.
    pub(crate) since: Option<UnixMillis>,
}

/// The waiting reasons of an image that cannot be pulled.
const IMAGE_PULL: &[&str] = &[
    "ImagePullBackOff",
    "ErrImagePull",
    "ErrImageNeverPull",
    "InvalidImageName",
];

/// The waiting reasons of a container that cannot start.
const CANNOT_START: &[&str] = &[
    "CreateContainerConfigError",
    "CreateContainerError",
    "RunContainerError",
    "PreStartHookError",
    "PostStartHookError",
    "ContainerCannotRun",
];

/// The longest back-off of the kubelet before it starts a crashed container again.
const KUBELET_MAX_BACK_OFF_MS: i64 = 5 * 60 * 1_000;

/// How long a container must run before the kubelet forgets its back-off (twice the
/// longest back-off).
const KUBELET_BACK_OFF_RESET_MS: i64 = 2 * KUBELET_MAX_BACK_OFF_MS;

/// How long after its last error a restarted container that runs again
/// still counts as crash-looping: the longest wait of the kubelet before the restart,
/// plus the run after which it forgets the back-off (15 min). In the steady state of a
/// crash loop the container starts again 5 min after its exit: a shorter window would
/// let its issue go at every restart.
pub(crate) const CRASH_LOOP_WINDOW_MS: i64 = KUBELET_MAX_BACK_OFF_MS + KUBELET_BACK_OFF_RESET_MS;

/// The rank of a reason among the containers of one Pod (lower is worse).
fn rank(reason: IssueReason) -> u8 {
    match reason {
        IssueReason::CrashLoopBackOff => 0,
        IssueReason::ImagePull => 1,
        IssueReason::CannotStart => 2,
        _ => 3,
    }
}

/// Whether a container runs between two crashes: it was started again less than
/// [`CRASH_LOOP_WINDOW_MS`] after a run that ended in error, and is not ready, or ended twice.
/// Without a readiness probe a container is ready at each run.
pub(crate) fn runs_between_crashes(
    state: &State,
    pod: &Pod,
    status: &ContainerStatus,
    now: UnixMillis,
) -> bool {
    matches!(status.state, ContainerState::Running)
        && (!status.ready || status.restart_count > 1)
        && is_crash_looping(state, pod, status, now)
}

/// The reason of an end that nobody saw: what containerd writes, with the code 255, for each
/// container that was running when its Node went down. Docker and CRI-O write `Error`.
const UNSEEN_END: &str = "Unknown";

/// Whether a container of `pod` restarted after a run that ended in error less than
/// [`CRASH_LOOP_WINDOW_MS`] ago. The end of a Node is not a crash of its containers: one that
/// loops ends again after it. Until the Events are read, nobody knows which of the two it was.
fn is_crash_looping(state: &State, pod: &Pod, status: &ContainerStatus, now: UnixMillis) -> bool {
    let with_its_node = |at: UnixMillis| {
        let rebooted = |node: &Sym| state.node_rebooted_at(node.as_str());
        (pod.node_name.as_ref().and_then(rebooted)).is_some_and(|rebooted| at <= rebooted)
    };
    status.restart_count > 0
        && status.last_terminated.as_ref().is_some_and(|last| {
            let reason = last.reason.as_deref();
            let error =
                reason == Some("OOMKilled") || (last.exit_code != 0 && reason != Some(UNSEEN_END));
            error
                && last
                    .finished_at
                    .is_some_and(|at| now - at <= CRASH_LOOP_WINDOW_MS && !with_its_node(at))
        })
        && !state.awaits_events()
}

/// What is wrong with `pod` of `state` at `now`, `None` when it is not failing.
pub(crate) fn pod_problem(state: &State, pod: &Pod, now: UnixMillis) -> Option<PodProblem> {
    if pod.meta.deleted_at.is_some() || pod.phase == Some(PodPhase::Succeeded) {
        return None;
    }
    let failed = pod.phase == Some(PodPhase::Failed);
    if failed && pod.reason.as_deref() == Some("Evicted") {
        return Some(PodProblem {
            reason: IssueReason::Evicted,
            state: "Evicted".to_string(),
            message: pod_message(pod),
            message_at: None,
            since: not_ready_since(pod),
        });
    }
    let crash_loop = || {
        (
            IssueReason::CrashLoopBackOff,
            "CrashLoopBackOff".to_string(),
            None,
        )
    };
    let mut worst: Option<PodProblem> = None;
    for status in pod
        .init_container_statuses
        .iter()
        .chain(&pod.container_statuses)
    {
        let found = match &status.state {
            ContainerState::Waiting { reason, message } => {
                let reason_text = reason.as_deref().unwrap_or_default();
                let group = if reason_text == "CrashLoopBackOff" {
                    Some(IssueReason::CrashLoopBackOff)
                } else if IMAGE_PULL.contains(&reason_text) {
                    Some(IssueReason::ImagePull)
                } else if CANNOT_START.contains(&reason_text) {
                    Some(IssueReason::CannotStart)
                } else {
                    None
                };
                group.map(|group| (group, reason_text.to_string(), message.as_ref()))
            }
            ContainerState::Terminated {
                reason, exit_code, ..
            } => {
                let reason_text = reason.as_deref().unwrap_or("Error");
                (*exit_code != 0 || reason_text == "OOMKilled").then(|| {
                    // Ended again, the kubelet does not say yet that it waits.
                    if !failed && is_crash_looping(state, pod, status, now) {
                        crash_loop()
                    } else {
                        (IssueReason::ContainerFailed, reason_text.to_string(), None)
                    }
                })
            }
            ContainerState::Running => {
                runs_between_crashes(state, pod, status, now).then(crash_loop)
            }
            ContainerState::Unknown => None,
        };
        let Some((reason, state, message)) = found else {
            continue;
        };
        if worst
            .as_ref()
            .is_some_and(|known| rank(known.reason) <= rank(reason))
        {
            continue;
        }
        // Without a readiness probe the Pod is ready at each run: a loop is older than the
        // last time it stopped being ready.
        let ended = (reason == IssueReason::CrashLoopBackOff)
            .then(|| status.last_terminated.as_ref()?.finished_at)
            .flatten();
        // A ready one says nothing of when its Pod stopped being ready.
        let not_ready = (!status.ready).then(|| not_ready_since(pod)).flatten();
        worst = Some(PodProblem {
            reason,
            state,
            message: message.and_then(|message| issue_message(message.as_str())),
            message_at: None,
            since: [not_ready, ended].into_iter().flatten().min(),
        });
    }
    if worst.is_some() {
        return worst;
    }
    if failed {
        return Some(PodProblem {
            reason: IssueReason::ContainerFailed,
            state: pod.reason.as_deref().unwrap_or("Failed").to_string(),
            message: pod_message(pod),
            message_at: None,
            since: not_ready_since(pod),
        });
    }
    let scheduled = pod.condition("PodScheduled")?;
    let unschedulable = pod.phase == Some(PodPhase::Pending)
        && scheduled.status == ConditionStatus::False
        && scheduled.reason.as_deref() == Some("Unschedulable");
    unschedulable.then(|| PodProblem {
        reason: IssueReason::Unschedulable,
        state: "Unschedulable".to_string(),
        message: scheduled
            .message
            .as_ref()
            .and_then(|message| issue_message(message.as_str())),
        message_at: scheduled.last_transition_at,
        since: scheduled
            .last_transition_at
            .or(Some(pod.meta.created_at).filter(|at| *at > 0)),
    })
}

/// The message of the status of the Pod itself: why it was evicted or refused.
fn pod_message(pod: &Pod) -> Option<String> {
    issue_message(pod.message.as_ref()?.as_str())
}

/// When the Pod stopped being ready: the transition of its `Ready` (else
/// `ContainersReady`) condition that is not `True`, else its creation.
pub(crate) fn not_ready_since(pod: &Pod) -> Option<UnixMillis> {
    ["Ready", "ContainersReady"]
        .into_iter()
        .filter_map(|kind| pod.condition(kind))
        .find(|condition| condition.status != ConditionStatus::True)
        .and_then(|condition| condition.last_transition_at)
        .or(Some(pod.meta.created_at).filter(|at| *at > 0))
}

/// The group a Pod belongs to.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct PodOwner {
    /// The Kubernetes kind of the group (`Deployment`, `Pod` for a bare Pod).
    pub(crate) kind: String,
    /// Its key.
    pub(crate) key: ObjectKey,
    /// The owner reference itself when the group is the Deployment above it (its
    /// ReplicaSet: kind and name).
    pub(crate) folded: Option<(String, String)>,
}

/// The group of a Pod, borrowed from it: what the issue list calls its owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PodGroup<'a> {
    /// The Kubernetes kind of the group (`Deployment`, `Pod` for a bare Pod).
    kind: &'a str,
    /// Its name.
    name: &'a str,
    /// The Pod is its own group: no owner, or a static (mirror) Pod.
    alone: bool,
    /// The kind and name of the ReplicaSet folded into the Deployment above it.
    folded: Option<(&'a str, &'a str)>,
}

/// The group of the Pod `key`, without a copy.
fn pod_group<'a>(key: &'a ObjectKey, pod: &'a Pod) -> PodGroup<'a> {
    // A static Pod is its own group too: the Node that owns it is only where it runs.
    let Some(owner) = pod
        .meta
        .direct_owner()
        .filter(|owner| owner.kind.as_str() != "Node")
    else {
        return PodGroup {
            kind: "Pod",
            name: &key.name,
            alone: true,
            folded: None,
        };
    };
    let kind = owner.kind.as_str();
    let name = owner.name.as_str();
    if kind == "ReplicaSet"
        && let Some(deployment) = deployment_of(name, pod)
    {
        return PodGroup {
            kind: "Deployment",
            name: deployment,
            alone: false,
            folded: Some((kind, name)),
        };
    }
    PodGroup {
        kind,
        name,
        alone: false,
        folded: None,
    }
}

/// The group of the Pod `key`, with the key that opens it.
pub(crate) fn pod_owner(key: &ObjectKey, pod: &Pod) -> PodOwner {
    let group = pod_group(key, pod);
    let namespace = key.namespace.as_deref();
    let object = match group.kind {
        _ if group.alone => key.clone(),
        "Deployment" if group.folded.is_some() => {
            resource_key("apps", "deployments", namespace, group.name)
        }
        "ReplicaSet" => resource_key("apps", "replicasets", namespace, group.name),
        "StatefulSet" => resource_key("apps", "statefulsets", namespace, group.name),
        "DaemonSet" => resource_key("apps", "daemonsets", namespace, group.name),
        "Job" => resource_key("batch", "jobs", namespace, group.name),
        "ReplicationController" => {
            resource_key("", "replicationcontrollers", namespace, group.name)
        }
        _ => ObjectKey {
            kind: Kind::Owner,
            namespace: namespace.map(str::to_string),
            name: group.name.to_string(),
        },
    };
    PodOwner {
        kind: group.kind.to_string(),
        key: object,
        folded: group
            .folded
            .map(|(kind, name)| (kind.to_string(), name.to_string())),
    }
}

/// The Deployment of the ReplicaSet `replica_set` of `pod`: its name without the
/// `-<pod-template-hash>` of the Pod.
pub(crate) fn deployment_of<'a>(replica_set: &'a str, pod: &Pod) -> Option<&'a str> {
    let hash = pod.meta.labels.get("pod-template-hash")?.as_str();
    if hash.is_empty() {
        return None;
    }
    let deployment = replica_set.strip_suffix(hash)?.strip_suffix('-')?;
    (!deployment.is_empty()).then_some(deployment)
}

/// One group of failing Pods while the state is read.
struct Group {
    owner: PodOwner,
    reason: IssueReason,
    /// Pods with their problem, by key.
    pods: BTreeMap<ObjectKey, PodProblem>,
}

/// The Jobs of `state` with the latest creation time of their succeeded Pods.
fn succeeded_jobs(state: &State) -> BTreeMap<ObjectKey, UnixMillis> {
    let mut jobs: BTreeMap<ObjectKey, UnixMillis> = BTreeMap::new();
    for (key, pod) in &state.pods {
        if pod.phase != Some(PodPhase::Succeeded) || pod.meta.deleted_at.is_some() {
            continue;
        }
        let owner = pod_owner(key, pod);
        if owner.kind != "Job" {
            continue;
        }
        let created = pod.meta.created_at;
        jobs.entry(owner.key)
            .and_modify(|latest| *latest = (*latest).max(created))
            .or_insert(created);
    }
    jobs
}

/// The issues of the failing Pods of `state` at `now`.
pub(crate) fn pod_issues(state: &State, now: UnixMillis) -> Vec<Draft> {
    let succeeded = succeeded_jobs(state);
    let mut groups: BTreeMap<(PodOwner, IssueReason), Group> = BTreeMap::new();
    for (key, pod) in &state.pods {
        let Some(problem) = pod_problem(state, pod, now) else {
            continue;
        };
        let owner = pod_owner(key, pod);
        // A failed attempt of a Job that a later attempt completed.
        let retried = pod.phase == Some(PodPhase::Failed)
            && owner.kind == "Job"
            && succeeded
                .get(&owner.key)
                .is_some_and(|latest| *latest >= pod.meta.created_at);
        if retried {
            continue;
        }
        let reason = problem.reason;
        groups
            .entry((owner.clone(), reason))
            .or_insert_with(|| Group {
                owner,
                reason,
                pods: BTreeMap::new(),
            })
            .pods
            .insert(key.clone(), problem);
    }
    groups.into_values().map(group_draft).collect()
}

/// The draft of one group.
fn group_draft(group: Group) -> Draft {
    // The state most of its Pods show (ties: the first by name).
    let mut states: BTreeMap<&str, usize> = BTreeMap::new();
    for problem in group.pods.values() {
        *states.entry(problem.state.as_str()).or_default() += 1;
    }
    let state = states
        .iter()
        .max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0)))
        .map(|(state, _)| (*state).to_string());
    let with_message = group
        .pods
        .values()
        .find(|problem| problem.message.is_some());
    let cause = IssueObject {
        key: group.owner.key.clone(),
        kind: group.owner.kind.clone(),
        state,
        message: with_message.and_then(|problem| problem.message.clone()),
        message_at: with_message.and_then(|problem| problem.message_at),
    };
    let severity = if group.reason == IssueReason::Unschedulable {
        IssueSeverity::Watching
    } else {
        IssueSeverity::Critical
    };
    let mut draft = Draft::new(group.reason, severity, IssueArea::Workloads, cause);
    draft.representative = group.pods.keys().next().cloned();
    for (key, problem) in &group.pods {
        draft.since_at(problem.since);
        draft.affect(key.clone(), "Pod", Some(group.reason));
    }
    if let Some((kind, name)) = &group.owner.folded {
        draft.event_objects.push((
            kind.clone(),
            group.owner.key.namespace.clone(),
            name.clone(),
        ));
    }
    draft
}

/// The severity of the unschedulable groups, once their `since` is final: they need
/// attention after [`UNSCHEDULABLE_ATTENTION_MS`], before they are watched.
pub(crate) fn settle_unschedulable(drafts: &mut [Draft], now: UnixMillis) {
    for draft in drafts
        .iter_mut()
        .filter(|draft| draft.issue.reason == IssueReason::Unschedulable)
    {
        let long = draft
            .issue
            .since
            .is_some_and(|since| now - since > UNSCHEDULABLE_ATTENTION_MS);
        let wanted = if long {
            IssueSeverity::NeedsAttention
        } else {
            IssueSeverity::Watching
        };
        // A Deployment without any available replica stays critical.
        draft.issue.severity = draft.issue.severity.max(wanted);
    }
}
