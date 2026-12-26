//! The node of a Pod: its reason, failing container and raw message, and the sibling
//! group of the starting Pod ("50 Pods · ...").

use std::collections::BTreeMap;

use kd_api::chain::StatusCount;
use kd_api::codes::param;
use kd_api::rows::Severity;
use kd_api::{Code, Freshness, Kind, ObjectKey, Scope};

use crate::model::pod::{ContainerState, ContainerStatus, Pod};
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
    pub message_at: Option<kd_api::UnixMillis>,
    /// The raw reason behind the node reason (kubelet waiting reason, Event reason or
    /// condition reason), if known.
    pub condition_reason: Option<String>,
    /// The Pod is healthy (`Running` and ready, or `Completed`).
    pub healthy: bool,
    /// The message of a container that cannot pull its image, if any.
    pub image_pull_message: Option<String>,
}

/// Reads the facts of a Pod.
pub(crate) fn pod_facts(state: &State, key: &ObjectKey, pod: &Pod) -> PodFacts {
    let healthy = display_status(pod).severity == Severity::Healthy;
    let image_pull = waiting_with(pod, IMAGE_PULL_REASONS);
    let image_pull_message = image_pull.and_then(|status| raw_text(waiting_message(status)));
    let mut facts = PodFacts {
        reason: Code::ReasonHealthy,
        container: None,
        raw_message: None,
        message_at: None,
        condition_reason: None,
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
    } else if healthy {
        facts.reason = Code::ReasonHealthy;
    } else if let Some(event) = failed_mount_event(state, key).filter(|_| !has_started(pod)) {
        facts.reason = Code::ReasonFailedMount;
        facts.raw_message = raw_text(event.message.as_ref());
        facts.message_at = Some(event.sort_time());
        facts.condition_reason = reason_text(event.reason.as_ref());
    } else {
        facts.reason = Code::ReasonPodNotReady;
        set_not_ready_message(pod, &mut facts);
    }
    facts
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

/// Whether a container of the Pod ever started, an init container included. Its volumes were
/// mounted before: a `FailedMount` Event, which stays for an hour, is not why it fails.
fn has_started(pod: &Pod) -> bool {
    pod.init_container_statuses
        .iter()
        .chain(pod.container_statuses.iter())
        .any(|status| {
            let has_run = matches!(
                status.state,
                ContainerState::Running | ContainerState::Terminated { .. }
            );
            has_run || status.restart_count > 0 || status.last_terminated.is_some()
        })
}

/// The message of a Pod that is not ready for an untracked reason: the first waiting
/// message (with its waiting reason), else the message of the `Ready` or `PodScheduled`
/// condition (with its reason). Without any message, the reason of the first waiting
/// container, else of the first not-true condition, still names the state.
fn set_not_ready_message(pod: &Pod, facts: &mut PodFacts) {
    let statuses = || {
        pod.init_container_statuses
            .iter()
            .chain(pod.container_statuses.iter())
    };
    if let Some(status) = statuses().find(|status| waiting_message(status).is_some()) {
        facts.container = Some(status.name.clone());
        facts.raw_message = raw_text(waiting_message(status));
        facts.condition_reason = reason_text(waiting_reason(status));
        return;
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

/// The node of a Pod.
pub(crate) fn pod_node(state: &State, key: &ObjectKey, pod: &Pod) -> NodeDraft {
    let facts = pod_facts(state, key, pod);
    let freshness = present_freshness(state.freshness_for(Kind::Pod, key.namespace.as_deref()));
    let mut node = NodeDraft::new(key.clone(), facts.reason, freshness);
    if let Some(container) = &facts.container {
        node.params
            .insert(param::CONTAINER.to_string(), container.to_string());
    }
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

    let all_healthy = siblings
        .iter()
        .all(|(_, sibling)| display_status(sibling).severity == Severity::Healthy);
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
            draft.add_node(pod_node(state, key, sibling));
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
