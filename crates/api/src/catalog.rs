//! Catalog keys.
//!
//! The UI renders every sentence from a string catalog (kd-catalog: one locale file per
//! language, English the default and the fallback). This module gives the key of each
//! entry, so that the UI and the locale files agree. Keys are dotted strings built from
//! [`crate::codes::Code::as_str`].

use crate::connection::{AccessLimitReason, ConnectionState, IdentityStatus};
use crate::detail::{
    ConditionState, ContainerRole, ContainerStateView, DetailEventType, DetailTab, LogState,
};
use crate::freshness::{AbsenceProof, Freshness};
use crate::overview::OverviewRange;
use crate::protected::{ExecShellChoice, HideReason, ProtectedAction, RevealedEncoding};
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
    "logs.state.connecting",
    "logs.state.waiting_reason",
    "logs.state.waiting",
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

/// Key of the action line of the confirmation dialog, which recalls the action.
/// Placeholders: `{key}` for a reveal; `{container}` and `{shell}` (rendered with
/// [`exec_shell_key`]) for an exec.
pub fn protected_action_key(action: &ProtectedAction) -> &'static str {
    match action {
        ProtectedAction::RevealKey { .. } => "protected.action.reveal",
        ProtectedAction::Exec { .. } => "protected.action.exec",
        ProtectedAction::Delete { .. } => "protected.action.delete",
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
    }
}

/// Key of the line shown when a revealed value was masked again.
pub fn hide_reason_key(reason: HideReason) -> &'static str {
    match reason {
        HideReason::Expired => "reveal.hidden.expired",
        HideReason::Asked => "reveal.hidden.asked",
        HideReason::Navigation => "reveal.hidden.navigation",
    }
}

/// Key of the label of a revealed value: nothing for text, "base64" for a value that is
/// not UTF-8.
pub fn revealed_encoding_key(encoding: RevealedEncoding) -> &'static str {
    match encoding {
        RevealedEncoding::Text => "reveal.encoding.text",
        RevealedEncoding::Base64 => "reveal.encoding.base64",
    }
}

/// Every key the protected-action functions above can give (for catalog completeness
/// tests).
pub const PROTECTED_KEYS: &[&str] = &[
    "protected.action.reveal",
    "protected.action.exec",
    "protected.action.delete",
    "exec.shell.settings",
    "exec.shell.sh",
    "exec.shell.bash",
    "exec.shell.kubectl_debug",
    "reveal.hidden.expired",
    "reveal.hidden.asked",
    "reveal.hidden.navigation",
    "reveal.encoding.text",
    "reveal.encoding.base64",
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
        ] {
            assert!(PROTECTED_KEYS.contains(&exec_shell_key(shell)));
        }
        for reason in [
            HideReason::Expired,
            HideReason::Asked,
            HideReason::Navigation,
        ] {
            assert!(PROTECTED_KEYS.contains(&hide_reason_key(reason)));
        }
        for encoding in [RevealedEncoding::Text, RevealedEncoding::Base64] {
            assert!(PROTECTED_KEYS.contains(&revealed_encoding_key(encoding)));
        }
        let reveal = ProtectedAction::RevealKey {
            secret: crate::ObjectKey::namespaced(crate::Kind::Secret, "payments", "db"),
            key: "password".to_string(),
        };
        assert!(PROTECTED_KEYS.contains(&protected_action_key(&reveal)));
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
            LogState::Streaming,
            LogState::Paused { last_at: Some(1) },
            LogState::Paused { last_at: None },
            LogState::Ended,
            LogState::Cut {
                at: Some(1),
                code: Code::WatchError,
            },
            LogState::Cut {
                at: None,
                code: Code::WatchError,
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
