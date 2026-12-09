//! The change journal: the diffs the engine writes to the journal table of the store
//! ([`super::SnapshotBatch::push_journal`]) and reads back in `seq` order: Pod phase,
//! reason, ready count and restarts, ExternalSecret `Ready` and `refreshTime`, and
//! deletions. It holds codes, times and numbers only, never a message. The purge is in [`super::retention`].

use kd_api::rows::ReadyCount;
use kd_api::{ObjectKey, UnixMillis};
use serde::{Deserialize, Serialize};

use crate::model::pod::PodPhase;
use crate::model::{ConditionStatus, ExternalSecret, Pod, Sym, display_status};

/// A tracked change of a Pod or an ExternalSecret, the diff stored by the journal (about
/// 100 bytes per change). Codes, times and numbers only: never a
/// message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "change", rename_all = "snake_case", deny_unknown_fields)]
pub enum TrackedChange {
    /// `status.refreshTime` of an ExternalSecret changed: one successful sync.
    Refreshed {
        /// The new `refreshTime`.
        refresh_time: UnixMillis,
    },
    /// The `Ready` condition of an ExternalSecret changed.
    ReadyChanged {
        /// New status.
        status: ConditionStatus,
        /// `lastTransitionTime`.
        since: UnixMillis,
    },
    /// A tracked field of a Pod changed. Holds the new value of every tracked field.
    PodChanged {
        /// `status.phase`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        phase: Option<PodPhase>,
        /// `status.reason` (a Kubernetes reason such as `Evicted`, never a message).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<Sym>,
        /// The Ready column.
        ready: ReadyCount,
        /// The Restarts column.
        restarts: u32,
    },
    /// The object was deleted, at the `at_ms` of its entry.
    Deleted,
}

impl TrackedChange {
    /// The change of a Pod from `before` (`None` for a new Pod) to `after`, or `None`
    /// when no tracked field changed.
    pub fn of_pod(before: Option<&Pod>, after: &Pod) -> Option<TrackedChange> {
        let new_fields = TrackedChange::pod_fields(after);
        match before {
            Some(before) if TrackedChange::pod_fields(before) == new_fields => None,
            _ => Some(new_fields),
        }
    }

    /// The tracked fields of a Pod, as a [`TrackedChange::PodChanged`].
    fn pod_fields(pod: &Pod) -> TrackedChange {
        let status = display_status(pod);
        TrackedChange::PodChanged {
            phase: pod.phase.clone(),
            reason: pod.reason.clone(),
            ready: status.ready,
            restarts: status.restarts,
        }
    }

    /// The changes of an ExternalSecret from `before` (`None` for a new one) to `after`:
    /// a new `refreshTime`, a new `Ready` condition, both or none. A `Ready` condition
    /// without `lastTransitionTime` is dated `received_at`.
    pub fn of_external_secret(
        before: Option<&ExternalSecret>,
        after: &ExternalSecret,
        received_at: UnixMillis,
    ) -> Vec<TrackedChange> {
        let mut changes = Vec::new();
        let refresh_before = before.and_then(|before| before.status.refresh_time);
        if let Some(refresh_time) = after.status.refresh_time
            && refresh_before != Some(refresh_time)
        {
            changes.push(TrackedChange::Refreshed { refresh_time });
        }
        let ready_before = before.and_then(ready_fields);
        if let Some(ready_after) = ready_fields(after)
            && ready_before.as_ref() != Some(&ready_after)
        {
            let (status, since) = ready_after;
            changes.push(TrackedChange::ReadyChanged {
                status,
                since: since.unwrap_or(received_at),
            });
        }
        changes
    }
}

/// The status and `lastTransitionTime` of the `Ready` condition of an ExternalSecret.
fn ready_fields(external_secret: &ExternalSecret) -> Option<(ConditionStatus, Option<UnixMillis>)> {
    external_secret
        .ready_condition()
        .map(|condition| (condition.status.clone(), condition.last_transition_at))
}

/// One journal entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JournalEntry {
    /// Local monotonic sequence: the only order.
    pub seq: u64,
    /// Reception time.
    pub at_ms: UnixMillis,
    /// The Pod or the ExternalSecret.
    pub key: ObjectKey,
    /// What changed.
    pub change: TrackedChange,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pod_change_holds_the_tracked_fields_only() {
        use crate::model::pod::{ContainerSpec, ContainerState, ContainerStatus};

        let mut pod = Pod {
            phase: Some(PodPhase::Running),
            containers: vec![ContainerSpec {
                name: Sym::new("api"),
                ..Default::default()
            }],
            container_statuses: vec![ContainerStatus {
                name: Sym::new("api"),
                ready: true,
                state: ContainerState::Running,
                ..Default::default()
            }],
            ..Default::default()
        };
        let created = TrackedChange::of_pod(None, &pod).unwrap();
        let json = serde_json::to_string(&created).unwrap();
        assert_eq!(
            json,
            r#"{"change":"pod_changed","phase":"Running","ready":{"ready":1,"total":1},"restarts":0}"#
        );
        let mut node_changed = pod.clone();
        node_changed.node_name = Some(Sym::new("kwok-node-1"));
        assert_eq!(TrackedChange::of_pod(Some(&pod), &node_changed), None);

        let before = pod.clone();
        pod.container_statuses[0].restart_count = 1;
        pod.container_statuses[0].ready = false;
        let restarted = TrackedChange::of_pod(Some(&before), &pod).unwrap();
        assert_eq!(
            restarted,
            TrackedChange::PodChanged {
                phase: Some(PodPhase::Running),
                reason: None,
                ready: ReadyCount { ready: 0, total: 1 },
                restarts: 1,
            }
        );
    }

    #[test]
    fn external_secret_changes_are_refresh_and_ready() {
        use crate::model::Condition;

        let condition = |status: ConditionStatus, at: Option<UnixMillis>| Condition {
            condition_type: Sym::new("Ready"),
            status,
            last_transition_at: at,
            ..Default::default()
        };
        let mut synced = ExternalSecret::default();
        synced.status.refresh_time = Some(1_000);
        synced.status.conditions = vec![condition(ConditionStatus::True, Some(900))];
        assert_eq!(
            TrackedChange::of_external_secret(None, &synced, 1_100),
            vec![
                TrackedChange::Refreshed {
                    refresh_time: 1_000
                },
                TrackedChange::ReadyChanged {
                    status: ConditionStatus::True,
                    since: 900,
                },
            ]
        );
        assert!(TrackedChange::of_external_secret(Some(&synced), &synced, 1_200).is_empty());

        let mut failing = synced.clone();
        failing.status.conditions = vec![condition(ConditionStatus::False, None)];
        assert_eq!(
            TrackedChange::of_external_secret(Some(&synced), &failing, 2_000),
            vec![TrackedChange::ReadyChanged {
                status: ConditionStatus::False,
                since: 2_000,
            }]
        );
    }
}
