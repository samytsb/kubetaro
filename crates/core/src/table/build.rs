//! Rows built from model objects.
//!
//! The Pod Status comes from [`crate::model::display_status`] and the ExternalSecret sync
//! state from [`crate::model::sync_state`], which the chain shares: a row never depends
//! on a decoder.

use kd_api::rows::{EsoSyncState, ExternalSecretRow, PodRow, RowLabels, Severity, StoreRefRow};
use kd_api::{ObjectKey, UnixMillis};

use crate::model::{
    ConditionStatus, ExternalSecret, Pairs, Pod, State, display_status, sync_state,
};

/// Builds the row of a Pod, with [`crate::model::display_status`].
pub fn pod_row(key: &ObjectKey, pod: &Pod) -> PodRow {
    let display = display_status(pod);
    PodRow {
        key: key.clone(),
        ready: display.ready,
        status: display.status,
        severity: display.severity,
        restarts: display.restarts,
        last_restart_at: display.last_restart_at,
        node: pod.node_name.as_ref().map(|node| node.to_string()),
        created_at: pod.meta.created_at,
        labels: row_labels(&pod.meta.labels),
        meters: pod.meters(),
        deleted: false,
    }
}

/// The labels of a row: the interned strings of the object, shared, not copied.
pub fn row_labels(labels: &Pairs) -> RowLabels {
    if labels.is_empty() {
        return RowLabels::default();
    }
    RowLabels::new(
        labels
            .0
            .iter()
            .map(|(key, value)| (key.shared(), value.shared()))
            .collect(),
    )
}

/// Builds the row of an ExternalSecret at `now`, with [`crate::model::sync_state`].
///
/// The state depends on `now` (a sync becomes late without any change of the object), so
/// the engine rebuilds these rows from time to time.
pub fn external_secret_row(
    key: &ObjectKey,
    external_secret: &ExternalSecret,
    now: UnixMillis,
) -> ExternalSecretRow {
    let state = sync_state(external_secret, now);
    ExternalSecretRow {
        key: key.clone(),
        store: StoreRefRow {
            kind: external_secret.store_ref.kind.as_str().to_string(),
            name: external_secret.store_ref.name.to_string(),
        },
        state,
        severity: eso_state_severity(state),
        last_success_at: external_secret.status.refresh_time,
        failing_since: failing_since(external_secret),
        labels: row_labels(&external_secret.meta.labels),
        deleted: false,
    }
}

/// The rows of every Pod of the state, in key order.
pub fn pod_rows(state: &State) -> Vec<PodRow> {
    state
        .pods
        .iter()
        .map(|(key, pod)| pod_row(key, pod))
        .collect()
}

/// The rows of every ExternalSecret of the state at `now`, in key order.
pub fn external_secret_rows(state: &State, now: UnixMillis) -> Vec<ExternalSecretRow> {
    state
        .external_secrets
        .iter()
        .map(|(key, external_secret)| external_secret_row(key, external_secret, now))
        .collect()
}

/// The severity of a sync state, for the default sort of the ExternalSecrets table.
pub fn eso_state_severity(state: EsoSyncState) -> Severity {
    match state {
        EsoSyncState::Failing => Severity::Failing,
        EsoSyncState::Late => Severity::Warning,
        EsoSyncState::Synced => Severity::Healthy,
        EsoSyncState::Unknown => Severity::Unknown,
    }
}

/// `lastTransitionTime` of the `Ready` condition when it is `False`: failing since.
pub fn failing_since(external_secret: &ExternalSecret) -> Option<UnixMillis> {
    external_secret
        .ready_condition()
        .filter(|ready| ready.status == ConditionStatus::False)
        .and_then(|ready| ready.last_transition_at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Sym;
    use crate::model::condition::Condition;
    use crate::model::eso::{ExternalSecretStatus, StoreKind, StoreRef};
    use crate::model::pod::{ContainerSpec, ContainerState, ContainerStatus, PodPhase};
    use kd_api::Kind;
    use kd_api::rows::ReadyCount;

    #[test]
    fn pod_row_uses_the_display_status() {
        let pod = Pod {
            meta: crate::model::Meta {
                labels: Pairs(vec![
                    (Sym::new("tier"), Sym::new("api")),
                    (Sym::new("app"), Sym::new("web")),
                ]),
                ..crate::model::Meta::default()
            },
            node_name: Some(Sym::new("kwok-node-0")),
            phase: Some(PodPhase::Running),
            containers: vec![ContainerSpec {
                name: Sym::new("app"),
                ..ContainerSpec::default()
            }],
            container_statuses: vec![ContainerStatus {
                name: Sym::new("app"),
                restart_count: 4,
                state: ContainerState::Waiting {
                    reason: Some(Sym::new("CrashLoopBackOff")),
                    message: None,
                },
                ..ContainerStatus::default()
            }],
            ..Pod::default()
        };
        let key = ObjectKey::namespaced(Kind::Pod, "default", "web");
        let row = pod_row(&key, &pod);
        assert_eq!(row.key, key);
        assert_eq!(row.status, "CrashLoopBackOff");
        assert_eq!(row.severity, Severity::Failing);
        assert_eq!(row.ready, ReadyCount { ready: 0, total: 1 });
        assert_eq!(row.restarts, 4);
        assert_eq!(row.node.as_deref(), Some("kwok-node-0"));
        // The labels, sorted by key, for the search.
        let labels: Vec<(&str, &str)> = row.labels.iter().collect();
        assert_eq!(labels, [("app", "web"), ("tier", "api")]);
        assert!(!row.deleted);
    }

    #[test]
    fn failing_external_secret_row_has_failing_since() {
        let external_secret = ExternalSecret {
            store_ref: StoreRef {
                kind: StoreKind::ClusterSecretStore,
                name: Sym::new("aws"),
            },
            status: ExternalSecretStatus {
                conditions: vec![Condition {
                    condition_type: Sym::new("Ready"),
                    status: ConditionStatus::False,
                    last_transition_at: Some(500),
                    ..Condition::default()
                }],
                refresh_time: Some(100),
                binding_name: None,
            },
            ..ExternalSecret::default()
        };
        let key = ObjectKey::namespaced(Kind::ExternalSecret, "payments", "db");
        let row = external_secret_row(&key, &external_secret, 1_000);
        assert_eq!(row.state, EsoSyncState::Failing);
        assert_eq!(row.severity, Severity::Failing);
        assert_eq!(row.failing_since, Some(500));
        assert_eq!(row.last_success_at, Some(100));
        assert_eq!(row.store.kind, "ClusterSecretStore");
        assert_eq!(row.store.name, "aws");
    }

    #[test]
    fn synced_external_secret_row_has_no_failing_since() {
        let external_secret = ExternalSecret {
            status: ExternalSecretStatus {
                conditions: vec![Condition {
                    condition_type: Sym::new("Ready"),
                    status: ConditionStatus::True,
                    last_transition_at: Some(500),
                    ..Condition::default()
                }],
                refresh_time: Some(900),
                binding_name: None,
            },
            ..ExternalSecret::default()
        };
        let key = ObjectKey::namespaced(Kind::ExternalSecret, "payments", "db");
        let row = external_secret_row(&key, &external_secret, 1_000);
        assert_eq!(row.state, EsoSyncState::Synced);
        assert_eq!(row.failing_since, None);
    }
}
