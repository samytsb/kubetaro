//! Catalog keys.
//!
//! The UI renders every sentence from a string catalog (kd-catalog: one locale file per
//! language, English the default and the fallback). This module gives the key of each
//! entry, so that the UI and the locale files agree. Keys are dotted strings built from
//! [`crate::codes::Code::as_str`].

use crate::argo_rollout::RolloutOrder;
use crate::compliance::{PolicyMode, PolicyOrder};
use crate::connection::{AccessLimitReason, ConnectionState, IdentityStatus};
use crate::detail::{
    ConditionState, ContainerRole, ContainerStateView, DetailEventType, DetailTab, LogState,
};
use crate::freshness::{AbsenceProof, Freshness};
use crate::overview::OverviewRange;
use crate::protected::{ExecShellChoice, ProtectedAction};
use crate::rows::EsoSyncState;
use crate::view::SortColumn;

/// Key of the badge of a freshness.
pub fn freshness_key(freshness: &Freshness) -> &'static str {
    match freshness {
        Freshness::Live => "freshness.live",
        Freshness::Cache { .. } => "freshness.cache",
        Freshness::PossiblyStale { .. } => "freshness.possibly_stale",
        Freshness::Forbidden { .. } => "freshness.forbidden",
        Freshness::Absent {
            proof: AbsenceProof::Get { .. },
        } => "freshness.absent_verified",
        Freshness::Absent {
            proof: AbsenceProof::LiveList { .. },
        } => "freshness.absent",
        Freshness::Absent {
            proof: AbsenceProof::CachedList { .. },
        } => "freshness.absent_cached",
        Freshness::AbsentUnconfirmed { .. } => "freshness.absent_unconfirmed",
        Freshness::Untracked => "freshness.untracked",
    }
}

/// Key of the label of an ExternalSecret sync state.
pub fn eso_state_key(state: EsoSyncState) -> &'static str {
    match state {
        EsoSyncState::Failing => "eso_state.failing",
        EsoSyncState::Late => "eso_state.late",
        EsoSyncState::Synced => "eso_state.synced",
        EsoSyncState::Unknown => "eso_state.unknown",
    }
}

/// Key of the status bar sentence of a connection state. A failed state uses the
/// message of its code instead (`<code>.message`); its key here is the short
/// "Hors ligne · échec de connexion" line of the status bar.
///
/// Placeholders: `{context}` always; `{plugin}` for approval, connecting with a plugin
/// and interactive states; `{url}` and `{code}` for the interactive variants.
pub fn connection_state_key(state: &ConnectionState) -> &'static str {
    match state {
        ConnectionState::Offline => "connection.offline",
        ConnectionState::Starting => "connection.starting",
        ConnectionState::AwaitingApproval { .. } => "connection.awaiting_approval",
        ConnectionState::Connecting { plugin: None, .. } => "connection.connecting",
        ConnectionState::Connecting {
            plugin: Some(_), ..
        } => "connection.connecting_plugin",
        ConnectionState::Interactive {
            url: Some(_),
            device_code: Some(_),
            ..
        } => "connection.interactive_code",
        ConnectionState::Interactive { url: Some(_), .. } => "connection.interactive_url",
        ConnectionState::Interactive { .. } => "connection.interactive",
        ConnectionState::Connected => "connection.connected",
        ConnectionState::Failed { .. } => "connection.failed",
    }
}

/// Key of the identity line (title bar badge and banner). Placeholder: `{user}` for
/// the confirmed variants.
pub fn identity_key(identity: &IdentityStatus) -> &'static str {
    match identity {
        IdentityStatus::Unconfirmed => "identity.unconfirmed",
        IdentityStatus::Unavailable => "identity.unavailable",
        IdentityStatus::Confirmed { .. } => "identity.confirmed",
        IdentityStatus::Different { .. } => "identity.different",
    }
}

/// Key of the table header line of an access limit. Placeholders: `{count}` (the
/// namespaces watched) for rights, `{count}` and `{total}` for the namespace cap.
pub fn access_limit_key(reason: &AccessLimitReason) -> &'static str {
    match reason {
        AccessLimitReason::Rights { .. } => "access.limited_by_rights",
        AccessLimitReason::Unreadable { .. } => "access.unreadable",
        AccessLimitReason::NamespaceCap { .. } => "access.namespace_cap",
    }
}

/// Every key the three functions above can give (for catalog completeness tests).
pub const CONNECTION_KEYS: &[&str] = &[
    "connection.offline",
    "connection.starting",
    "connection.awaiting_approval",
    "connection.connecting",
    "connection.connecting_plugin",
    "connection.interactive_code",
    "connection.interactive_url",
    "connection.interactive",
    "connection.connected",
    "connection.failed",
    "identity.unconfirmed",
    "identity.unavailable",
    "identity.confirmed",
    "identity.different",
    "access.limited_by_rights",
    "access.unreadable",
    "access.namespace_cap",
];

/// Key of the name of a detail tab: "Overview", "Why", "Events", "Logs", "YAML".
pub fn detail_tab_key(tab: DetailTab) -> &'static str {
    match tab {
        DetailTab::Overview => "detail.tab.overview",
        DetailTab::Events => "detail.tab.events",
        DetailTab::Why => "detail.tab.why",
        DetailTab::Yaml => "detail.tab.yaml",
        DetailTab::Logs => "detail.tab.logs",
        DetailTab::Files => "detail.tab.files",
        DetailTab::Resources => "detail.tab.resources",
        DetailTab::History => "detail.tab.history",
        DetailTab::Analyses => "detail.tab.analyses",
        DetailTab::Applications => "detail.tab.applications",
        DetailTab::Scans => "detail.tab.scans",
    }
}

/// Key of the line of a log state. A failed state uses the message of its code instead
/// (`<code>.message`); its key here is the short "Logs indisponibles" line.
///
/// Placeholders: `{container}` for the waiting state, `{reason}` for the waiting state
/// with a reason, `{time}` (formatted by the UI) for the paused and cut states with a
/// time.
pub fn log_state_key(state: &LogState) -> &'static str {
    match state {
        LogState::Connecting => "logs.state.connecting",
        LogState::WaitingToStart { reason: Some(_) } => "logs.state.waiting_reason",
        LogState::WaitingToStart { reason: None } => "logs.state.waiting",
        LogState::NoPod => "logs.state.no_pod",
        LogState::Streaming => "logs.state.streaming",
        LogState::Paused { last_at: Some(_) } => "logs.state.paused_at",
        LogState::Paused { last_at: None } => "logs.state.paused",
        LogState::Ended => "logs.state.ended",
        LogState::Cut { at: Some(_), .. } => "logs.state.cut_at",
        LogState::Cut { at: None, .. } => "logs.state.cut",
        LogState::Failed { .. } => "logs.state.failed",
    }
}

/// Key of the mark of a container role in the container selector ("init", "sidecar",
/// "éphémère"; a regular container has an empty mark).
pub fn container_role_key(role: ContainerRole) -> &'static str {
    match role {
        ContainerRole::Init => "container.role.init",
        ContainerRole::Sidecar => "container.role.sidecar",
        ContainerRole::Regular => "container.role.regular",
        ContainerRole::Ephemeral => "container.role.ephemeral",
    }
}

/// Key of the state of a container ("en attente", "en cours", "terminé", "inconnu");
/// the Kubernetes reason is shown next to it as is.
pub fn container_state_key(state: &ContainerStateView) -> &'static str {
    match state {
        ContainerStateView::Waiting { .. } => "container.state.waiting",
        ContainerStateView::Running => "container.state.running",
        ContainerStateView::Terminated { .. } => "container.state.terminated",
        ContainerStateView::Unknown => "container.state.unknown",
    }
}

/// Key of the status of a condition ("oui", "non", "inconnu").
pub fn condition_state_key(state: &ConditionState) -> &'static str {
    match state {
        ConditionState::True => "condition.true",
        ConditionState::False => "condition.false",
        ConditionState::Unknown => "condition.unknown",
    }
}

/// Key of the type of an Event ("Normal", "Avertissement"); another value is shown as
/// is.
pub fn event_type_key(event_type: &DetailEventType) -> Option<&'static str> {
    match event_type {
        DetailEventType::Normal => Some("event_type.normal"),
        DetailEventType::Warning => Some("event_type.warning"),
        DetailEventType::Other(_) => None,
    }
}

/// Every key the detail functions above can give (for catalog completeness tests).
pub const DETAIL_KEYS: &[&str] = &[
    "detail.tab.overview",
    "detail.tab.events",
    "detail.tab.why",
    "detail.tab.yaml",
    "detail.tab.logs",
    "detail.tab.files",
    "detail.tab.resources",
    "detail.tab.history",
    "detail.tab.analyses",
    "detail.tab.applications",
    "detail.tab.scans",
    "logs.state.connecting",
    "logs.state.waiting_reason",
    "logs.state.waiting",
    "logs.state.no_pod",
    "logs.state.streaming",
    "logs.state.paused_at",
    "logs.state.paused",
    "logs.state.ended",
    "logs.state.cut_at",
    "logs.state.cut",
    "logs.state.failed",
    "container.role.init",
    "container.role.sidecar",
    "container.role.regular",
    "container.role.ephemeral",
    "container.state.waiting",
    "container.state.running",
    "container.state.terminated",
    "container.state.unknown",
    "condition.true",
    "condition.false",
    "condition.unknown",
    "event_type.normal",
    "event_type.warning",
];

/// Key of the action line of the confirmation popup, which recalls the action.
/// Placeholders: `{container}` and `{shell}` (rendered with [`exec_shell_key`]) for an
/// exec, `{replicas}` for a scale, `{revision}` for a rollback to a version. A cordon and
/// a suspend name the value they set (cordon or uncordon, suspend or resume); a refresh and a sync name their option (hard
/// or not, with or without a prune).
pub fn protected_action_key(action: &ProtectedAction) -> &'static str {
    match action {
        ProtectedAction::Exec { .. } => "protected.action.exec",
        ProtectedAction::SendFile { .. } => "protected.action.send_file",
        ProtectedAction::UpgradeRelease { .. } => "protected.action.upgrade_release",
        ProtectedAction::RollBackRelease { .. } => "protected.action.roll_back_release",
        ProtectedAction::Delete { .. } => "protected.action.delete",
        ProtectedAction::Edit { .. } => "protected.action.edit",
        ProtectedAction::Scale { .. } => "protected.action.scale",
        ProtectedAction::Restart { .. } => "protected.action.restart",
        ProtectedAction::Cordon {
            unschedulable: true,
            ..
        } => "protected.action.cordon",
        ProtectedAction::Cordon {
            unschedulable: false,
            ..
        } => "protected.action.uncordon",
        ProtectedAction::Suspend { suspend: true, .. } => "protected.action.suspend",
        ProtectedAction::Suspend { suspend: false, .. } => "protected.action.resume",
        ProtectedAction::Trigger { .. } => "protected.action.trigger",
        ProtectedAction::Refresh { hard: false, .. } => "protected.action.refresh",
        ProtectedAction::Refresh { hard: true, .. } => "protected.action.refresh_hard",
        ProtectedAction::Sync { prune: false, .. } => "protected.action.sync",
        ProtectedAction::Sync { prune: true, .. } => "protected.action.sync_prune",
        ProtectedAction::Resync { .. } => "protected.action.resync",
        ProtectedAction::Renew { .. } => "protected.action.renew",
        ProtectedAction::Rollback { revision: None, .. } => "protected.action.rollback",
        ProtectedAction::Rollback { .. } => "protected.action.rollback_to",
        ProtectedAction::RollBackApplication { prune: false, .. } => {
            "protected.action.roll_back_application"
        }
        ProtectedAction::RollBackApplication { prune: true, .. } => {
            "protected.action.roll_back_application_prune"
        }
        ProtectedAction::RemoveFinalizer { .. } => "protected.action.remove_finalizer",
        ProtectedAction::OrderRollout { order, .. } => match order {
            RolloutOrder::Promote => "protected.action.rollout_promote",
            RolloutOrder::PromoteFull => "protected.action.rollout_promote_full",
            RolloutOrder::Abort => "protected.action.rollout_abort",
            RolloutOrder::Retry => "protected.action.rollout_retry",
            RolloutOrder::Restart => "protected.action.rollout_restart",
        },
        ProtectedAction::OrderPolicy { order, .. } => match order {
            PolicyOrder::SetMode { mode } => match mode {
                PolicyMode::Block => "protected.action.policy_block",
                PolicyMode::Warn => "protected.action.policy_warn",
                PolicyMode::Observe => "protected.action.policy_observe",
            },
            PolicyOrder::Except { .. } => "protected.action.policy_except",
            PolicyOrder::Unexcept { .. } => "protected.action.policy_unexcept",
        },
        ProtectedAction::ForceDelete { .. } => "protected.action.force_delete",
        ProtectedAction::Drain { .. } => "protected.action.drain",
    }
}

/// Key of the name of an exec shell ("sh", "bash", "kubectl debug", "shell des
/// réglages").
pub fn exec_shell_key(shell: ExecShellChoice) -> &'static str {
    match shell {
        ExecShellChoice::Settings => "exec.shell.settings",
        ExecShellChoice::Sh => "exec.shell.sh",
        ExecShellChoice::Bash => "exec.shell.bash",
        ExecShellChoice::KubectlDebug => "exec.shell.kubectl_debug",
        ExecShellChoice::DebugRestricted => "exec.shell.debug_restricted",
    }
}

/// Every key the protected-action functions above can give (for catalog completeness
/// tests).
pub const PROTECTED_KEYS: &[&str] = &[
    "protected.action.exec",
    "protected.action.send_file",
    "protected.action.upgrade_release",
    "protected.action.roll_back_release",
    "protected.action.delete",
    "protected.action.edit",
    "protected.action.scale",
    "protected.action.restart",
    "protected.action.cordon",
    "protected.action.uncordon",
    "protected.action.suspend",
    "protected.action.resume",
    "protected.action.trigger",
    "protected.action.refresh",
    "protected.action.refresh_hard",
    "protected.action.sync",
    "protected.action.sync_prune",
    "protected.action.resync",
    "protected.action.renew",
    "protected.action.rollback",
    "protected.action.rollback_to",
    "protected.action.roll_back_application",
    "protected.action.roll_back_application_prune",
    "protected.action.remove_finalizer",
    "protected.action.rollout_promote",
    "protected.action.rollout_promote_full",
    "protected.action.rollout_abort",
    "protected.action.rollout_retry",
    "protected.action.rollout_restart",
    "protected.action.policy_block",
    "protected.action.policy_warn",
    "protected.action.policy_observe",
    "protected.action.policy_except",
    "protected.action.policy_unexcept",
    "protected.action.force_delete",
    "protected.action.drain",
    "exec.shell.settings",
    "exec.shell.sh",
    "exec.shell.bash",
    "exec.shell.kubectl_debug",
    "exec.shell.debug_restricted",
];

/// Key of the label of an overview range in the range switch ("1 h", "24 h", "7 j").
pub fn overview_range_key(range: OverviewRange) -> &'static str {
    match range {
        OverviewRange::Hour => "overview.range.hour",
        OverviewRange::Day => "overview.range.day",
        OverviewRange::Week => "overview.range.week",
    }
}

/// Every key [`overview_range_key`] can give (for catalog completeness tests).
pub const OVERVIEW_KEYS: &[&str] = &[
    "overview.range.hour",
    "overview.range.day",
    "overview.range.week",
];

/// Key of a column header.
pub fn column_key(column: SortColumn) -> &'static str {
    match column {
        SortColumn::Severity => "column.severity",
        SortColumn::Name => "column.name",
        SortColumn::Namespace => "column.namespace",
        SortColumn::Ready => "column.ready",
        SortColumn::Status => "column.status",
        SortColumn::Restarts => "column.restarts",
        SortColumn::Cpu => "column.cpu",
        SortColumn::Memory => "column.memory",
        SortColumn::Filled => "column.filled",
        SortColumn::FullIn => "column.full_in",
        SortColumn::Node => "column.node",
        SortColumn::Age => "column.age",
        SortColumn::Store => "column.store",
        SortColumn::State => "column.state",
        SortColumn::LastSuccess => "column.last_success",
        // The header of a server column is its own name (never translated).
        SortColumn::Cell(_) => "column.cell",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codes::Code;

    #[test]
    fn keys_are_built_from_the_code() {
        assert_eq!(freshness_key(&Freshness::Untracked), "freshness.untracked");
    }

    #[test]
    fn connection_keys_are_listed() {
        let states = [
            ConnectionState::Offline,
            ConnectionState::Starting,
            ConnectionState::Connected,
            ConnectionState::Connecting {
                plugin: Some("aws".to_string()),
                stderr_tail: Vec::new(),
            },
            ConnectionState::Interactive {
                plugin: "aws".to_string(),
                url: Some("https://device.example".to_string()),
                device_code: None,
                stderr_tail: Vec::new(),
            },
        ];
        for state in &states {
            assert!(CONNECTION_KEYS.contains(&connection_state_key(state)));
        }
        assert_eq!(
            identity_key(&IdentityStatus::Unavailable),
            "identity.unavailable"
        );
    }

    #[test]
    fn protected_keys_are_listed() {
        for shell in [
            ExecShellChoice::Settings,
            ExecShellChoice::Sh,
            ExecShellChoice::Bash,
            ExecShellChoice::KubectlDebug,
            ExecShellChoice::DebugRestricted,
        ] {
            assert!(PROTECTED_KEYS.contains(&exec_shell_key(shell)));
        }
        let pod = crate::ObjectKey::namespaced(crate::Kind::Pod, "payments", "api-0");
        let actions = [
            ProtectedAction::Exec {
                pod: pod.clone(),
                container: "app".to_string(),
                shell: ExecShellChoice::Sh,
                language: String::new(),
            },
            ProtectedAction::SendFile {
                pod: pod.clone(),
                container: "app".to_string(),
                file: 1,
            },
            ProtectedAction::UpgradeRelease {
                release: pod.clone(),
                change: 1,
                revert: false,
            },
            ProtectedAction::RollBackRelease {
                release: pod.clone(),
                change: 1,
                revision: 2,
            },
            ProtectedAction::Delete {
                object: pod.clone(),
            },
            ProtectedAction::Edit {
                object: pod.clone(),
            },
            ProtectedAction::Scale {
                object: pod.clone(),
                replicas: 1,
            },
            ProtectedAction::Restart {
                object: pod.clone(),
            },
            ProtectedAction::Cordon {
                object: pod.clone(),
                unschedulable: true,
            },
            ProtectedAction::Cordon {
                object: pod.clone(),
                unschedulable: false,
            },
            ProtectedAction::Suspend {
                object: pod.clone(),
                suspend: true,
            },
            ProtectedAction::Suspend {
                object: pod.clone(),
                suspend: false,
            },
            ProtectedAction::Trigger {
                object: pod.clone(),
            },
            ProtectedAction::Refresh {
                object: pod.clone(),
                hard: false,
            },
            ProtectedAction::Refresh {
                object: pod.clone(),
                hard: true,
            },
            ProtectedAction::Sync {
                object: pod.clone(),
                prune: false,
            },
            ProtectedAction::Sync {
                object: pod.clone(),
                prune: true,
            },
            ProtectedAction::Resync {
                object: pod.clone(),
            },
            ProtectedAction::Renew {
                object: pod.clone(),
            },
            ProtectedAction::Rollback {
                object: pod.clone(),
                revision: None,
            },
            ProtectedAction::Rollback {
                object: pod.clone(),
                revision: Some(3),
            },
            ProtectedAction::RollBackApplication {
                object: pod.clone(),
                version: 12,
                prune: false,
            },
            ProtectedAction::RollBackApplication {
                object: pod.clone(),
                version: 12,
                prune: true,
            },
            ProtectedAction::RemoveFinalizer {
                object: pod.clone(),
                finalizer: "example.com/cleanup".to_string(),
            },
            ProtectedAction::ForceDelete {
                object: pod.clone(),
            },
            ProtectedAction::Drain {
                object: pod,
                language: String::new(),
            },
        ];
        let orders = RolloutOrder::ALL.map(|order| ProtectedAction::OrderRollout {
            object: actions[0].object().clone(),
            order,
        });
        let modes = PolicyMode::ALL.map(|mode| PolicyOrder::SetMode { mode });
        let exceptions = [
            PolicyOrder::Except {
                target: crate::compliance::ExceptionFor {
                    namespace: "shop".to_string(),
                    workload: None,
                },
                reason: "it moves".to_string(),
            },
            PolicyOrder::Unexcept {
                namespace: "shop".to_string(),
            },
        ];
        let changes =
            modes
                .into_iter()
                .chain(exceptions)
                .map(|order| ProtectedAction::OrderPolicy {
                    object: actions[0].object().clone(),
                    order,
                });
        let changes: Vec<ProtectedAction> = changes.collect();
        let actions: Vec<ProtectedAction> =
            actions.into_iter().chain(orders).chain(changes).collect();
        let mut seen = std::collections::BTreeSet::new();
        for action in &actions {
            assert!(PROTECTED_KEYS.contains(&protected_action_key(action)));
            seen.insert(protected_action_key(action));
        }
        // Each action, and each value of a cordon, a suspend, a refresh, a sync or a
        // rollback, has its own line.
        assert_eq!(seen.len(), actions.len());
        assert!(!PROTECTED_KEYS.iter().any(|key| key.contains("reveal")));
    }

    #[test]
    fn detail_keys_are_listed() {
        for tab in DetailTab::ALL {
            assert!(DETAIL_KEYS.contains(&detail_tab_key(tab)));
        }
        let states = [
            LogState::Connecting,
            LogState::WaitingToStart { reason: None },
            LogState::WaitingToStart {
                reason: Some("ContainerCreating".to_string()),
            },
            LogState::NoPod,
            LogState::Streaming,
            LogState::Paused { last_at: Some(1) },
            LogState::Paused { last_at: None },
            LogState::Ended,
            LogState::Cut {
                at: Some(1),
                code: Code::ReadFailed,
                params: crate::Params::new(),
            },
            LogState::Cut {
                at: None,
                code: Code::ReadFailed,
                params: crate::Params::new(),
            },
            LogState::Failed {
                code: Code::LogsNoPreviousContainer,
                params: crate::Params::new(),
            },
        ];
        for state in &states {
            assert!(DETAIL_KEYS.contains(&log_state_key(state)), "{state:?}");
        }
        for role in [
            ContainerRole::Init,
            ContainerRole::Sidecar,
            ContainerRole::Regular,
            ContainerRole::Ephemeral,
        ] {
            assert!(DETAIL_KEYS.contains(&container_role_key(role)));
        }
        assert_eq!(
            event_type_key(&DetailEventType::Warning),
            Some("event_type.warning")
        );
    }
}
