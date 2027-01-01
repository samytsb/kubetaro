//! The node of a Pod: its reason, failing container and raw message, and the sibling
//! group of the starting Pod ("50 Pods · ...").

use std::collections::BTreeMap;

use kd_api::chain::StatusCount;
use kd_api::codes::param;
use kd_api::rows::Severity;
use kd_api::{Code, Freshness, Kind, ObjectKey, Params, Scope, UnixMillis};

use crate::issues::{CRASH_LOOP_WINDOW_MS, runs_between_crashes};
use crate::model::pod::{ContainerState, ContainerStatus, LastTerminated, Pod};
use crate::model::{ConditionStatus, OwnerRef, State, Sym, display_status};

use super::draft::{ChainDraft, EdgeDraft, GroupDraft, NodeDraft};
use super::evidence::{raw_text, reason_text};
use super::lookup::present_freshness;

/// Most siblings listed as nodes in a group. The counts cover every sibling.
pub const MAX_GROUP_MEMBERS: usize = 100;

/// Waiting reasons of a container that fail on its configuration.
const CONFIG_ERROR_REASONS: &[&str] = &["CreateContainerConfigError"];

/// Waiting reasons of a container that cannot pull its image.
const IMAGE_PULL_REASONS: &[&str] = &["ImagePullBackOff", "ErrImagePull"];

/// Waiting reasons of a container the kubelet has done nothing for yet.
const NOT_BEGUN_REASONS: &[&str] = &["ContainerCreating", "PodInitializing"];

/// The waiting reason of a container that crashed and waits to be started again.
const CRASH_LOOP: &str = "CrashLoopBackOff";

/// What the chain needs to know about the state of one Pod.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PodFacts {
    /// The node reason.
    pub reason: Code,
    /// The container that gives the reason, if any.
    pub container: Option<Sym>,
    /// The raw message shown on the node.
    pub raw_message: Option<String>,
    /// Time of the raw message, if known.
    pub message_at: Option<UnixMillis>,
    /// The raw reason behind the node reason (kubelet waiting reason, Event reason or
    /// condition reason), if known.
    pub condition_reason: Option<String>,
    /// How `container` ended, when it ended in error or is started again after it did: the
    /// reason and the exit code.
    pub ended: Option<(String, i32)>,
    /// The Status column of the Pod.
    pub status: String,
    /// The Status of the Pod where `reason` leaves it to be said: one that has several, as the
    /// two of an image that cannot be pulled.
    pub state: Option<String>,
    /// The Pod fails: it does more than wait, or run without being ready outside of a crash loop.
    pub failing: bool,
    /// The Pod is healthy (`Running` and ready outside of a crash loop, or `Completed`).
    pub healthy: bool,
    /// The message of a container that cannot pull its image, if any.
    pub image_pull_message: Option<String>,
}

/// Reads the facts of a Pod at `now`.
pub(crate) fn pod_facts(state: &State, key: &ObjectKey, pod: &Pod, now: UnixMillis) -> PodFacts {
    let display = display_status(pod);
    let fails = display.severity == Severity::Failing;
    // The list says "Running": the kubelet has just started the container again.
    let rerun = between_two_crashes(state, pod, display.severity, now).next();
    let healthy = display.severity == Severity::Healthy && rerun.is_none();
    let image_pull = waiting_with(pod, IMAGE_PULL_REASONS);
    let image_pull_message = image_pull.and_then(|status| raw_text(waiting_message(status)));
    let mut facts = PodFacts {
        reason: Code::ReasonHealthy,
        container: None,
        raw_message: None,
        message_at: None,
        condition_reason: None,
        ended: None,
        status: display.status,
        state: None,
        failing: fails || rerun.is_some(),
        healthy,
        image_pull_message,
    };
    if let Some(status) = waiting_with(pod, CONFIG_ERROR_REASONS) {
        facts.reason = Code::ReasonCreateContainerConfigError;
        facts.container = Some(status.name.clone());
        facts.raw_message = raw_text(waiting_message(status));
        facts.condition_reason = reason_text(waiting_reason(status));
    } else if let Some(status) = image_pull {
        facts.reason = Code::ReasonImagePullBackOff;
        facts.container = Some(status.name.clone());
        facts.raw_message = facts.image_pull_message.clone();
        facts.condition_reason = reason_text(waiting_reason(status));
        facts.state = facts.condition_reason.clone();
    } else if healthy {
        facts.reason = Code::ReasonHealthy;
    } else if let Some(event) = failed_mount_event(state, key).filter(|_| !has_mounted(pod)) {
        facts.reason = Code::ReasonFailedMount;
        facts.raw_message = raw_text(event.message.as_ref());
        facts.message_at = Some(event.sort_time());
        facts.condition_reason = reason_text(event.reason.as_ref());
    } else {
        facts.reason = if facts.failing {
            Code::ReasonPodFailing
        } else {
            Code::ReasonPodNotReady
        };
        // Of a Pod that runs, "not Ready" says more than "Running".
        let runs = matches!(facts.status.as_str(), "" | "Running" | "NotReady");
        if let Some((status, last)) = rerun {
            facts.state = Some(CRASH_LOOP.to_string());
            facts.container = Some(status.name.clone());
            facts.condition_reason = reason_text(last.reason.as_ref());
            facts.ended = Some(ended(last.reason.as_ref(), last.exit_code));
        } else {
            facts.state = (!runs).then(|| facts.status.clone());
            set_not_ready_message(pod, &mut facts);
        }
    }
    facts
}

impl PodFacts {
    /// What the node says of the Pod: the container that gives the reason, the state and how
    /// the container ended.
    pub(crate) fn params(&self) -> Params {
        let mut params = Params::new();
        let mut say = |name: &str, value: Option<String>| {
            params.extend(value.map(|value| (name.to_string(), value)));
        };
        say(
            param::CONTAINER,
            self.container.as_ref().map(ToString::to_string),
        );
        say(param::STATE, self.state.clone());
        if let Some((reason, exit_code)) = &self.ended {
            say(param::REASON, Some(reason.clone()));
            say(param::EXIT_CODE, Some(exit_code.to_string()));
        }
        params
    }
}

/// The containers (init containers first) that run again soon after a crash, and that crash:
/// their Pod is still in its crash loop, as in the problems. None for a Pod that is deleted, or
/// whose Status of `severity` already says that it fails.
fn between_two_crashes<'a>(
    state: &'a State,
    pod: &'a Pod,
    severity: Severity,
    now: UnixMillis,
) -> impl Iterator<Item = (&'a ContainerStatus, &'a LastTerminated)> {
    let looks = severity != Severity::Failing && pod.meta.deleted_at.is_none();
    pod.init_container_statuses
        .iter()
        .chain(pod.container_statuses.iter())
        .filter(move |_| looks)
        .filter(move |status| runs_between_crashes(state, pod, status, now))
        .filter_map(|status| Some((status, status.last_terminated.as_ref()?)))
}

/// Until when a Pod whose Status is of `severity` fails all the same: a container of it runs
/// [`between_two_crashes`]. `None`: none does.
pub(crate) fn crash_loop_until(
    state: &State,
    pod: &Pod,
    severity: Severity,
    now: UnixMillis,
) -> Option<UnixMillis> {
    between_two_crashes(state, pod, severity, now)
        .filter_map(|(_, last)| last.finished_at)
        .max()
        .map(|crashed| crashed + CRASH_LOOP_WINDOW_MS)
}

/// The first container status (init containers first) waiting with one of `reasons`.
fn waiting_with<'a>(pod: &'a Pod, reasons: &[&str]) -> Option<&'a ContainerStatus> {
    pod.init_container_statuses
        .iter()
        .chain(pod.container_statuses.iter())
        .find(|status| match &status.state {
            ContainerState::Waiting {
                reason: Some(reason),
                ..
            } => reasons.contains(&reason.as_str()),
            _ => false,
        })
}

fn waiting_message(status: &ContainerStatus) -> Option<&crate::model::RawMessage> {
    match &status.state {
        ContainerState::Waiting { message, .. } => message.as_ref(),
        _ => None,
    }
}

fn waiting_reason(status: &ContainerStatus) -> Option<&Sym> {
    match &status.state {
        ContainerState::Waiting { reason, .. } => reason.as_ref(),
        _ => None,
    }
}

/// The newest `FailedMount` Event of a Pod.
fn failed_mount_event<'a>(
    state: &'a State,
    key: &ObjectKey,
) -> Option<&'a crate::model::EventCompact> {
    state
        .events_for(key)
        .into_iter()
        .find(|event| event.reason.as_deref() == Some("FailedMount"))
}

/// Whether the volumes of the Pod are mounted: the kubelet pulls no image and starts no
/// container before, and until then each one waits with a reason of [`NOT_BEGUN_REASONS`]. A
/// `FailedMount` Event, which stays for an hour, is over then.
fn has_mounted(pod: &Pod) -> bool {
    pod.init_container_statuses
        .iter()
        .chain(pod.container_statuses.iter())
        .any(|status| match &status.state {
            ContainerState::Running | ContainerState::Terminated { .. } => true,
            ContainerState::Waiting { reason, .. } => reason
                .as_deref()
                .is_some_and(|reason| !NOT_BEGUN_REASONS.contains(&reason)),
            ContainerState::Unknown => false,
        })
}

/// The message of a Pod that is not ready for an untracked reason: the one of its own status
/// (evicted, refused by its Node), else the first waiting message, each with its reason. Else a
/// container that ended in error, which has no message: its reason and its exit code say more
/// than the condition that names it. Else the message of the `Ready` or `PodScheduled`
/// condition (with its reason). Without any message, the reason of the first waiting
/// container, else of the first not-true condition, still names the state.
fn set_not_ready_message(pod: &Pod, facts: &mut PodFacts) {
    if pod.message.is_some() {
        facts.raw_message = raw_text(pod.message.as_ref());
        facts.condition_reason = reason_text(pod.reason.as_ref());
        return;
    }
    let statuses = || {
        pod.init_container_statuses
            .iter()
            .chain(pod.container_statuses.iter())
    };
    if let Some(status) = statuses().find(|status| waiting_message(status).is_some()) {
        facts.container = Some(status.name.clone());
        facts.raw_message = raw_text(waiting_message(status));
        facts.condition_reason = reason_text(waiting_reason(status));
        if facts.condition_reason.as_deref() == Some(CRASH_LOOP) {
            let last = status.last_terminated.as_ref();
            facts.ended = last.map(|last| ended(last.reason.as_ref(), last.exit_code));
        }
        return;
    }
    for status in statuses() {
        if let ContainerState::Terminated {
            reason, exit_code, ..
        } = &status.state
            && (*exit_code != 0 || reason.as_deref() == Some("OOMKilled"))
        {
            facts.container = Some(status.name.clone());
            facts.condition_reason = reason_text(reason.as_ref());
            facts.ended = Some(ended(reason.as_ref(), *exit_code));
            return;
        }
    }
    let conditions = || {
        ["Ready", "PodScheduled"]
            .iter()
            .filter_map(|condition_type| pod.condition(condition_type))
    };
    if let Some(condition) = conditions().find(|condition| condition.message.is_some()) {
        facts.raw_message = raw_text(condition.message.as_ref());
        facts.message_at = condition.last_transition_at;
        facts.condition_reason = reason_text(condition.reason.as_ref());
        return;
    }
    facts.condition_reason = statuses()
        .find_map(|status| reason_text(waiting_reason(status)))
        .or_else(|| {
            conditions()
                .filter(|condition| condition.status != ConditionStatus::True)
                .find_map(|condition| reason_text(condition.reason.as_ref()))
        });
}

/// The reason and the exit code of a container that ended.
fn ended(reason: Option<&Sym>, exit_code: i32) -> (String, i32) {
    let reason = reason_text(reason).unwrap_or_else(|| "Error".to_string());
    (reason, exit_code)
}

/// The node of a Pod at `now`.
pub(crate) fn pod_node(state: &State, key: &ObjectKey, pod: &Pod, now: UnixMillis) -> NodeDraft {
    let facts = pod_facts(state, key, pod, now);
    let freshness = present_freshness(state.freshness_for(Kind::Pod, key.namespace.as_deref()));
    let mut node = NodeDraft::new(key.clone(), facts.reason, freshness);
    node.params = facts.params();
    node.raw_message = facts.raw_message;
    node.message_at = facts.message_at;
    node.condition_reason = facts.condition_reason;
    node
}

/// Adds the direct owner of the starting Pod, the "belongs to" edges of its siblings and
/// their group (owners stop at the direct owner in v0.1).
///
/// Siblings are the Pods of the namespace with the same direct owner. The owner itself is
/// not watched: its node is "not tracked", and its reason sums up its Pods.
pub(crate) fn add_owner_and_siblings(
    draft: &mut ChainDraft,
    state: &State,
    start: &ObjectKey,
    pod: &Pod,
    now: UnixMillis,
) {
    let Some(owner) = pod.meta.direct_owner() else {
        return;
    };
    let owner_key = ObjectKey {
        kind: Kind::Owner,
        namespace: start.namespace.clone(),
        name: owner.name.to_string(),
    };
    let siblings = siblings_of(state, start, owner);
    draft.siblings = Some(Scope {
        kind: Kind::Pod,
        namespace: start.namespace.clone(),
    });

    let all_healthy = siblings.iter().all(|(_, sibling)| {
        let severity = display_status(sibling).severity;
        severity == Severity::Healthy && crash_loop_until(state, sibling, severity, now).is_none()
    });
    let reason = if all_healthy {
        Code::ReasonHealthy
    } else {
        Code::ReasonPodNotReady
    };
    let mut owner_node = NodeDraft::new(owner_key.clone(), reason, Freshness::Untracked);
    owner_node.owner_kind = Some(owner.kind.to_string());
    draft.add_node(owner_node);
    draft.add_edge(EdgeDraft::plain(start, &owner_key, Code::EdgeOwnedBy));

    if siblings.len() < 2 {
        return;
    }
    let mut members = vec![start.clone()];
    for (key, sibling) in &siblings {
        if members.len() >= MAX_GROUP_MEMBERS {
            break;
        }
        if *key != start {
            draft.add_node(pod_node(state, key, sibling, now));
            draft.add_edge(EdgeDraft::plain(key, &owner_key, Code::EdgeOwnedBy));
            members.push((*key).clone());
        }
    }
    members.sort();
    draft.groups.push(GroupDraft {
        members,
        counts: status_counts(siblings.iter().map(|(_, sibling)| *sibling)),
    });
}

/// The Pods of the namespace of `start` whose direct owner is `owner`, in key order.
fn siblings_of<'a>(
    state: &'a State,
    start: &ObjectKey,
    owner: &OwnerRef,
) -> Vec<(&'a ObjectKey, &'a Pod)> {
    let first = ObjectKey {
        kind: Kind::Pod,
        namespace: start.namespace.clone(),
        name: String::new(),
    };
    state
        .pods
        .range(first..)
        .take_while(|(key, _)| key.kind == Kind::Pod && key.namespace == start.namespace)
        .filter(|(_, candidate)| {
            candidate
                .meta
                .direct_owner()
                .is_some_and(|other| other.kind == owner.kind && other.name == owner.name)
        })
        .collect()
}

/// Counts by Status column, largest first, then by status.
fn status_counts<'a>(pods: impl Iterator<Item = &'a Pod>) -> Vec<StatusCount> {
    let mut by_status: BTreeMap<String, u32> = BTreeMap::new();
    for pod in pods {
        *by_status.entry(display_status(pod).status).or_default() += 1;
    }
    let mut counts: Vec<StatusCount> = by_status
        .into_iter()
        .map(|(status, count)| StatusCount { status, count })
        .collect();
    counts.sort_by(|first, second| {
        second
            .count
            .cmp(&first.count)
            .then_with(|| first.status.cmp(&second.status))
    });
    counts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::pod::LastTerminated;

    fn waiting(reason: &str) -> ContainerState {
        ContainerState::Waiting {
            reason: Some(Sym::new(reason)),
            message: None,
        }
    }

    fn ended() -> ContainerState {
        ContainerState::Terminated {
            reason: Some(Sym::new("Completed")),
            exit_code: 0,
            signal: 0,
        }
    }

    fn status(state: ContainerState) -> ContainerStatus {
        ContainerStatus {
            state,
            ..ContainerStatus::default()
        }
    }

    #[test]
    fn the_volumes_are_mounted_once_a_container_got_further() {
        let pod = |init: ContainerState, app: ContainerState| Pod {
            init_container_statuses: vec![status(init)],
            container_statuses: vec![status(app)],
            ..Pod::default()
        };
        let initializing = || waiting("PodInitializing");
        assert!(!has_mounted(&Pod::default()));
        assert!(!has_mounted(&pod(initializing(), initializing())));
        assert!(has_mounted(&pod(ContainerState::Running, initializing())));
        assert!(has_mounted(&pod(ended(), initializing())));
        assert!(has_mounted(&pod(
            waiting("CrashLoopBackOff"),
            initializing()
        )));
        // It never started, and not because of a volume.
        assert!(has_mounted(&pod(ended(), waiting("CreateContainerError"))));
    }

    /// Its Node came back without its containers: the volumes are mounted again first.
    #[test]
    fn a_pod_that_is_created_again_has_no_volume_yet() {
        let mut again = status(waiting("ContainerCreating"));
        again.restart_count = 1;
        again.last_terminated = Some(LastTerminated::default());
        let pod = Pod {
            container_statuses: vec![again],
            ..Pod::default()
        };
        assert!(!has_mounted(&pod));
    }
}
