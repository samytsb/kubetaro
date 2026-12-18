//! UI commands applied to a table, and the stale command rule.
//!
//! Every command travels with the generations of the view the UI was showing. A command
//! from another context is stale and ignored. A command from an older view of the same
//! context still applies: commands name rows by key, never by position, so they keep
//! their meaning after the view moved on (a key that is no longer shown is ignored by
//! [`Table::select`]). A command that claims a view never published is ignored too.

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
        | Command::CancelProtectedAction
        | Command::ReviewEdit { .. }
        | Command::ShowSecretValues { .. }
        | Command::HideSecretValues
        | Command::OpenKind { .. }
        | Command::CloseKind
        | Command::SetKindNamespace { .. }
        | Command::Refresh
        | Command::SubscribeOverview { .. }
        | Command::UnsubscribeOverview
        | Command::SubscribeIssues
        | Command::UnsubscribeIssues
        | Command::RequestPortForward { .. }
        | Command::ConfirmPortForward { .. }
        | Command::CancelPortForward
        | Command::StopPortForward { .. }
        | Command::RemovePortForward { .. }
        | Command::AssistantAsk { .. }
        | Command::AssistantStop { .. }
        | Command::AssistantClear
        | Command::AssistantTest => None,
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
            | Command::CancelProtectedAction
            | Command::ReviewEdit { .. }
            | Command::ShowSecretValues { .. }
            | Command::HideSecretValues
            | Command::OpenKind { .. }
            | Command::CloseKind
            | Command::SetKindNamespace { .. }
            | Command::Refresh
            | Command::SubscribeOverview { .. }
            | Command::UnsubscribeOverview
            | Command::SubscribeIssues
            | Command::UnsubscribeIssues
            | Command::RequestPortForward { .. }
            | Command::ConfirmPortForward { .. }
            | Command::CancelPortForward
            | Command::StopPortForward { .. }
            | Command::RemovePortForward { .. }
            | Command::AssistantAsk { .. }
            | Command::AssistantStop { .. }
            | Command::AssistantClear
            | Command::AssistantTest => false,
        };
        if changed {
            CommandOutcome::Applied
        } else {
            CommandOutcome::Unchanged
        }
    }
}
