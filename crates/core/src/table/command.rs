//! UI commands applied to a table, and the stale command rule.
//!
//! Every command travels with the generations of the view the UI was showing. A command
//! from another context is stale and ignored. A command from an older view of the same
//! context still applies: commands name rows by key, never by position, so they keep
//! their meaning after the view moved on (a key that is no longer shown is ignored by
//! [`Table::select`]). A table command that claims a view never published is ignored
//! too. A command about no table (an action, the detail, the logs) names its object by
//! key and may come from a view the engine does not count (a list of the generic
//! browser has its own counter): only its context makes it stale
//! ([`is_stale_message`]).

use kd_api::view::TableId;
use kd_api::{Command, CommandMessage, Generation};

use super::Table;
use super::row::TableRow;

/// What a command did to a table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandOutcome {
    /// The table changed: a new view must be published.
    Applied,
    /// The command was valid but changed nothing.
    Unchanged,
    /// The command is for another table, or for no table (`RequestChain`, the detail
    /// and log commands).
    OtherTable,
    /// The command is stale (another context, or a view never published): ignored.
    Stale,
}

/// Whether a command message is stale: its `context_gen` is not the current one, or it
/// is about a table and its `view_gen` is newer than the last view published
/// ([`is_stale_command`]). A command about no table is stale only from another context:
/// from a drawer over a list of the generic browser, the UI stamps it with that list's
/// view, which the engine never published.
pub fn is_stale_message(
    message: &CommandMessage,
    current_context_gen: u64,
    published_view_gen: u64,
) -> bool {
    if command_table(&message.body).is_none() {
        return message.generation.context_gen != current_context_gen;
    }
    is_stale_command(message.generation, current_context_gen, published_view_gen)
}

/// Whether a command is stale: its `context_gen` is not the current one, or its
/// `view_gen` is newer than the last view published.
pub fn is_stale_command(
    generation: Generation,
    current_context_gen: u64,
    published_view_gen: u64,
) -> bool {
    generation.context_gen != current_context_gen || generation.view_gen > published_view_gen
}

/// The table a command is for, `None` for commands that are not about a table.
pub fn command_table(command: &Command) -> Option<TableId> {
    match command {
        Command::SetFilter { table, .. }
        | Command::SetNamespace { table, .. }
        | Command::SetView { table, .. }
        | Command::SetSort { table, .. }
        | Command::Select { table, .. }
        | Command::ScrollStateChanged { table, .. }
        | Command::CheckRows { table, .. }
        | Command::Reorder { table } => Some(*table),
        Command::RequestChain { .. }
        | Command::Connection { .. }
        | Command::OpenDetail { .. }
        | Command::CloseDetail
        | Command::RequestYaml { .. }
        | Command::StartLogs { .. }
        | Command::PauseLogs
        | Command::ResumeLogs
        | Command::StopLogs
        | Command::RequestProtectedAction { .. }
        | Command::ConfirmProtectedAction { .. }
        | Command::OpenShell { .. }
        | Command::OpenDebugShell { .. }
        | Command::ChangeProtectedOption { .. }
        | Command::CancelProtectedAction
        | Command::RequestGroupAction { .. }
        | Command::ConfirmGroupAction { .. }
        | Command::CancelGroupAction
        | Command::StopGroupAction { .. }
        | Command::ReviewEdit { .. }
        | Command::ReviewCreate { .. }
        | Command::ConfirmCreate { .. }
        | Command::CancelCreate
        | Command::ShowSecretValues { .. }
        | Command::HideSecretValues
        | Command::ReadRelease { .. }
        | Command::HideRelease
        | Command::OpenKind { .. }
        | Command::CloseKind
        | Command::SetKindNamespace { .. }
        | Command::Refresh
        | Command::SubscribeOverview { .. }
        | Command::UnsubscribeOverview
        | Command::SubscribeIssues
        | Command::UnsubscribeIssues
        | Command::SubscribeChanges { .. }
        | Command::UnsubscribeChanges
        | Command::RequestPortForward { .. }
        | Command::ConfirmPortForward { .. }
        | Command::CancelPortForward
        | Command::StopPortForward { .. }
        | Command::RemovePortForward { .. }
        | Command::PinSavedForward { .. }
        | Command::ForgetSavedForward { .. }
        | Command::AssistantAsk { .. }
        | Command::AssistantStop { .. }
        | Command::AssistantClear
        | Command::AssistantTest
        | Command::ShowUsageHistory { .. }
        | Command::HideUsageHistory
        | Command::ShowVolumes { .. }
        | Command::HideVolumes
        | Command::WatchVolumes { .. }
        | Command::FindPrometheus
        | Command::AskAccess { .. }
        | Command::RefreshAccess
        | Command::LeaveAccess
        | Command::AskTalk { .. }
        | Command::RefreshTalk
        | Command::LeaveTalk
        | Command::AskSizing { .. }
        | Command::RefreshSizing
        | Command::ReadMoreSizing
        | Command::UnfoldSizing { .. }
        | Command::LeaveSizing
        | Command::AskUpgrade { .. }
        | Command::RefreshUpgrade
        | Command::ReadUpgradeManifests
        | Command::LeaveUpgrade
        | Command::AskScans { .. }
        | Command::RefreshScans
        | Command::ReadMoreScans { .. }
        | Command::OpenScan { .. }
        | Command::LeaveScans
        | Command::AskWorkloadScans { .. }
        | Command::RefreshWorkloadScans
        | Command::AskCompliance { .. }
        | Command::RefreshCompliance
        | Command::ReadMoreCompliance
        | Command::LeaveCompliance
        | Command::Compare { .. }
        | Command::Incident { .. } => None,
    }
}

impl<R: TableRow> Table<R> {
    /// Applies a command message unless it is stale ([`is_stale_command`]).
    pub fn handle_command(
        &mut self,
        message: &CommandMessage,
        current_context_gen: u64,
        published_view_gen: u64,
    ) -> CommandOutcome {
        if is_stale_command(message.generation, current_context_gen, published_view_gen) {
            return CommandOutcome::Stale;
        }
        self.apply_command(&message.body)
    }

    /// Applies a command to this table (generations already checked).
    pub fn apply_command(&mut self, command: &Command) -> CommandOutcome {
        if command_table(command) != Some(self.id()) {
            return CommandOutcome::OtherTable;
        }
        let changed = match command {
            Command::SetFilter { text, words, .. } => self.set_filter_with(text, words),
            Command::SetNamespace { namespace, .. } => self.set_namespace(namespace.clone()),
            Command::SetView { view, .. } => self.set_view(*view),
            Command::SetSort { sort, .. } => self.set_sort(*sort),
            Command::Select { key, .. } => self.select(key.clone()),
            Command::ScrollStateChanged { scrolled, .. } => self.set_scrolled(*scrolled),
            Command::Reorder { .. } => self.reorder(),
            Command::CheckRows { serial, change, .. } => self.check(*serial, change),
            Command::RequestChain { .. }
            | Command::Connection { .. }
            | Command::OpenDetail { .. }
            | Command::CloseDetail
            | Command::RequestYaml { .. }
            | Command::StartLogs { .. }
            | Command::PauseLogs
            | Command::ResumeLogs
            | Command::StopLogs
            | Command::RequestProtectedAction { .. }
            | Command::ConfirmProtectedAction { .. }
            | Command::OpenShell { .. }
            | Command::OpenDebugShell { .. }
            | Command::ChangeProtectedOption { .. }
            | Command::CancelProtectedAction
            | Command::RequestGroupAction { .. }
            | Command::ConfirmGroupAction { .. }
            | Command::CancelGroupAction
            | Command::StopGroupAction { .. }
            | Command::ReviewEdit { .. }
            | Command::ReviewCreate { .. }
            | Command::ConfirmCreate { .. }
            | Command::CancelCreate
            | Command::ShowSecretValues { .. }
            | Command::HideSecretValues
            | Command::ReadRelease { .. }
            | Command::HideRelease
            | Command::OpenKind { .. }
            | Command::CloseKind
            | Command::SetKindNamespace { .. }
            | Command::Refresh
            | Command::SubscribeOverview { .. }
            | Command::UnsubscribeOverview
            | Command::SubscribeIssues
            | Command::UnsubscribeIssues
            | Command::SubscribeChanges { .. }
            | Command::UnsubscribeChanges
            | Command::RequestPortForward { .. }
            | Command::ConfirmPortForward { .. }
            | Command::CancelPortForward
            | Command::StopPortForward { .. }
            | Command::RemovePortForward { .. }
            | Command::PinSavedForward { .. }
            | Command::ForgetSavedForward { .. }
            | Command::AssistantAsk { .. }
            | Command::AssistantStop { .. }
            | Command::AssistantClear
            | Command::AssistantTest
            | Command::ShowUsageHistory { .. }
            | Command::HideUsageHistory
            | Command::ShowVolumes { .. }
            | Command::HideVolumes
            | Command::WatchVolumes { .. }
            | Command::FindPrometheus
            | Command::AskAccess { .. }
            | Command::RefreshAccess
            | Command::LeaveAccess
            | Command::AskTalk { .. }
            | Command::RefreshTalk
            | Command::LeaveTalk
            | Command::AskSizing { .. }
            | Command::RefreshSizing
            | Command::ReadMoreSizing
            | Command::UnfoldSizing { .. }
            | Command::LeaveSizing
            | Command::AskUpgrade { .. }
            | Command::RefreshUpgrade
            | Command::ReadUpgradeManifests
            | Command::LeaveUpgrade
            | Command::AskScans { .. }
            | Command::RefreshScans
            | Command::ReadMoreScans { .. }
            | Command::OpenScan { .. }
            | Command::LeaveScans
            | Command::AskWorkloadScans { .. }
            | Command::RefreshWorkloadScans
            | Command::AskCompliance { .. }
            | Command::RefreshCompliance
            | Command::ReadMoreCompliance
            | Command::LeaveCompliance
            | Command::Compare { .. }
            | Command::Incident { .. } => false,
        };
        if changed {
            CommandOutcome::Applied
        } else {
            CommandOutcome::Unchanged
        }
    }
}
