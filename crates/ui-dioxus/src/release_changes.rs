//! A change of the Helm release open in the detail, without drawing: its upgrade, edited then
//! simulated, and its roll back to an older revision. Drawn by [`crate::ui::release_changes`].
//!
//! # Flow
//!
//! - "Mettre à jour…" and "Revenir en arrière…" (the line of the detail, the menu of a row,
//!   the palette) open the detail of the release with a change in the place of its Overview
//!   ([`start`]). They are offered once `helm` was found on this computer.
//! - [`follow`] keeps the host and the page together after each change of one or the other: it
//!   asks the host for what the page wants ([`ChangeUi::todo`]), takes what it read or
//!   simulated, and has it forget the change once the page is left.
//! - "Mettre à jour…" of what changes, or "Revenir à la révision 12…", asks the host for its
//!   popup ([`request`]). Once confirmed the change leaves the page: it runs, and the Overview
//!   shows how it goes. One that ends while its release is not on screen says so in a toast
//!   ([`tell`]).
//!
//! # Leaving a changed editor
//!
//! It asks first, as the editor of the YAML tab does ([`crate::edit::hold_leave`]). "Annuler"
//! does not: it says what it does.
//!
//! # Values
//!
//! The values of a release hold passwords. The text of the editor is an [`EditDraft`], whose
//! `Debug` form shows its length only; what was typed as an address, which can hold one too,
//! prints nothing. They go to the host by its own handle ([`ReleaseChanges`]), never in a
//! command.

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use kd_api::detail::{DetailSummary, DetailTab, DetailView};
use kd_api::edit::EditDraft;
use kd_api::helm::{ReleaseSummary, is_release};
use kd_api::helm_change::{
    ChangeGoal, ChangeId, ChangeProblem, ChangeStep, ChangeView, ChartSource, ChartVersions,
    KeptChart, OperationState, ReleaseOperation, UpgradeBase,
};
use kd_api::protected::ProtectedAction;
use kd_api::view::TableId;
use kd_api::{Command, ObjectKey};
use kd_catalog::release_changes::keys;
use kd_shell::release_changes::ReleaseChanges;

use crate::edit::Leave;
use crate::keys::{Effect, FocusTarget, KeyInput, KeyName, KeyOutcome, open_detail};
use crate::protected::Toast;
use crate::state::{DetailUi, Region, UiState};

/// The largest work of [`changed_lines`], in pairs of lines: past it, it counts every line
/// between the first and the last that differ.
const MAX_PAIRS: usize = 1_000_000;

/// What the UI owns about the changes of the release open in the detail.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ReleasePage {
    /// `helm` was looked for since the page opened.
    looked: bool,
    /// The change being prepared, in the place of the Overview.
    pub change: Option<ChangeUi>,
    /// "Arrêter…" was clicked for this change: the band asks.
    pub stop_asked: Option<ChangeId>,
}

/// What the user wants to do with the release.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wanted {
    /// Other values, another chart, or both.
    Upgrade,
    /// An older revision; `None`: the last one that worked.
    Rollback {
        /// Its number.
        to: Option<u32>,
    },
}

/// The change being prepared.
#[derive(Debug, Clone, PartialEq)]
pub struct ChangeUi {
    /// What the user wants.
    pub wanted: Wanted,
    /// What the host was asked: the latest revision then, and what to do.
    pub asked: Option<(u32, ChangeGoal)>,
    /// What the host says of it.
    pub view: Option<ChangeView>,
    /// The versions of the chart in the repositories of `helm`.
    pub versions: ChartVersions,
    /// The editor of an upgrade.
    pub draft: DraftUi,
    /// The objects unfolded, by their place in the review.
    pub open: Vec<usize>,
    /// What to ask the host next.
    pub todo: Vec<Ask>,
    /// A change of the page that would lose the text of the editor, waiting for the answer
    /// of "Abandonner les modifications ?".
    pub leaving: Option<Box<Leave>>,
}

/// What the page asks the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    /// Simulate the upgrade edited.
    Check,
    /// Go back to the editor.
    Back,
    /// Find the versions of the chart; `update`: read the repositories again first.
    Versions {
        /// On the network.
        update: bool,
    },
}

/// Where the chart of the upgrade comes from, among the four of the editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SourceKind {
    /// The one of the release.
    #[default]
    Kept,
    /// A repository `helm` knows.
    Repository,
    /// An address typed.
    Address,
    /// A folder or an archive of this computer.
    Local,
}

/// The editor of an upgrade.
#[derive(Clone, PartialEq, Default)]
pub struct DraftUi {
    /// What it started from; `None` until the host read it.
    pub base: Option<Arc<UpgradeBase>>,
    /// The values, the whole text.
    pub text: Arc<EditDraft>,
    /// How many of its lines differ from those it started from.
    pub lines: u64,
    /// Where the chart comes from.
    pub source: SourceKind,
    /// The version picked in a repository: the chart with its repository, and the version.
    pub picked: Option<(String, String)>,
    /// The address typed.
    pub reference: String,
    /// The version typed beside it; empty: the latest one.
    pub version: String,
    /// The folder or the archive picked.
    pub path: Option<PathBuf>,
    /// One of its fields has the focus: its keys type.
    pub typing: bool,
}

impl fmt::Debug for DraftUi {
    /// Neither the values nor the address, which can hold a password.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DraftUi")
            .field("text", &self.text)
            .field("lines", &self.lines)
            .field("source", &self.source)
            .field("typing", &self.typing)
            .finish()
    }
}

impl DraftUi {
    /// The editor starts from `base`: its values, and its chart when it can be used again.
    fn start(base: &Arc<UpgradeBase>) -> DraftUi {
        DraftUi {
            text: Arc::new(EditDraft::new(base.values.expose().to_string())),
            source: match base.kept {
                KeptChart::Whole => SourceKind::Kept,
                KeptChart::Depends(_) | KeptChart::Unreadable => SourceKind::Repository,
            },
            base: Some(Arc::clone(base)),
            ..DraftUi::default()
        }
    }

    /// Whether leaving the page would lose something: a value, or a chart picked.
    pub fn changed(&self) -> bool {
        self.lines > 0
            || self.picked.is_some()
            || self.path.is_some()
            || !self.reference.trim().is_empty()
    }

    /// The chart chosen; `None` while the choice is not complete.
    pub fn chart(&self) -> Option<ChartSource> {
        match self.source {
            SourceKind::Kept => Some(ChartSource::Kept),
            SourceKind::Repository => {
                let (chart, version) = self.picked.clone()?;
                Some(ChartSource::Repository { chart, version })
            }
            SourceKind::Address => {
                let reference = self.reference.trim();
                (!reference.is_empty()).then(|| ChartSource::Address {
                    reference: reference.to_string(),
                    version: self.version.trim().to_string(),
                })
            }
            SourceKind::Local => self.path.clone().map(ChartSource::Local),
        }
    }
}

impl ChangeUi {
    fn new(wanted: Wanted) -> ChangeUi {
        ChangeUi {
            wanted,
            asked: None,
            view: None,
            versions: ChartVersions::default(),
            draft: DraftUi::default(),
            open: Vec::new(),
            todo: Vec::new(),
            leaving: None,
        }
    }

    /// The change as the host says it, for a page drawn without a host.
    #[cfg(feature = "fixtures")]
    pub fn drawn(wanted: Wanted, view: ChangeView) -> ChangeUi {
        let mut change = ChangeUi::new(wanted);
        change.asked = Some((view.from, view.goal));
        change.take(view, ChartVersions::default());
        change
    }

    /// Whether it is an upgrade in its editor (its simulation included).
    pub fn edits(&self) -> bool {
        self.wanted == Wanted::Upgrade
            && self.view.as_ref().is_some_and(|view| {
                matches!(view.step, ChangeStep::Editing { .. } | ChangeStep::Checking)
            })
    }

    /// Whether leaving the page would lose what was typed.
    fn changed(&self) -> bool {
        self.wanted == Wanted::Upgrade && self.draft.changed()
    }

    /// Takes what the host says of it.
    fn take(&mut self, view: ChangeView, versions: ChartVersions) {
        if self.draft.base.is_none()
            && let Some(base) = &view.base
        {
            self.draft = DraftUi::start(base);
            // Nothing else can be picked: the versions are looked for at once.
            if self.draft.source == SourceKind::Repository {
                self.todo.push(Ask::Versions { update: false });
            }
        }
        // A change has its number before its review.
        let before = self.view.as_ref().filter(|view| view.review().is_some());
        if before.map(|view| view.id) != Some(view.id)
            && let Some(review) = view.review()
        {
            // The first object with something to say is unfolded.
            let first = review
                .objects
                .iter()
                .position(|object| !object.fields.is_empty());
            self.open = first.into_iter().collect();
        }
        self.view = Some(view);
        self.versions = versions;
    }
}

// ------------------------------------------------------------------ the page

fn page(ui: &UiState) -> Option<&DetailUi> {
    ui.detail
        .as_ref()
        .filter(|detail| detail.tab == DetailTab::Overview)
}

/// The change on screen, in the place of the Overview of its release.
pub fn change(ui: &UiState) -> Option<&ChangeUi> {
    page(ui).and_then(|detail| detail.release.change.as_ref())
}

/// The same, to change it.
pub fn change_mut(ui: &mut UiState) -> Option<&mut ChangeUi> {
    ui.detail
        .as_mut()
        .filter(|detail| detail.tab == DetailTab::Overview)
        .and_then(|detail| detail.release.change.as_mut())
}

/// Whether leaving the page would lose what was typed in the editor.
pub fn changed(ui: &UiState) -> bool {
    change(ui).is_some_and(ChangeUi::changed)
}

/// Whether a field of the page has the focus.
pub fn typing(detail: &DetailUi) -> bool {
    detail
        .release
        .change
        .as_ref()
        .is_some_and(|change| change.draft.typing)
}

/// "Mettre à jour…", "Revenir en arrière…" or "Revenir à la révision 14…" of `release`: its
/// detail opens, or shows, with that change in the place of its Overview.
pub fn start(ui: &mut UiState, table: TableId, release: ObjectKey, wanted: Wanted) -> Vec<Effect> {
    let edited = changed(ui) && ui.detail.as_ref().is_some_and(|open| open.key == release);
    if edited && wanted == Wanted::Upgrade {
        // It is what the page does already: what was typed stays.
        return Vec::new();
    }
    if edited {
        let mut next = ui.clone();
        let _ = cancel(&mut next);
        let effects = start(&mut next, table, release, wanted);
        ask_to_leave(ui, next, effects);
        return Vec::new();
    }
    let effects = open_detail(ui, table, release, DetailTab::Overview);
    if let Some(detail) = ui
        .detail
        .as_mut()
        .filter(|detail| is_release(detail.key.kind) && detail.tab == DetailTab::Overview)
    {
        detail.release.change = Some(ChangeUi::new(wanted));
        detail.release.stop_asked = None;
    }
    effects
}

/// "Annuler": the Overview comes back, and what was typed is dropped.
pub fn cancel(ui: &mut UiState) -> Vec<Effect> {
    let left = ui
        .detail
        .as_mut()
        .and_then(|detail| detail.release.change.take());
    if left.is_none() {
        return Vec::new();
    }
    ui.focus = Region::Detail;
    vec![Effect::Focus(FocusTarget::Detail)]
}

/// Escape on the page, out of a field: back to the editor from what changes, else back to the
/// Overview, after the question when something was typed.
pub fn key(ui: &mut UiState, input: &KeyInput) -> KeyOutcome {
    if !input.is(&KeyName::Escape) {
        return KeyOutcome::ignored();
    }
    let Some(shown) = change_mut(ui) else {
        return KeyOutcome::ignored();
    };
    if shown.draft.typing {
        shown.draft.typing = false;
        return KeyOutcome::handled(vec![Effect::Focus(FocusTarget::Detail)]);
    }
    let checked = shown
        .view
        .as_ref()
        .is_some_and(|view| matches!(view.step, ChangeStep::Checking | ChangeStep::Reviewed(_)));
    if shown.wanted == Wanted::Upgrade && checked {
        shown.todo.push(Ask::Back);
        return KeyOutcome::handled(Vec::new());
    }
    if !shown.changed() {
        return KeyOutcome::handled(cancel(ui));
    }
    let mut next = ui.clone();
    let effects = cancel(&mut next);
    ask_to_leave(ui, next, effects);
    KeyOutcome::handled(Vec::new())
}

/// "Abandonner les modifications ?" before the page becomes `next`.
fn ask_to_leave(ui: &mut UiState, next: UiState, effects: Vec<Effect>) {
    if let Some(shown) = change_mut(ui) {
        shown.leaving = Some(Box::new(Leave { next, effects }));
    }
}

/// Another revision to go back to was picked.
pub fn pick_revision(ui: &mut UiState, to: u32) {
    if let Some(shown) = change_mut(ui)
        && !matches!(shown.asked, Some((_, ChangeGoal::Rollback { to: asked })) if asked == to)
        && !sending(shown)
    {
        *shown = ChangeUi::new(Wanted::Rollback { to: Some(to) });
    }
}

/// Unfolds what changes in the object at `index`, or folds it.
pub fn toggle(ui: &mut UiState, index: usize) {
    if let Some(shown) = change_mut(ui) {
        match shown.open.iter().position(|open| *open == index) {
            Some(at) => drop(shown.open.remove(at)),
            None => shown.open.push(index),
        }
    }
}

/// "Recharger": the change starts again from the latest revision, and what was typed is
/// replaced.
pub fn reload(ui: &mut UiState) {
    if let Some(shown) = change_mut(ui) {
        *shown = ChangeUi::new(shown.wanted);
    }
}

/// "Voir ce qui change" and "Modifier".
pub fn ask(ui: &mut UiState, ask: Ask) {
    if let Some(shown) = change_mut(ui) {
        shown.draft.typing = false;
        shown.todo.push(ask);
    }
}

/// Whether the change was confirmed and is checked once more.
fn sending(change: &ChangeUi) -> bool {
    change
        .view
        .as_ref()
        .is_some_and(|view| view.step == ChangeStep::Sending)
}

/// The request of the popup of the change on screen, once what it does is known.
pub fn request(ui: &UiState) -> Option<Command> {
    let release = page(ui)?.key.clone();
    let view = change(ui)?.view.as_ref()?;
    view.review()?;
    let action = match view.goal {
        ChangeGoal::Upgrade => ProtectedAction::UpgradeRelease {
            release,
            change: view.id,
            revert: false,
        },
        ChangeGoal::Rollback { to } => ProtectedAction::RollBackRelease {
            release,
            change: view.id,
            revision: to,
        },
    };
    Some(Command::RequestProtectedAction { action })
}

// ------------------------------------------------------------------ the editor

/// Changes the editor, unless `helm` simulates what it holds.
fn draft_mut(ui: &mut UiState) -> Option<&mut DraftUi> {
    change_mut(ui)
        .filter(|change| {
            change
                .view
                .as_ref()
                .is_some_and(|view| matches!(view.step, ChangeStep::Editing { .. }))
        })
        .map(|change| &mut change.draft)
}

/// The values were typed.
pub fn input(ui: &mut UiState, text: String) {
    if let Some(draft) = draft_mut(ui) {
        let before = draft.base.as_ref().map_or("", |base| base.values.expose());
        draft.lines = changed_lines(before, &text);
        draft.text = Arc::new(EditDraft::new(text));
    }
}

/// "Rétablir": the values of the revision come back, the chart stays.
pub fn restore(ui: &mut UiState) {
    if let Some(draft) = draft_mut(ui)
        && let Some(base) = draft.base.clone()
    {
        draft.text = Arc::new(EditDraft::new(base.values.expose().to_string()));
        draft.lines = 0;
    }
}

/// A field took (`true`) or lost the focus.
pub fn focused(ui: &mut UiState, focused: bool) {
    if let Some(change) = change_mut(ui) {
        change.draft.typing = focused;
    }
    if focused {
        ui.focus = Region::Detail;
    }
}

/// One of the four places a chart comes from was picked. The versions are looked for the first
/// time theirs is.
pub fn choose(ui: &mut UiState, source: SourceKind) {
    let Some(draft) = draft_mut(ui) else {
        return;
    };
    draft.source = source;
    if let Some(change) = change_mut(ui)
        && source == SourceKind::Repository
        && change.versions.found.is_none()
        && !change.versions.reads
    {
        change.todo.push(Ask::Versions { update: false });
    }
}

/// Changes a field of the editor.
pub fn set(ui: &mut UiState, change: impl FnOnce(&mut DraftUi)) {
    if let Some(draft) = draft_mut(ui) {
        change(draft);
    }
}

/// How many lines of `after` are not in `before`, or the other way round when more went than
/// came: the least there is to read again.
pub fn changed_lines(before: &str, after: &str) -> u64 {
    let (before, after): (Vec<&str>, Vec<&str>) =
        (before.lines().collect(), after.lines().collect());
    let start = before
        .iter()
        .zip(&after)
        .take_while(|(old, new)| old == new)
        .count();
    let (before, after) = (&before[start..], &after[start..]);
    let end = before
        .iter()
        .rev()
        .zip(after.iter().rev())
        .take_while(|(old, new)| old == new)
        .count();
    let (before, after) = (&before[..before.len() - end], &after[..after.len() - end]);
    let longest = before.len().max(after.len());
    let kept = if before.len().saturating_mul(after.len()) > MAX_PAIRS {
        0
    } else {
        longest_common(before, after)
    };
    (longest - kept) as u64
}

/// The length of the longest list of lines both have, in order.
fn longest_common(before: &[&str], after: &[&str]) -> usize {
    let mut row = vec![0; after.len() + 1];
    for old in before {
        let mut corner = 0;
        for (index, new) in after.iter().enumerate() {
            let above = row[index + 1];
            row[index + 1] = if old == new {
                corner + 1
            } else {
                above.max(row[index])
            };
            corner = above;
        }
    }
    row[after.len()]
}

// ------------------------------------------------------------------ the host

/// The history of the release of `key`, once the detail has it.
pub fn history<'d>(detail: Option<&'d DetailView>, key: &ObjectKey) -> Option<&'d ReleaseSummary> {
    match &detail.filter(|detail| detail.key == *key)?.summary {
        DetailSummary::Resource(summary) => summary.release.as_deref(),
        _ => None,
    }
}

/// The revision `helm rollback` would take without a number, a failed one aside: the last one
/// that worked. `None`: the release has no older revision.
pub fn default_target(history: &ReleaseSummary) -> Option<u32> {
    let older = history.history.get(1..)?;
    older
        .iter()
        .find(|revision| matches!(revision.status.as_str(), "superseded" | "deployed"))
        .or(older.first())
        .map(|revision| revision.revision)
}

/// Keeps the host and the page together: after each change of the UI and each answer of the
/// host.
pub fn follow(host: &ReleaseChanges, ui: &mut UiState, detail: Option<&DetailView>) {
    let prepared = ui
        .detail
        .as_mut()
        .filter(|shown| is_release(shown.key.kind))
        .is_some_and(|shown| follow_page(host, shown, detail));
    if !prepared && host.view().is_some() {
        host.forget();
    }
}

/// Follows the page of a release; returns whether a change is prepared on it.
fn follow_page(host: &ReleaseChanges, shown: &mut DetailUi, detail: Option<&DetailView>) -> bool {
    if !std::mem::replace(&mut shown.release.looked, true) {
        // The user may just have installed it.
        host.look();
    }
    if shown.release.stop_asked.is_some_and(|asked| {
        !host
            .operations()
            .iter()
            .any(|operation| operation.id == asked && operation.can_stop())
    }) {
        shown.release.stop_asked = None;
    }
    if shown.tab != DetailTab::Overview {
        shown.release.change = None;
    }
    let Some(change) = shown.release.change.as_mut() else {
        return false;
    };
    let history = history(detail, &shown.key);
    let latest = history
        .and_then(ReleaseSummary::latest)
        .map(|latest| latest.revision);
    // Another revision came. Nothing typed is lost: the page starts again from it. Otherwise
    // the host says so when it is asked to simulate.
    if let (Some(latest), Some((from, _))) = (latest, change.asked)
        && latest > from
        && !change.changed()
        && !sending(change)
    {
        *change = ChangeUi::new(change.wanted);
    }
    if change.asked.is_none() {
        let goal = match change.wanted {
            Wanted::Upgrade => Some(ChangeGoal::Upgrade),
            Wanted::Rollback { to } => to
                .filter(|to| latest.is_some_and(|latest| *to < latest))
                .or_else(|| default_target(history?))
                .map(|to| ChangeGoal::Rollback { to }),
        };
        let (Some(from), Some(goal)) = (latest, goal) else {
            // Read yet to come, or nothing to go back to: the page says it.
            return false;
        };
        match goal {
            ChangeGoal::Upgrade => host.edit(&shown.key, from),
            ChangeGoal::Rollback { to } => host.compare(&shown.key, from, to),
        }
        change.asked = Some((from, goal));
    }
    for ask in std::mem::take(&mut change.todo) {
        match ask {
            Ask::Check => {
                if let Some(chart) = change.draft.chart() {
                    host.check(change.draft.text.as_str().to_string(), chart);
                }
            }
            Ask::Back => host.back(),
            Ask::Versions { update } => host.read_versions(update),
        }
    }
    let view = host
        .view()
        .filter(|view| view.release == shown.key && change.asked == Some((view.from, view.goal)));
    match view {
        Some(view) => {
            change.take(view, host.versions());
            // The base came: what the page wants next is asked at once.
            for ask in std::mem::take(&mut change.todo) {
                if let Ask::Versions { update } = ask {
                    host.read_versions(update);
                    change.versions = host.versions();
                }
            }
            true
        }
        // It was confirmed and runs: the Overview shows it.
        None => {
            shown.release.change = None;
            false
        }
    }
}

/// The toasts of the changes that ended: a success always, a failure when its release is not
/// on screen (its page keeps it until "Fermer"). Each is told once, and a failure hides the
/// successes that come with it: one toast shows at a time.
pub fn tell(host: &ReleaseChanges, ui: &mut UiState) -> Option<Toast> {
    let operations = host.operations();
    let known = |id: &ChangeId| operations.iter().any(|operation| operation.id == *id);
    ui.changes_told.retain(known);
    let on_screen = page(ui)
        .filter(|detail| detail.release.change.is_none())
        .map(|detail| detail.key.clone());
    let mut toast = None;
    let over = operations.iter().filter(|operation| !operation.runs());
    let (done, others): (Vec<_>, Vec<_>) =
        over.partition(|operation| operation.state == OperationState::Done);
    for operation in done.into_iter().chain(others) {
        if ui.changes_told.contains(&operation.id) {
            continue;
        }
        if operation.state == OperationState::Done {
            toast = Some(ended(operation));
            host.close(operation.id);
            continue;
        }
        ui.changes_told.push(operation.id);
        if on_screen.as_ref() != Some(&operation.release) {
            toast = Some(ended(operation));
        }
    }
    toast
}

fn ended(operation: &ReleaseOperation) -> Toast {
    let (text, to) = match (&operation.state, operation.goal) {
        (OperationState::Stopped, _) => (keys::TOAST_STOPPED, 0),
        (OperationState::Failed { .. }, _) => (keys::TOAST_FAILED, 0),
        (_, ChangeGoal::Upgrade) => (keys::TOAST_UPGRADED, 0),
        (_, ChangeGoal::Rollback { to }) => (keys::TOAST_ROLLED_BACK, to),
    };
    Toast::Release {
        text,
        name: operation.release.name.clone(),
        revision: operation.to,
        to,
    }
}

/// Whether a new read of the release helps after `problem`: "Recharger" is offered.
pub fn offers_reload(problem: &ChangeProblem) -> bool {
    matches!(
        problem,
        ChangeProblem::Changed
            | ChangeProblem::Pending
            | ChangeProblem::Offline
            | ChangeProblem::TimedOut
            | ChangeProblem::Unread { .. }
            | ChangeProblem::NoHelm
            | ChangeProblem::HelmUnusable
            | ChangeProblem::BadAnswer
    )
}

#[cfg(test)]
mod tests;
