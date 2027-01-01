//! The Issues screen (Triage, frame A1), without drawing: what the UI
//! owns about it (the tab, the highlighted issue, the folded groups, the pane), its
//! keyboard, the subscription, the words of a row (title sentence, area, age, "N
//! affected"), the stats of the healthy strip, and the "Check the permission" command.
//! Drawn by [`crate::ui::issues`].
//!
//! # Data
//!
//! The issue list comes from the host ([`kd_api::IssueList`], `Event::IssuesUpdated`),
//! computed from what it already holds; the UI subscribes once a context is open, for
//! the session ([`subscription`]), so that the sidebar entry shows the count of open
//! issues on every screen. The healthy strip and the recent events read the dashboard
//! summary and series (the overview subscription of the session).
//!
//! # Namespace and search
//!
//! The namespaces picked for every list narrow the screen ([`in_namespace`]): an issue
//! stays when its cause or one of the affected objects it names is in one of them.
//! Its search field (`/`, the rules of every list, [`kd_api::search`]) narrows it too
//! ([`narrowed`]): an issue stays when each term is in its title, its area, the kind,
//! state, name or namespace of its cause, or the name or namespace of an affected object
//! it names (an issue has no labels: a `key=value` term leaves none). Both are applied
//! once per new list or change, not at each render. The tabs count what stays; the
//! sidebar entry keeps the count of every namespace.
//!
//! # What is sent
//!
//! - `SubscribeIssues` once per context (with the overview subscription of the session),
//!   whatever the screen; leaving the screen sends `CloseDetail` when `w` asked for the
//!   detail of an Application or a Certificate.
//! - Moving the highlight (j/k, the arrows, a click), the tabs (`1` to `3`), folding a
//!   group: nothing. The pane draws from the list (the chain the core computed from its
//!   cached state is in it).
//! - Enter (or "Open <kind>") opens the detail of the cause, as from its list
//!   (`OpenDetail`); `w` on an Application or a Certificate asks for its detail
//!   (`OpenDetail`), as their views do; `s` opens a shell in the Pod of the chain (the
//!   protected flow, unchanged).
//!
//! # Keyboard (the list is the content region, Cmd+2; the pane is Cmd+3)
//!
//! - j/k, the arrows, Home and End move through the group headers and the rows; ← folds
//!   the group, → unfolds it, Enter on a header folds or unfolds it;
//! - `1` to `3`: Open, Watching, Resolved today; `/` the search field (Escape clears
//!   it, Enter keeps it; both give the focus back to the list);
//! - Enter (or `d`): the detail of the cause; `w`: the full "Why?" of an Application or
//!   a Certificate (or the pane, for another cause); `y`: "Copy chain"; Escape closes
//!   a detail opened from the list (`s`, the row menu), else the pane drawn as
//!   a drawer (the focus goes back to the list).
//! - In the pane: the chain keys ([`crate::keys`]), `w`, `y`, Escape back to the list.

use std::collections::BTreeSet;

use kd_api::chain::Certainty;
use kd_api::detail::DetailTab;
use kd_api::issues::{
    Affected, Issue, IssueArea, IssueId, IssueList, IssueReason, IssueSeverity, IssueSource,
    ResolvedIssue, VolumeFill,
};
use kd_api::overview::{OverviewBucket, OverviewSeries, OverviewSummary, Reading};
use kd_api::resources::{KindCategory, KindList, argo, cert_manager};
use kd_api::search::{SearchQuery, Searchable};
use kd_api::view::{ListView, NamespaceFilter, TableId};
use kd_api::volume_usage::VolumeLimit;
use kd_api::{Code, Command, Freshness, Kind, ObjectKey, UnixMillis};
use kd_catalog::Catalog;
use kd_catalog::issues::keys;

use crate::chain::{ChainFocus, CopyFormat};
use crate::keys::{Effect, FocusTarget, KeyContext, KeyInput, KeyName, KeyOutcome, focus_region};
use crate::state::{Region, Screen, UiState};
use crate::text::{Face, display_safe, face_width, middle_fit};

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

/// How many recent events the screen lists: the host sends as many of each namespace.
pub const EVENTS_SHOWN: usize = kd_api::overview::OVERVIEW_MAX_WARNINGS;

/// The tabs of the main bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum IssueTab {
    /// Critical and Needs attention.
    #[default]
    Open,
    /// The watched issues.
    Watching,
    /// The issues resolved today.
    Resolved,
}

impl IssueTab {
    /// The tabs in order (keys `1` to `3`).
    pub const ALL: [IssueTab; 3] = [IssueTab::Open, IssueTab::Watching, IssueTab::Resolved];

    /// Its name.
    pub fn label_key(self) -> &'static str {
        match self {
            IssueTab::Open => keys::TAB_OPEN,
            IssueTab::Watching => keys::TAB_WATCHING,
            IssueTab::Resolved => keys::TAB_RESOLVED,
        }
    }

    /// How many issues it holds (all of them, also those the list does not send).
    pub fn count(self, list: &IssueList) -> u32 {
        match self {
            IssueTab::Open => list.counts.open(),
            IssueTab::Watching => list.counts.watching,
            IssueTab::Resolved => list.counts.resolved,
        }
    }
}

/// The groups of the Open tab, each with its header.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum IssueGroup {
    /// "Critical".
    Critical,
    /// "Needs attention".
    NeedsAttention,
}

impl IssueGroup {
    /// The groups in order.
    pub const ALL: [IssueGroup; 2] = [IssueGroup::Critical, IssueGroup::NeedsAttention];

    /// The group of a severity (none for a watched issue).
    pub fn of(severity: IssueSeverity) -> Option<IssueGroup> {
        match severity {
            IssueSeverity::Critical => Some(IssueGroup::Critical),
            IssueSeverity::NeedsAttention => Some(IssueGroup::NeedsAttention),
            IssueSeverity::Watching => None,
        }
    }

    /// Its stable name (Dioxus keys).
    pub fn as_str(self) -> &'static str {
        match self {
            IssueGroup::Critical => "critical",
            IssueGroup::NeedsAttention => "attention",
        }
    }
}

/// A stop of the keyboard cursor of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stop {
    /// A group header.
    Header(IssueGroup),
    /// An issue row.
    Issue(IssueId),
}

/// What the UI owns about the Issues screen. The pane uses the slot of the detail
/// drawer ([`Region::Chain`], `ui.pane.open` over the list, `ui.pane.menu` for its "⋯").
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct IssuesUi {
    /// The tab shown.
    pub tab: IssueTab,
    /// The highlighted issue (the pane shows it); kept on an issue of the tab by
    /// [`reconcile`] (when it leaves the tab, on the issue that takes its place),
    /// `None` when the tab is empty.
    pub selected: Option<IssueId>,
    /// The keyboard cursor is on this group header (the pane keeps its issue).
    pub header: Option<IssueGroup>,
    /// The folded groups.
    pub folded: BTreeSet<IssueGroup>,
    /// The keyboard cursor of the "Why?" of the pane (a chain of the core, a one-node
    /// "Why?"); `None` means its starting point.
    pub cursor: Option<ChainFocus>,
    /// The sibling groups of the chain of the pane the user unfolded.
    pub expanded_groups: BTreeSet<u32>,
    /// "Other leads (n)" of the chain of the pane is unfolded.
    pub other_leads_open: bool,
    /// "Copy chain" copied the "Why?" of the pane in this form.
    pub copied: Option<CopyFormat>,
    /// The `kubectl auth can-i` command of the pane was copied.
    pub permission_copied: bool,
    /// The full "Why?" of the cause of the highlighted issue is shown (`w` on an
    /// Application or a Certificate): its detail was asked for.
    pub why: Option<ObjectKey>,
    /// The object whose detail `w` asked for and that was not closed yet (`CloseDetail`
    /// when the screen is left); the highlight moving to another issue keeps it.
    pub detail_sent: Option<ObjectKey>,
    /// The issues of the tab in drawing order at the last [`reconcile`] (folded groups
    /// included): where the highlight goes when its issue leaves the tab.
    pub order: Vec<IssueId>,
    /// The text of the search field (`/`): it narrows the list ([`narrowed`]). The
    /// field has the focus when the table of the screen (the Pods one, whose generation
    /// the subscription carries) has `filter_focused`, as the filter of a list.
    pub search: String,
    /// The issue highlighted was picked on another page: its row comes into view once it is
    /// drawn, whatever the scroll the list was left at.
    pub reveal: bool,
}

impl IssuesUi {
    /// Forgets the state of the pane (another issue is highlighted).
    fn reset_pane(&mut self) {
        self.reveal = false;
        self.cursor = None;
        self.expanded_groups.clear();
        self.other_leads_open = false;
        self.copied = None;
        self.permission_copied = false;
        self.why = None;
    }
}

// ---------------------------------------------------------------- the list

/// Whether `issue` belongs to one of `namespace`: its cause is in it, or one of the
/// affected objects it names (a Node or a store of the whole cluster shows in the
/// namespaces of the objects it breaks).
fn in_the_namespace(issue: &Issue, namespace: &NamespaceFilter) -> bool {
    let picked = |key: &ObjectKey| {
        key.namespace
            .as_deref()
            .is_some_and(|name| namespace.contains(name))
    };
    picked(&issue.cause.key) || issue.affected.sample.iter().any(picked)
}

/// What a search of the Issues screen reads of an issue ([`kd_api::search`]): the
/// words of its row and of its cause.
struct SearchedIssue<'a> {
    issue: &'a Issue,
    title: String,
    area: String,
}

impl Searchable for SearchedIssue<'_> {
    fn any_text(&self, found: &mut dyn FnMut(&str) -> bool) -> bool {
        let cause = &self.issue.cause;
        let key = |key: &ObjectKey, found: &mut dyn FnMut(&str) -> bool| {
            found(&key.name) || key.namespace.as_deref().is_some_and(&mut *found)
        };
        found(&self.title)
            || found(&self.area)
            || found(&cause.kind)
            || cause.state.as_deref().is_some_and(&mut *found)
            || key(&cause.key, found)
            || self
                .issue
                .affected
                .sample
                .iter()
                .any(|sample| key(sample, found))
    }
}

/// Whether `issue` holds every term of `query` (the words of its row in `catalog`, the
/// title as at `now`).
fn matches_search(catalog: &Catalog, issue: &Issue, query: &SearchQuery, now: UnixMillis) -> bool {
    query.is_empty()
        || query.matches(&SearchedIssue {
            issue,
            title: title(catalog, issue, now),
            area: area(catalog, issue.area),
        })
}

/// The issues of `list` in `namespace` (the namespaces picked for every list, not
/// empty), in the same order, counted again. The host sends a list cut to its first
/// issues: the issues of the namespaces beyond that cut are not known, so no "and n
/// more" shows.
pub fn in_namespace(list: &IssueList, namespace: &NamespaceFilter) -> IssueList {
    keep(list, |issue| in_the_namespace(issue, namespace))
}

/// The issues of `list` in `namespace` (empty: every namespace) that hold the terms of
/// `search` ([`kd_api::search`]; the titles in the language of `catalog`, as at the
/// time of the list), in the same order, counted again, without "and n more" (as
/// [`in_namespace`]).
pub fn narrowed(
    list: &IssueList,
    namespace: &NamespaceFilter,
    search: &str,
    catalog: &Catalog,
) -> IssueList {
    let query = SearchQuery::parse(search);
    keep(list, |issue| {
        (namespace.is_all() || in_the_namespace(issue, namespace))
            && matches_search(catalog, issue, &query, list.at)
    })
}

/// The issues of `list` that `stays` keeps, in the same order, counted again.
fn keep(list: &IssueList, stays: impl Fn(&Issue) -> bool) -> IssueList {
    let open: Vec<Issue> = list
        .open
        .iter()
        .filter(|issue| stays(issue))
        .cloned()
        .collect();
    let watching: Vec<Issue> = list
        .watching
        .iter()
        .filter(|issue| stays(issue))
        .cloned()
        .collect();
    let resolved: Vec<ResolvedIssue> = list
        .resolved
        .iter()
        .filter(|resolved| stays(&resolved.issue))
        .cloned()
        .collect();
    let count = |issues: usize| u32::try_from(issues).unwrap_or(u32::MAX);
    let of = |severity: IssueSeverity| {
        count(
            open.iter()
                .filter(|issue| issue.severity == severity)
                .count(),
        )
    };
    IssueList {
        at: list.at,
        pods: list.pods.clone(),
        counts: kd_api::issues::IssueCounts {
            critical: of(IssueSeverity::Critical),
            needs_attention: of(IssueSeverity::NeedsAttention),
            watching: count(watching.len()),
            resolved: count(resolved.len()),
        },
        open,
        more_open: 0,
        watching,
        more_watching: 0,
        resolved,
        resolved_since: list.resolved_since,
        unreadable: list.unreadable.clone(),
        failed: list.failed.clone(),
        unanswered: list.unanswered.clone(),
    }
}

/// What the host cut from each tab of its issue list: it sends at most
/// [`kd_api::issues::ISSUES_MAX_OPEN`] open issues, 50 watched, 50 resolved, and names
/// at most 20 affected objects per issue. For a tab it cut, how many issues it sent: a
/// namespace or a search looks among them only ([`narrowed`]), so the Issues screen
/// says so and never shows its all-clear there. `None`: the tab is whole.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HostCut {
    /// The Open tab.
    pub open: Option<u32>,
    /// The Watching tab.
    pub watching: Option<u32>,
    /// The Resolved today tab.
    pub resolved: Option<u32>,
}

impl HostCut {
    /// The cut of `list`, read once per list or narrowing (not per render): a tab with
    /// issues beyond the list ("and n more"), or with an issue that names only a sample
    /// of its affected objects.
    pub fn of(list: &IssueList) -> HostCut {
        let sampled = |issue: &&Issue| {
            usize::try_from(issue.affected.count).unwrap_or(usize::MAX)
                > issue.affected.sample.len()
        };
        let cut = |more: bool, tab: IssueTab| {
            let issues = tab_issues(list, tab);
            (more || issues.iter().any(sampled))
                .then(|| u32::try_from(issues.len()).unwrap_or(u32::MAX))
        };
        HostCut {
            open: cut(list.more_open > 0, IssueTab::Open),
            watching: cut(list.more_watching > 0, IssueTab::Watching),
            resolved: cut(resolved_more(list) > 0, IssueTab::Resolved),
        }
    }

    /// The cut of `tab`: how many issues the host sent there, when it cut it.
    pub fn tab(self, tab: IssueTab) -> Option<u32> {
        match tab {
            IssueTab::Open => self.open,
            IssueTab::Watching => self.watching,
            IssueTab::Resolved => self.resolved,
        }
    }
}

/// The issues of `tab`, in list order (a resolved issue as it was last seen).
pub fn tab_issues(list: &IssueList, tab: IssueTab) -> Vec<&Issue> {
    match tab {
        IssueTab::Open => list.open.iter().collect(),
        IssueTab::Watching => list.watching.iter().collect(),
        IssueTab::Resolved => list
            .resolved
            .iter()
            .map(|resolved| &resolved.issue)
            .collect(),
    }
}

/// The issues of a group of the Open tab.
pub fn group_issues(list: &IssueList, group: IssueGroup) -> Vec<&Issue> {
    list.open
        .iter()
        .filter(|issue| IssueGroup::of(issue.severity) == Some(group))
        .collect()
}

/// The number of issues of a group, all of them (the header count).
pub fn group_count(list: &IssueList, group: IssueGroup) -> u32 {
    match group {
        IssueGroup::Critical => list.counts.critical,
        IssueGroup::NeedsAttention => list.counts.needs_attention,
    }
}

/// The groups the Open tab draws: those with an issue, sent or not (a group whose
/// issues were all cut from the list still shows its header and its "and n more").
pub fn groups(list: &IssueList) -> Vec<IssueGroup> {
    IssueGroup::ALL
        .into_iter()
        .filter(|group| group_count(list, *group) > 0 || !group_issues(list, *group).is_empty())
        .collect()
}

/// The issues of a group the list does not carry ("and n more" under the group).
pub fn group_more(list: &IssueList, group: IssueGroup) -> u32 {
    let sent = u32::try_from(group_issues(list, group).len()).unwrap_or(u32::MAX);
    group_count(list, group).saturating_sub(sent)
}

/// The resolved issues the list does not carry ("and n more" on Resolved today).
pub fn resolved_more(list: &IssueList) -> u32 {
    let sent = u32::try_from(list.resolved.len()).unwrap_or(u32::MAX);
    list.counts.resolved.saturating_sub(sent)
}

/// The stops of the keyboard cursor, top to bottom: on the Open tab, each group header
/// then its rows (none when folded); on the other tabs, the rows.
pub fn stops(list: &IssueList, ui: &IssuesUi) -> Vec<Stop> {
    match ui.tab {
        IssueTab::Open => {
            let mut stops = Vec::new();
            for group in groups(list) {
                stops.push(Stop::Header(group));
                if !ui.folded.contains(&group) {
                    stops.extend(
                        group_issues(list, group)
                            .into_iter()
                            .map(|issue| Stop::Issue(issue.id.clone())),
                    );
                }
            }
            stops
        }
        tab => tab_issues(list, tab)
            .into_iter()
            .map(|issue| Stop::Issue(issue.id.clone()))
            .collect(),
    }
}

/// The issue of `id` in `tab`.
pub fn find<'a>(list: &'a IssueList, tab: IssueTab, id: &IssueId) -> Option<&'a Issue> {
    tab_issues(list, tab)
        .into_iter()
        .find(|issue| &issue.id == id)
}

/// The resolved issue of `id`.
pub fn find_resolved<'a>(list: &'a IssueList, id: &IssueId) -> Option<&'a ResolvedIssue> {
    list.resolved
        .iter()
        .find(|resolved| &resolved.issue.id == id)
}

/// The first issue a tab highlights: its first visible row, else its first issue.
fn first_issue<'a>(list: &'a IssueList, ui: &IssuesUi) -> Option<&'a Issue> {
    stops(list, ui)
        .into_iter()
        .find_map(|stop| match stop {
            Stop::Issue(id) => find(list, ui.tab, &id),
            Stop::Header(_) => None,
        })
        .or_else(|| tab_issues(list, ui.tab).into_iter().next())
}

/// The issues of `tab` in drawing order, folded groups included: on the Open tab the
/// rows of each group in turn (Critical first), elsewhere the list order.
fn drawing_order(list: &IssueList, tab: IssueTab) -> Vec<IssueId> {
    let issues = match tab {
        IssueTab::Open => groups(list)
            .into_iter()
            .flat_map(|group| group_issues(list, group))
            .collect(),
        tab => tab_issues(list, tab),
    };
    issues.into_iter().map(|issue| issue.id.clone()).collect()
}

/// The issue that takes the place of `old` once it left the tab: the first issue after
/// it in the drawing order `before` that is a visible row now (not in a folded group),
/// else the nearest one before it. `None` when `old` was not in `before` or no issue
/// of `before` is a visible row.
fn in_its_place(
    list: &IssueList,
    ui: &IssuesUi,
    before: &[IssueId],
    old: &IssueId,
) -> Option<IssueId> {
    let at = before.iter().position(|id| id == old)?;
    let rows: Vec<IssueId> = stops(list, ui)
        .into_iter()
        .filter_map(|stop| match stop {
            Stop::Issue(id) => Some(id),
            Stop::Header(_) => None,
        })
        .collect();
    before[at + 1..]
        .iter()
        .chain(before[..at].iter().rev())
        .find(|id| rows.contains(*id))
        .cloned()
}

/// The issue the pane shows: the highlighted one.
pub fn shown<'a>(list: Option<&'a IssueList>, ui: &IssuesUi) -> Option<&'a Issue> {
    let list = list?;
    find(list, ui.tab, ui.selected.as_ref()?)
}

/// Keeps the highlight on an issue of the tab when the list changes: the issue
/// highlighted while it is there; merged into another one, that one; else, once it
/// left the tab (resolved, moved to another tab, gone), the issue that takes its place
/// in the drawing order recorded at the last call ([`IssuesUi::order`]): the next
/// visible row, else the nearest one before it; without a recorded place, the first
/// issue of the tab; `None` on an empty tab. A new issue forgets the state of the pane.
/// A header cursor whose group emptied goes. Returns the DOM key of the row the
/// highlight moved to, to scroll it into view: the merged issue or the first issue, not
/// the issue that takes the place of the old one (the list keeps its scroll, the next
/// row moves up into the vacated place).
pub fn reconcile(ui: &mut UiState, list: Option<&IssueList>) -> Option<String> {
    let list = list?;
    let issues = &mut ui.issues;
    let before = std::mem::replace(&mut issues.order, drawing_order(list, issues.tab));
    if issues
        .header
        .is_some_and(|group| !groups(list).contains(&group) || issues.tab != IssueTab::Open)
    {
        issues.header = None;
    }
    let Some(old) = issues.selected.clone() else {
        let first = first_issue(list, issues).map(|issue| issue.id.clone());
        if first.is_some() {
            issues.selected = first;
            issues.reset_pane();
        }
        return None;
    };
    if find(list, issues.tab, &old).is_some() {
        return None;
    }
    let tab = tab_issues(list, issues.tab);
    let merged_into = tab
        .iter()
        .find(|issue| issue.members.contains(&old))
        .map(|issue| issue.id.clone());
    if let Some(into) = merged_into {
        let key = into.as_str().to_string();
        issues.selected = Some(into);
        issues.reset_pane();
        return Some(key);
    }
    if let Some(next) = in_its_place(list, issues, &before, &old) {
        issues.selected = Some(next);
        issues.reset_pane();
        return None;
    }
    let next = first_issue(list, issues).map(|issue| issue.id.clone());
    issues.selected = next.clone();
    issues.reset_pane();
    next.map(|id| id.as_str().to_string())
}

/// Highlights the issue `id`: the pane shows it (the drawer opens under 1 280 px).
/// Sends nothing.
pub fn select(ui: &mut UiState, id: IssueId) {
    // The one a cluster was opened for from "All my clusters" is waited for no more.
    ui.clusters.awaited = None;
    ui.issues.header = None;
    if ui.issues.selected.as_ref() != Some(&id) {
        ui.issues.selected = Some(id);
        ui.issues.reset_pane();
        ui.pane.menu = false;
    }
    ui.pane.open = true;
}

/// Shows the page as an issue whose cause is in `namespace` needs it: on the tab of the open
/// ones, with no search, no folded group, and every namespace when the ones picked would hide
/// it. The choice of namespaces saved for the context stays as it is.
pub fn uncover(ui: &mut UiState, namespace: Option<&str>) -> Vec<Effect> {
    ui.issues.tab = IssueTab::Open;
    ui.issues.search.clear();
    ui.issues.folded.clear();
    ui.table_mut(TableId::Pods).filter_draft.clear();
    if ui.namespace.is_all() || namespace.is_some_and(|own| ui.namespace.contains(own)) {
        return Vec::new();
    }
    let mut effects = crate::lists::set_namespace(ui, NamespaceFilter::all());
    effects.retain(|effect| !matches!(effect, Effect::SaveNamespaces(_)));
    effects
}

/// Shows `tab` (a click on its tab, `1` to `3`): its first issue is highlighted. Sends
/// nothing.
pub fn set_tab(ui: &mut UiState, tab: IssueTab, list: Option<&IssueList>) {
    if ui.issues.tab == tab {
        return;
    }
    ui.issues.tab = tab;
    ui.issues.header = None;
    ui.issues.selected = None;
    ui.issues.order.clear();
    ui.issues.reset_pane();
    ui.pane.menu = false;
    let _ = reconcile(ui, list);
}

/// Folds or unfolds `group` (a click on its header, Enter, ← and →). The highlight
/// stays (the pane keeps its issue). Sends nothing.
pub fn set_folded(ui: &mut UiState, group: IssueGroup, folded: bool) {
    if folded {
        ui.issues.folded.insert(group);
    } else {
        ui.issues.folded.remove(&group);
    }
}

/// The cause of a problem, as every place that names or opens it says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootCause {
    /// The object.
    pub key: ObjectKey,
    /// Its Kubernetes kind.
    pub kind: String,
    /// The core is not sure of it.
    pub probable: bool,
}

impl RootCause {
    /// The key of "Root cause", or of "Probable cause".
    pub fn label(&self) -> &'static str {
        if self.probable {
            kd_catalog::why::keys::PROBABLE_CAUSE
        } else {
            kd_catalog::keys::CHAIN_ROOT_CAUSE
        }
    }
}

/// The cause of `issue`: the object its chain ends on, the one the chain tags. The object
/// of the problem when it has no chain, and when the chain ends where it starts: that Pod
/// stands for all those of its workload.
pub fn root_cause(issue: &Issue) -> RootCause {
    let found = issue.chain_cause.as_ref();
    let end =
        issue.chain.as_deref().zip(found).filter(|(chain, cause)| {
            cause.object != chain.start && cause.object.kind != Kind::Owner
        });
    let (key, kind) = match end {
        Some((_, cause)) => (&cause.object, cause.object.kind.as_str()),
        None => (&issue.cause.key, issue.cause.kind.as_str()),
    };
    RootCause {
        key: key.clone(),
        kind: kind.to_string(),
        probable: found.is_some_and(|cause| cause.certainty == Certainty::Probable),
    }
}

/// What opens for `issue`, and its kind: its cause ([`root_cause`]), or the object of the
/// problem when that cause does not exist.
pub fn opened_object(issue: &Issue) -> (ObjectKey, String) {
    let root = root_cause(issue);
    let chain = issue.chain.as_deref().filter(|chain| {
        let mut nodes = chain.nodes.iter();
        nodes.any(|node| node.object == root.key && crate::chain::is_missing(node))
    });
    match chain {
        Some(_) if issue.cause.key != root.key => {
            (issue.cause.key.clone(), issue.cause.kind.clone())
        }
        Some(chain) => (chain.start.clone(), chain.start.kind.as_str().to_string()),
        None => (root.key, root.kind),
    }
}

/// A click on the row of `issue`: under 1 280 px it opens the drawer over the row, so
/// the second click of a double click lands in the drawer. The click is remembered (the
/// click guard of the lists, [`crate::keys::note_row_click`]): until it passes, the
/// clicks in the drawer are ignored and its double click opens the cause
/// ([`drawer_double_click`]).
pub fn note_row_click(ui: &mut UiState, issue: &Issue) {
    let (key, _) = opened_object(issue);
    // A docked pane covers nothing.
    if !ui.pane_docked() {
        crate::keys::note_row_click(ui, table_of(&key), key);
    }
}

/// A double click in the issue drawer: while the click guard of the row runs, it opens
/// the cause of that row, as the row's own double click does (nothing for an owner
/// kind the app cannot open, nothing once the guard has passed). `kinds`: the kinds the
/// cluster serves (the cause shows in its own list).
pub fn drawer_double_click(ui: &mut UiState, kinds: &KindList) -> Vec<Effect> {
    let Some(origin) = ui.drawer_click_origin().cloned() else {
        return Vec::new();
    };
    ui.row_click = None;
    if origin.key.kind == Kind::Owner {
        return Vec::new();
    }
    let list = crate::palette::list_screen(&origin.key, kinds);
    crate::drawer::open_object(ui, list, origin.key, DetailTab::Overview)
}

/// Opens the cause of `issue` ([`opened_object`]) in its drawer, over its own list when it has one
/// ([`crate::drawer::open_object`]; `kinds`: the kinds the cluster serves); nothing
/// for an owner kind the app cannot open. An object that does not go away opens on its Why
/// tab ([`opened_on`]).
pub fn open_cause(ui: &mut UiState, issue: &Issue, kinds: &KindList) -> Vec<Effect> {
    let (key, _) = opened_object(issue);
    if key.kind == Kind::Owner {
        return Vec::new();
    }
    let list = crate::palette::list_screen(&key, kinds);
    crate::drawer::open_object(ui, list, key, opened_on(issue))
}

/// The tab the cause of `issue` opens on: what keeps it, for an object that does not go away.
pub fn opened_on(issue: &Issue) -> DetailTab {
    match issue.reason {
        IssueReason::StuckDeletion => DetailTab::Why,
        _ => DetailTab::Overview,
    }
}

/// The menu of the row of `issue` ([`crate::row_menu`]): the actions of the object that the
/// row names, and "Copier la chaîne" when its pane shows the chain of that object. `None`
/// for an owner kind the app cannot open (no API path).
pub fn row_menu(issue: &Issue) -> Option<crate::row_menu::RowMenu> {
    let key = issue.cause.key.clone();
    if key.kind == Kind::Owner {
        return None;
    }
    let chain = crate::keys::has_chain(&key)
        && issue.chain.as_ref().is_some_and(|chain| chain.start == key);
    Some(crate::row_menu::RowMenu {
        issue: Some(issue.id.clone()),
        chain,
        ..crate::row_menu::RowMenu::new(key.clone(), table_of(&key))
    })
}

/// The table whose generation a command about `key` carries.
pub fn table_of(key: &ObjectKey) -> TableId {
    match key.kind {
        Kind::Pod => TableId::Pods,
        Kind::ExternalSecret => TableId::ExternalSecrets,
        _ => TableId::Resources,
    }
}

/// Whether the cause `key` has a full "Why?" read from its detail (an Argo CD
/// Application, a cert-manager Certificate): `w` asks for it.
pub fn has_full_why(key: &ObjectKey) -> bool {
    matches!(key.kind, Kind::Resource(id) if id == argo::applications() || id == cert_manager::certificates())
}

/// `w` on an issue whose cause is an Application or a Certificate: its detail is asked
/// for (`OpenDetail`, as their views do), once; the pane then draws its full "Why?".
pub fn ask_why(ui: &mut UiState, key: ObjectKey) -> Vec<Effect> {
    ui.issues.why = Some(key.clone());
    ui.issues.cursor = None;
    if ui.issues.detail_sent.as_ref() == Some(&key) {
        return Vec::new();
    }
    ui.issues.detail_sent = Some(key.clone());
    vec![Effect::Send {
        table: TableId::Resources,
        command: Command::OpenDetail { key },
    }]
}

/// A click on "See the full why" in the pane: [`ask_why`], unless it is the second
/// click of a double click on the row that just opened the drawer over it (the click
/// guard of the drawer, [`crate::keys::chain_click`]): that double click opens the
/// cause of the row, once ([`drawer_double_click`]).
pub fn full_why_click(ui: &mut UiState, key: ObjectKey) -> Vec<Effect> {
    crate::keys::chain_click(ui, |ui| ask_why(ui, key))
}

/// Whether a click in the pane acts: not while the click guard of the drawer runs (the
/// second click of a double click on the row that opened it). The copy button of
/// "Check the permission" copies nothing then.
pub fn pane_click_acts(ui: &UiState) -> bool {
    ui.drawer_click_origin().is_none()
}

/// Leaving the screen: the detail `w` asked for stops (`CloseDetail`), unless a
/// detail view is open (it closes its own).
pub fn close_why(ui: &mut UiState) -> Vec<Effect> {
    ui.issues.why = None;
    if ui.issues.detail_sent.take().is_none() || ui.detail.is_some() {
        return Vec::new();
    }
    vec![Effect::Send {
        table: TableId::Resources,
        command: Command::CloseDetail,
    }]
}

/// The subscription to send (`SubscribeIssues` once per context generation, whatever
/// the screen: it lasts the session, as the dashboard's, so that the sidebar entry of
/// the Issues screen shows its count on every screen), with what was sent then. `sent`
/// is the context generation of the last `SubscribeIssues` still in force.
pub fn subscription(sent: Option<u64>, context_gen: u64) -> Option<(Command, Option<u64>)> {
    match sent {
        Some(generation) if generation == context_gen => None,
        _ => Some((Command::SubscribeIssues, Some(context_gen))),
    }
}

// ---------------------------------------------------------------- keys

/// The cursor stop of the list: the header under the cursor, else the highlighted row.
fn current_stop(ui: &IssuesUi) -> Option<Stop> {
    match (ui.header, &ui.selected) {
        (Some(group), _) => Some(Stop::Header(group)),
        (None, Some(id)) => Some(Stop::Issue(id.clone())),
        (None, None) => None,
    }
}

/// The DOM key of a stop (its row or its group header), for its scroll into view.
pub fn stop_key(stop: &Stop) -> String {
    match stop {
        Stop::Header(group) => format!("g-{}", group.as_str()),
        Stop::Issue(id) => id.as_str().to_string(),
    }
}

/// Puts the cursor on `stop` (a header takes it, a row is highlighted) and scrolls it
/// into view.
fn go_to_stop(ui: &mut UiState, stop: Stop) -> Vec<Effect> {
    let key = stop_key(&stop);
    match stop {
        Stop::Header(group) => ui.issues.header = Some(group),
        Stop::Issue(id) => select(ui, id),
    }
    vec![Effect::RevealIssue(key)]
}

/// The group of the stop under the cursor (the header, or the group of the row).
fn current_group(list: &IssueList, ui: &IssuesUi) -> Option<IssueGroup> {
    if ui.tab != IssueTab::Open {
        return None;
    }
    match current_stop(ui)? {
        Stop::Header(group) => Some(group),
        Stop::Issue(id) => find(list, ui.tab, &id).and_then(|issue| IssueGroup::of(issue.severity)),
    }
}

/// The tab of a digit key (`1` to `3`); `None` for another key.
fn tab_key(input: &KeyInput) -> Option<Option<IssueTab>> {
    let index = crate::lists::digit(input)?;
    Some(IssueTab::ALL.get(index).copied())
}

/// Keys while the list has the focus (see the module documentation).
pub fn list_key(ui: &mut UiState, input: &KeyInput, cx: &KeyContext<'_>) -> KeyOutcome {
    // A detail opened from the list (`s` or the row menu on an issue) closes
    // first on Escape, as on the other lists: the focus goes back to where it was
    // opened from, and the pane of the issue shows again.
    if input.is(&KeyName::Escape) && ui.detail.is_some() {
        return KeyOutcome::handled(crate::keys::close_detail(ui));
    }
    let list = cx.issues;
    if input.is_char("/") {
        let table = ui.active_table();
        ui.table_mut(table).filter_focused = true;
        return KeyOutcome::handled(vec![Effect::Focus(FocusTarget::Filter)]);
    }
    if let Some(tab) = tab_key(input) {
        if let Some(tab) = tab {
            set_tab(ui, tab, list);
            return KeyOutcome::handled(crate::keys::focus_after_pick(ui));
        }
        return KeyOutcome::handled(Vec::new());
    }
    let Some(list) = list else {
        return KeyOutcome::ignored();
    };
    let stops = stops(list, &ui.issues);
    let current = current_stop(&ui.issues).and_then(|stop| {
        stops.iter().position(|s| *s == stop).or_else(|| {
            // The highlighted row is in a group folded with the mouse: the cursor is on
            // the header of its group.
            let group = current_group(list, &ui.issues)?;
            stops.iter().position(|s| *s == Stop::Header(group))
        })
    });
    let last = stops.len().checked_sub(1);
    let page = 10;
    let target = if input.is_char("j") || input.is(&KeyName::ArrowDown) {
        Some(current.map_or(0, |index| index + 1))
    } else if input.is_char("k") || input.is(&KeyName::ArrowUp) {
        Some(current.map_or(0, |index| index.saturating_sub(1)))
    } else if input.is(&KeyName::PageDown) {
        Some(current.map_or(0, |index| index + page))
    } else if input.is(&KeyName::PageUp) {
        Some(current.map_or(0, |index| index.saturating_sub(page)))
    } else if input.is(&KeyName::Home) {
        Some(0)
    } else if input.is(&KeyName::End) {
        last
    } else {
        None
    };
    if let Some(index) = target {
        let effects = match last.and_then(|last| stops.get(index.min(last)).cloned()) {
            Some(stop) => go_to_stop(ui, stop),
            None => Vec::new(),
        };
        return KeyOutcome::handled(effects);
    }
    if input.is(&KeyName::ArrowLeft) || input.is(&KeyName::ArrowRight) {
        let fold = input.is(&KeyName::ArrowLeft);
        if let Some(group) = current_group(list, &ui.issues) {
            set_folded(ui, group, fold);
            if fold {
                ui.issues.header = Some(group);
            }
        }
        return KeyOutcome::handled(Vec::new());
    }
    if input.is(&KeyName::Enter) || input.is_char("d") {
        if let Some(group) = ui.issues.header {
            if input.is(&KeyName::Enter) {
                let folded = ui.issues.folded.contains(&group);
                set_folded(ui, group, !folded);
            }
            return KeyOutcome::handled(Vec::new());
        }
        return match shown(Some(list), &ui.issues).cloned() {
            Some(issue) => KeyOutcome::handled(open_cause(ui, &issue, cx.kinds)),
            None => KeyOutcome::ignored(),
        };
    }
    if input.is_char("w") {
        return KeyOutcome::handled(w_key(ui, list, cx.kinds));
    }
    if input.is_char("Y") {
        return KeyOutcome::handled(vec![Effect::OpenIncident(None)]);
    }
    if input.is_char("y") {
        if !cx.chain_shown {
            return KeyOutcome::ignored();
        }
        return KeyOutcome::handled(vec![Effect::CopyChain(CopyFormat::Markdown)]);
    }
    if input.is(&KeyName::Escape) {
        if ui.pane.open && !ui.pane_docked() {
            return KeyOutcome::handled(close_pane(ui));
        }
        if ui.issues.header.take().is_some() {
            return KeyOutcome::handled(Vec::new());
        }
        return KeyOutcome::ignored();
    }
    KeyOutcome::ignored()
}

/// `w`: the full "Why?" of an Application or a Certificate (its detail), back to the
/// one-node "Why?" when it is shown; for an object that does not go away, its detail on what
/// keeps it; for another cause, the pane takes the focus (its "Why?" is there already).
fn w_key(ui: &mut UiState, list: &IssueList, kinds: &KindList) -> Vec<Effect> {
    let Some(issue) = shown(Some(list), &ui.issues) else {
        return Vec::new();
    };
    if opened_on(issue) == DetailTab::Why {
        let issue = issue.clone();
        return open_cause(ui, &issue, kinds);
    }
    let cause = issue.cause.key.clone();
    if has_full_why(&cause) && issue.chain.is_none() {
        if ui.issues.why.as_ref() == Some(&cause) {
            ui.issues.why = None;
            ui.issues.cursor = None;
            return Vec::new();
        }
        ui.pane.open = true;
        return ask_why(ui, cause);
    }
    ui.pane.open = true;
    if ui.pane_visible() && ui.focus != Region::Chain {
        return focus_region(ui, Region::Chain);
    }
    Vec::new()
}

/// Escape in the pane, or in the list over which it lies as a drawer: the drawer
/// closes, the issue stays highlighted and the list takes the focus.
pub fn close_pane(ui: &mut UiState) -> Vec<Effect> {
    ui.pane.open = false;
    ui.pane.menu = false;
    ui.row_click = None;
    ui.chain_copy_pending = None;
    focus_region(ui, Region::Table)
}

/// Keys while the pane has the focus: Escape gives the focus back to the list (and
/// closes the drawer), `w` and the tabs as in the list, then the chain keys.
pub fn pane_key(ui: &mut UiState, input: &KeyInput, cx: &KeyContext<'_>) -> KeyOutcome {
    if input.is(&KeyName::Escape) {
        return KeyOutcome::handled(close_pane(ui));
    }
    if let Some(tab) = tab_key(input) {
        if let Some(tab) = tab {
            set_tab(ui, tab, cx.issues);
            return KeyOutcome::handled(crate::keys::focus_after_pick(ui));
        }
        return KeyOutcome::handled(Vec::new());
    }
    if input.is_char("Y") {
        return KeyOutcome::handled(vec![Effect::OpenIncident(None)]);
    }
    if input.is_char("w") {
        let Some(list) = cx.issues else {
            return KeyOutcome::handled(Vec::new());
        };
        let issue = shown(Some(list), &ui.issues).cloned();
        return match issue {
            Some(issue)
                if opened_on(&issue) == DetailTab::Why
                    || (has_full_why(&issue.cause.key) && issue.chain.is_none()) =>
            {
                KeyOutcome::handled(w_key(ui, list, cx.kinds))
            }
            _ => KeyOutcome::handled(Vec::new()),
        };
    }
    crate::keys::chain_move_key(ui, input, cx)
}

// ---------------------------------------------------------------- words

/// "2h 41m", "19h", "6m", "3d": how long an issue has lasted (kubectl units in every
/// language, as the ages of the lists).
pub fn duration(millis: i64) -> String {
    let millis = millis.max(0);
    if millis < HOUR {
        return format!("{}m", (millis / MINUTE).max(if millis > 0 { 1 } else { 0 }));
    }
    if millis < 10 * HOUR {
        let hours = millis / HOUR;
        let minutes = (millis % HOUR) / MINUTE;
        return if minutes == 0 {
            format!("{hours}h")
        } else {
            format!("{hours}h {minutes}m")
        };
    }
    if millis < 2 * DAY {
        return format!("{}h", millis / HOUR);
    }
    format!("{}d", millis / DAY)
}

/// The Kubernetes plural of a kind name (`Pods`, `ExternalSecrets`), the name itself for
/// one object.
pub fn kind_word(kind: &str, count: u32) -> String {
    if count == 1 {
        return kind.to_string();
    }
    if kind.ends_with('s') || kind.ends_with('x') {
        format!("{kind}es")
    } else {
        format!("{kind}s")
    }
}

/// The name of a provider of a store, as people say it ("Vault"), else its key.
fn provider_name(catalog: &Catalog, provider: Option<&str>) -> String {
    let provider = provider.unwrap_or_default();
    match kd_catalog::issues::provider_key(provider) {
        Some(key) => catalog.text(key),
        None => display_safe(provider).into_owned(),
    }
}

/// The title sentence of an issue (the row and the `h2` of the pane): one catalog
/// sentence per reason with the names of the issue; a merged issue whose cause is not
/// an issue of its own reads the rule sentence of the chain (as the cause banner and
/// the "Why?" do).
pub fn title(catalog: &Catalog, issue: &Issue, now: UnixMillis) -> String {
    let cause = &issue.cause;
    let name = cause.key.name.as_str();
    let kind = cause.kind.as_str();
    let state = cause.state.as_deref().unwrap_or_default();
    let named = |key: &str| catalog.text_with(key, &[("name", name)]);
    let text = match issue.reason {
        IssueReason::SecretStoreDenied => catalog.text_with(
            keys::TITLE_STORE_DENIED,
            &[
                (
                    "provider",
                    &provider_name(catalog, issue.facts.provider.as_deref()),
                ),
                ("name", name),
                ("kind", kind),
            ],
        ),
        IssueReason::SecretStoreNotReady => catalog.text_with(
            keys::TITLE_STORE_NOT_READY,
            &[("name", name), ("kind", kind)],
        ),
        IssueReason::ExternalSecretFailing => named(keys::TITLE_SYNC_FAILING),
        IssueReason::ExternalSecretLate => named(keys::TITLE_SYNC_LATE),
        IssueReason::CrashLoopBackOff => named(keys::TITLE_CRASH_LOOP),
        IssueReason::ImagePull => named(keys::TITLE_IMAGE_PULL),
        IssueReason::CannotStart => catalog.text_with(
            keys::TITLE_CANNOT_START,
            &[("name", name), ("reason", state)],
        ),
        IssueReason::ContainerFailed => catalog.text_with(
            keys::TITLE_CONTAINER_FAILED,
            &[("name", name), ("reason", state)],
        ),
        IssueReason::Evicted => named(keys::TITLE_EVICTED),
        IssueReason::Unschedulable => named(keys::TITLE_UNSCHEDULABLE),
        IssueReason::DeploymentUnavailable => {
            let unavailable = issue
                .facts
                .replicas
                .map_or(0, |replicas| replicas.unavailable());
            catalog.text_count(
                keys::TITLE_UNAVAILABLE,
                u64::from(unavailable),
                &[("name", name)],
            )
        }
        IssueReason::NodeNotReady => {
            let state = if state.is_empty() { "NotReady" } else { state };
            catalog.text_with(keys::TITLE_NODE, &[("name", name), ("state", state)])
        }
        IssueReason::ClaimPending => named(keys::TITLE_CLAIM_PENDING),
        IssueReason::VolumeNearlyFull => match issue.facts.volume {
            Some(VolumeFill { limit, filled }) => {
                let key = match limit {
                    VolumeLimit::Bytes => keys::TITLE_VOLUME_FULL,
                    VolumeLimit::Inodes => keys::TITLE_VOLUME_INODES,
                };
                let share = crate::volume_words::share(catalog, &filled);
                catalog.text_with(key, &[("name", name), ("share", &share)])
            }
            None => catalog.text_with(keys::TITLE_UNKNOWN, &[("kind", kind), ("name", name)]),
        },
        IssueReason::CertificateNotReady | IssueReason::CertificateRenewalOverdue => {
            named(keys::TITLE_CANNOT_RENEW)
        }
        IssueReason::CertificateNeverIssued => named(keys::TITLE_CANNOT_ISSUE),
        IssueReason::CertificateExpired => named(keys::TITLE_EXPIRED),
        IssueReason::CertificateExpiring => {
            let left = issue
                .facts
                .expires_at
                .map(|at| duration(at - now))
                .unwrap_or_default();
            catalog.text_with(keys::TITLE_EXPIRES, &[("name", name), ("duration", &left)])
        }
        IssueReason::ApplicationDegraded => named(keys::TITLE_APP_DEGRADED),
        IssueReason::ApplicationMissing => named(keys::TITLE_APP_MISSING),
        IssueReason::ApplicationOutOfSync => named(keys::TITLE_APP_OUT_OF_SYNC),
        IssueReason::ApplicationProgressing => named(keys::TITLE_APP_PROGRESSING),
        IssueReason::ApplicationSuspended => named(keys::TITLE_APP_SUSPENDED),
        IssueReason::ChainCause => match issue.facts.chain_rule {
            Some(rule) => catalog.message(rule, &issue.facts.chain_params, now),
            None => catalog.text_with(keys::TITLE_UNKNOWN, &[("kind", kind), ("name", name)]),
        },
        IssueReason::StuckDeletion => named(keys::TITLE_STUCK_DELETION),
        IssueReason::Unknown => {
            catalog.text_with(keys::TITLE_UNKNOWN, &[("kind", kind), ("name", name)])
        }
    };
    display_safe(&text).into_owned()
}

/// `ns/name` of the cause, in mono (the name alone for a cluster-scoped object).
pub fn qualified(key: &ObjectKey) -> String {
    let text = match &key.namespace {
        Some(namespace) => format!("{namespace}/{}", key.name),
        None => key.name.clone(),
    };
    display_safe(&text).into_owned()
}

/// The area column: the sidebar section of the kind of the cause.
pub fn area(catalog: &Catalog, area: IssueArea) -> String {
    match area {
        IssueArea::ExternalSecrets => catalog.text(kd_catalog::keys::NAV_EXTERNAL_SECRETS),
        IssueArea::Workloads => catalog.category_label(KindCategory::Workloads),
        IssueArea::Configuration => catalog.category_label(KindCategory::Config),
        IssueArea::ArgoCd => catalog.text(kd_catalog::kinds::argo::keys::TITLE),
        IssueArea::CertManager => catalog.text(kd_catalog::kinds::cert_manager::keys::TITLE),
        IssueArea::Cluster => catalog.category_label(KindCategory::Cluster),
        IssueArea::Storage => catalog.category_label(KindCategory::Storage),
    }
}

/// "6 affected".
pub fn affected_chip(catalog: &Catalog, affected: &Affected) -> String {
    catalog.text_count(keys::AFFECTED, u64::from(affected.count), &[])
}

/// The short breakdown of the pane: its first part when it says what fails ("3 Pods
/// can't start"); nothing for objects that only stand on the path of the chain, nor for
/// a cause that is its only affected object ("1 object" says it all).
pub fn breakdown(catalog: &Catalog, affected: &Affected) -> Option<String> {
    let part = affected.breakdown.first()?;
    let key = match part.reason? {
        IssueReason::CannotStart => keys::PART_CANNOT_START,
        IssueReason::CrashLoopBackOff => keys::PART_CRASH_LOOP,
        IssueReason::ImagePull => keys::PART_IMAGE_PULL,
        IssueReason::ContainerFailed => keys::PART_FAILING,
        IssueReason::Evicted => keys::PART_EVICTED,
        IssueReason::Unschedulable => keys::PART_UNSCHEDULED,
        IssueReason::ExternalSecretFailing => keys::PART_NOT_SYNCING,
        _ => return None,
    };
    if part.count <= 1 && affected.count <= 1 {
        return None;
    }
    let kinds = kind_word(&display_safe(&part.kind), part.count);
    Some(catalog.text_count(key, u64::from(part.count), &[("kinds", &kinds)]))
}

/// "6 objects · 3 Pods can't start": the value of "Affected" in the pane.
pub fn affected_text(catalog: &Catalog, affected: &Affected) -> String {
    let objects = catalog.text_count(
        kd_catalog::why::keys::OBJECTS,
        u64::from(affected.count),
        &[],
    );
    match breakdown(catalog, affected) {
        Some(part) => format!("{objects} · {part}"),
        None => objects,
    }
}

/// The age column of a row: how long it has lasted; for a resolved issue, how long it
/// lasted. Empty when the start is unknown.
pub fn age(issue: &Issue, now: UnixMillis) -> String {
    issue
        .since
        .map(|since| duration(now - since))
        .unwrap_or_default()
}

/// The eyebrow of the pane: "Critical · since 06:05 · 2h 41m", "Watching · seen since
/// 06:05 · 6m", "Resolved · cleared at 14:02 · lasted 1h 12m".
pub fn eyebrow(
    catalog: &Catalog,
    issue: &Issue,
    resolved: Option<&ResolvedIssue>,
    now: UnixMillis,
) -> String {
    let mut parts = Vec::new();
    if let Some(resolved) = resolved {
        parts.push(catalog.text(keys::RESOLVED));
        parts.push(catalog.text_with(
            keys::CLEARED_AT,
            &[("time", &catalog.date_time(resolved.cleared_at, now))],
        ));
        if let Some(lasted) = resolved.lasted {
            parts.push(catalog.text_with(keys::LASTED, &[("duration", &duration(lasted))]));
        }
        return parts.join(" · ");
    }
    parts.push(catalog.text(match issue.severity {
        IssueSeverity::Critical => kd_catalog::why::keys::CRITICAL,
        IssueSeverity::NeedsAttention => kd_catalog::why::keys::ATTENTION,
        IssueSeverity::Watching => keys::WATCHING,
    }));
    if let (Some(at), Some(since)) = (issue.since, since(catalog, issue, now)) {
        parts.push(since);
        parts.push(duration(now - at));
    }
    parts.join(" · ")
}

/// "since 06:05", or "seen since 06:05" when the cluster did not give the start; nothing
/// when nobody knows.
pub fn since(catalog: &Catalog, issue: &Issue, now: UnixMillis) -> Option<String> {
    let key = if issue.since_observed {
        keys::SEEN_SINCE
    } else {
        kd_catalog::why::keys::SINCE
    };
    issue
        .since
        .map(|since| catalog.text_with(key, &[("time", &catalog.date_time(since, now))]))
}

/// "cleared at 14:02" and "lasted 1h 12m": the two times of a resolved row.
pub fn resolved_times(
    catalog: &Catalog,
    resolved: &ResolvedIssue,
    now: UnixMillis,
) -> (String, Option<String>) {
    let cleared = catalog.text_with(
        keys::CLEARED_AT,
        &[("time", &catalog.date_time(resolved.cleared_at, now))],
    );
    let lasted = resolved
        .lasted
        .map(|lasted| catalog.text_with(keys::LASTED, &[("duration", &duration(lasted))]));
    (cleared, lasted)
}

/// [`title`] within `room` px at `size`: the name gives way in its middle first, then the words
/// before the state, and the state stays whole.
pub fn cut_title(
    catalog: &Catalog,
    issue: &Issue,
    now: UnixMillis,
    room: f64,
    size: f64,
) -> String {
    let width = |text: &str| face_width(text, size, Face::Strong);
    let fit = |text: &str, room: f64| middle_fit(text, room, size, Face::Strong).into_owned();
    let title = title(catalog, issue, now);
    let name = display_safe(&issue.cause.key.name);
    let over = width(&title) - room;
    let title = title.replacen(&*name, &fit(&name, width(&name) - over), 1);
    let state = display_safe(issue.cause.state.as_deref().unwrap_or_default());
    let words = title.strip_suffix(&*state).unwrap_or(&title);
    let state = &title[words.len()..];
    // The width of the state without its pixel for the rounding, which the words have too.
    let left = room - (width(state) - 1.0);
    format!("{}{state}", fit(words, left))
}

/// `object`, `ns/name`, within `room`: the name gives way in its middle first, then the
/// namespace, and the `/` stays. Half of the room is for the name: it tells two objects apart.
/// `width` measures a text in the unit of `room`, and `fit` cuts one.
pub fn cut_object(
    object: &str,
    room: f64,
    width: impl Fn(&str) -> f64,
    fit: impl Fn(&str, f64) -> String,
) -> String {
    let Some((namespace, name)) = object.split_once('/') else {
        return fit(object, room);
    };
    let name = fit(name, (room - width(namespace) - width("/")).max(room / 2.0));
    let namespace = fit(namespace, room - width("/") - width(&name));
    format!("{namespace}/{name}")
}

/// The name of a source; `None`: the Events.
fn source_key(source: Option<IssueSource>) -> &'static str {
    let Some(source) = source else {
        return keys::SOURCE_EVENTS;
    };
    match source {
        IssueSource::Pods => keys::SOURCE_PODS,
        IssueSource::ExternalSecrets => keys::SOURCE_EXTERNAL_SECRETS,
        IssueSource::SecretStores => keys::SOURCE_SECRET_STORES,
        IssueSource::Deployments => keys::SOURCE_DEPLOYMENTS,
        IssueSource::Nodes => keys::SOURCE_NODES,
        IssueSource::PersistentVolumeClaims => keys::SOURCE_CLAIMS,
        IssueSource::Applications => keys::SOURCE_APPLICATIONS,
        IssueSource::Certificates => keys::SOURCE_CERTIFICATES,
    }
}

/// "Can't read Events: forbidden", or "Can't read Events" when it was no refusal, in place of
/// the word that says there is none.
pub fn events_unread(catalog: &Catalog, refused: bool) -> String {
    let source = None;
    not_read(catalog, &[Unread { source, refused }])
}

// ---------------------------------------------------------------- the healthy strip

/// A source of the page that was not read, and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unread {
    /// The source; `None`: the Events.
    pub source: Option<IssueSource>,
    /// The account may not read it; else its reading failed.
    pub refused: bool,
}

/// The sources of the page that were refused, then those that could not be read. A kind that the
/// cluster does not serve has nothing to read.
pub fn unread(list: Option<&IssueList>, summary: Option<&OverviewSummary>) -> Vec<Unread> {
    /// Whether `reading` was refused, or failed.
    fn missing<T>(reading: &Reading<T>) -> Option<bool> {
        match reading {
            Reading::Forbidden { .. } => Some(true),
            Reading::Failed { code, .. } if *code != Code::DetailNotFound => Some(false),
            _ => None,
        }
    }
    let mut found: Vec<Unread> = Vec::new();
    let mut add = |source: Option<IssueSource>, refused: bool| {
        if !found.iter().any(|own| own.source == source) {
            found.push(Unread { source, refused });
        }
    };
    if let Some(list) = list {
        for source in &list.unreadable {
            add(Some(*source), true);
        }
        for source in &list.failed {
            add(Some(*source), false);
        }
    }
    if let Some(summary) = summary {
        let kinds = &summary.kinds;
        for (source, missing) in [
            (IssueSource::Nodes, missing(&kinds.nodes)),
            (IssueSource::Deployments, missing(&kinds.deployments)),
            (
                IssueSource::PersistentVolumeClaims,
                missing(&kinds.persistent_volume_claims),
            ),
            (IssueSource::Applications, missing(&kinds.applications)),
            (IssueSource::Certificates, missing(&kinds.certificates)),
        ] {
            if let Some(refused) = missing {
                add(Some(source), refused);
            }
        }
        if matches!(summary.warnings.freshness, Freshness::Forbidden { .. }) {
            add(None, true);
        } else if summary.warnings.failed {
            add(None, false);
        }
    }
    found.sort_by_key(|unread| !unread.refused);
    found
}

/// "Can't read Nodes, Events: forbidden · Can't read Deployments".
pub fn not_read(catalog: &Catalog, unread: &[Unread]) -> String {
    not_read_with(catalog, unread, "")
}

/// How many sources have their name on one line, at most.
const NAMED: usize = 2;

/// [`not_read`] on one line: "Can't read Nodes, Events and 5 others: forbidden", or a single
/// name when this is not what `fits` there. The whole of it goes in the tooltip.
pub fn not_read_short(catalog: &Catalog, unread: &[Unread], fits: impl Fn(&str) -> bool) -> String {
    let said = not_read_named(catalog, unread, NAMED);
    if fits(&said) {
        said
    } else {
        not_read_named(catalog, unread, 1)
    }
}

/// [`not_read`] with the names of the first `names` sources, and how many the others are.
fn not_read_named(catalog: &Catalog, unread: &[Unread], names: usize) -> String {
    let (named, others) = unread.split_at(unread.len().min(names));
    let Some(last) = named.last().filter(|_| !others.is_empty()) else {
        return not_read(catalog, unread);
    };
    let others_said = catalog.text_count(keys::AND_OTHERS, others.len() as u64, &[]);
    if others.iter().all(|other| other.refused == last.refused) {
        not_read_with(catalog, named, &format!(" {others_said}"))
    } else {
        // They are not there for one reason: none is said.
        format!("{} · {others_said}", not_read(catalog, named))
    }
}

/// [`not_read`], with `others` after the last name.
fn not_read_with(catalog: &Catalog, unread: &[Unread], others: &str) -> String {
    let of = |refused: bool, key: &'static str| {
        let own = unread.iter().filter(|unread| unread.refused == refused);
        let names = own.map(|unread| catalog.text(source_key(unread.source)));
        let names = names.collect::<Vec<_>>().join(", ");
        (!names.is_empty()).then_some((key, names))
    };
    let mut groups: Vec<_> = [of(true, keys::UNREADABLE), of(false, keys::UNREAD)]
        .into_iter()
        .flatten()
        .collect();
    if let Some((_, names)) = groups.last_mut() {
        names.push_str(others);
    }
    let said = groups
        .iter()
        .map(|(key, names)| catalog.text_with(key, &[("source", names)]));
    said.collect::<Vec<_>>().join(" · ")
}

/// Whether a source of the page was refused, or could not be read ([`unread`]).
pub fn read_in_part(list: Option<&IssueList>, summary: Option<&OverviewSummary>) -> bool {
    !unread(list, summary).is_empty()
}

/// Whether a source of the page has not answered yet: the list says from what it was made, the
/// summary what its figures hold. Those of Argo CD and cert-manager count where the cluster
/// serves them (`served`) in the version that the app reads: elsewhere they never answer.
pub fn unanswered(
    list: Option<&IssueList>,
    summary: Option<&OverviewSummary>,
    served: &KindList,
) -> bool {
    let (Some(list), Some(summary)) = (list, summary) else {
        return true;
    };
    let awaited = |source: &IssueSource| source.is_served(served);
    let kinds = &summary.kinds;
    let kept = summary.pods.freshness.dated_at().is_some();
    // Until its discovery nobody knows whether the cluster serves them. Offline there is none.
    (!kept && served.discovered_at.is_none() && served.failure.is_none())
        || list.awaits_pods()
        || list.unanswered.iter().any(awaited)
        || summary.warnings.freshness == Freshness::Untracked && !summary.warnings.failed
        || matches!(kinds.nodes, Reading::Pending)
        || matches!(kinds.deployments, Reading::Pending)
        || matches!(kinds.persistent_volume_claims, Reading::Pending)
        || matches!(kinds.applications, Reading::Pending) && awaited(&IssueSource::Applications)
        || matches!(kinds.certificates, Reading::Pending) && awaited(&IssueSource::Certificates)
}

/// Whether a list without a problem may be called well: every source has answered. What is
/// kept from before is not being read, and has its own time.
pub fn answered(
    list: Option<&IssueList>,
    summary: Option<&OverviewSummary>,
    served: &KindList,
) -> bool {
    let kept = summary.is_some_and(|summary| summary.pods.freshness.dated_at().is_some())
        && list.is_some_and(|list| !list.unanswered.contains(&IssueSource::Pods));
    kept || !unanswered(list, summary, served)
}

/// The four stats of the healthy strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatKind {
    /// "Pods running".
    Pods,
    /// "Nodes ready".
    Nodes,
    /// "Restarts / h".
    Restarts,
    /// "Secrets synced".
    Secrets,
}

impl StatKind {
    /// The stats in order.
    pub const ALL: [StatKind; 4] = [
        StatKind::Pods,
        StatKind::Nodes,
        StatKind::Restarts,
        StatKind::Secrets,
    ];

    /// What a click opens: the matching list, on its saved view where one exists.
    pub fn target(self) -> crate::overview::Target {
        use crate::overview::Target;
        match self {
            StatKind::Pods => Target::View(Screen::Pods, ListView::Failing),
            StatKind::Nodes => Target::Kind {
                kind: crate::overview::kinds::nodes(),
                namespace: None,
            },
            StatKind::Restarts => Target::PodsByRestarts,
            StatKind::Secrets => Target::View(Screen::ExternalSecrets, ListView::Failing),
        }
    }
}

/// One stat of the healthy strip.
#[derive(Debug, Clone, PartialEq)]
pub struct Stat {
    /// Which.
    pub kind: StatKind,
    /// Its label.
    pub label: String,
    /// The value; `None` when the reading cannot give it ("—").
    pub value: Option<String>,
    /// "/ 50 000", "was 310".
    pub of: Option<String>,
    /// Why there is no value (its styled tooltip).
    pub reason: Option<String>,
    /// The sparkline, oldest first.
    pub spark: Vec<f64>,
    /// Worse than 24 h ago: the sparkline takes the critical color.
    pub worse: bool,
}

/// The value of the oldest bucket with a sample.
fn oldest<T>(buckets: &[OverviewBucket], pick: impl Fn(&OverviewBucket) -> Option<T>) -> Option<T> {
    buckets
        .iter()
        .filter(|bucket| !crate::overview::empty_bucket(bucket))
        .find_map(pick)
}

/// The sparkline of a series: one value per bucket with a sample.
fn spark(buckets: &[OverviewBucket], pick: impl Fn(&OverviewBucket) -> Option<f64>) -> Vec<f64> {
    buckets
        .iter()
        .filter(|bucket| !crate::overview::empty_bucket(bucket))
        .filter_map(pick)
        .collect()
}

/// Why a reading has no value: "Reading…", "Can't read Nodes: forbidden", "Can't read Nodes".
fn reading_reason<T>(catalog: &Catalog, reading: &Reading<T>, source: IssueSource) -> String {
    let source = Some(source);
    let refused = match reading {
        Reading::Forbidden { .. } => true,
        Reading::Failed { .. } => false,
        _ => return catalog.text(kd_catalog::overview::keys::READING_PENDING),
    };
    not_read(catalog, &[Unread { source, refused }])
}

/// The stats of the healthy strip, from the dashboard summary and series: running Pods,
/// ready Nodes, restarts per hour, synced ExternalSecrets, each with its sparkline. `list`
/// says what could not be read.
pub fn stats(
    catalog: &Catalog,
    summary: Option<&OverviewSummary>,
    series: Option<&OverviewSeries>,
    list: Option<&IssueList>,
) -> Vec<Stat> {
    use kd_catalog::overview::keys as ov;
    let count = |value: u32| catalog.count(u64::from(value));
    let of = |total: u32| catalog.text_with(ov::OF_TOTAL, &[("total", &count(total))]);
    let buckets: &[OverviewBucket] = series.map_or(&[], |series| &series.buckets);
    let pending = catalog.text(ov::READING_PENDING);
    // Why the figures of a watched list are not there; `None` when they are.
    let untold = |source: IssueSource, freshness: &Freshness, held: u32, untracked: &str| {
        if held > 0 {
            return None;
        }
        let unread = unread(list, None);
        if let Some(unread) = unread.iter().find(|unread| unread.source == Some(source)) {
            return Some(not_read(catalog, std::slice::from_ref(unread)));
        }
        (*freshness == Freshness::Untracked).then(|| catalog.text(untracked))
    };
    let no_pods = |summary: &OverviewSummary| {
        let pods = &summary.pods;
        let held = pods.counts.total();
        untold(IssueSource::Pods, &pods.freshness, held, keys::STAT_NO_PODS)
    };
    StatKind::ALL
        .into_iter()
        .map(|kind| {
            let label = catalog.text(match kind {
                StatKind::Pods => keys::STAT_PODS,
                StatKind::Nodes => ov::KPI_NODES,
                StatKind::Restarts => ov::KPI_RESTARTS,
                StatKind::Secrets => keys::STAT_SECRETS,
            });
            let mut stat = Stat {
                kind,
                label,
                value: None,
                of: None,
                reason: Some(pending.clone()),
                spark: Vec::new(),
                worse: false,
            };
            let Some(summary) = summary else {
                return stat;
            };
            match kind {
                StatKind::Pods => {
                    let pods = &summary.pods;
                    if let Some(reason) = no_pods(summary) {
                        stat.reason = Some(reason);
                        return stat;
                    }
                    stat.value = Some(count(pods.counts.running));
                    stat.of = Some(of(pods.counts.total()));
                    stat.spark = spark(buckets, |bucket| {
                        bucket.pods.map(|pods| f64::from(pods.running))
                    });
                    stat.worse = pods
                        .failing_day_ago
                        .is_some_and(|before| pods.counts.failing() > before);
                }
                StatKind::Nodes => {
                    let reading = &summary.kinds.nodes;
                    let Some(nodes) = reading.value() else {
                        stat.reason = Some(reading_reason(catalog, reading, IssueSource::Nodes));
                        return stat;
                    };
                    stat.value = Some(count(nodes.ready));
                    stat.of = Some(of(nodes.total()));
                    stat.spark = spark(buckets, |bucket| bucket.nodes_ready.map(f64::from));
                    stat.worse = oldest(buckets, |bucket| bucket.nodes_ready)
                        .is_some_and(|before| nodes.ready < before);
                }
                StatKind::Restarts => {
                    let pods = &summary.pods;
                    if let Some(reason) = no_pods(summary) {
                        stat.reason = Some(reason);
                        return stat;
                    }
                    stat.value = Some(count(pods.restarts_last_hour));
                    stat.of = pods.restarts_day_ago.map(|before| {
                        catalog.text_with(keys::STAT_WAS, &[("count", &count(before))])
                    });
                    stat.spark = spark(buckets, |bucket| Some(f64::from(bucket.restarts)));
                    stat.worse = pods
                        .restarts_day_ago
                        .is_some_and(|before| pods.restarts_last_hour > before);
                }
                StatKind::Secrets => {
                    let external_secrets = &summary.external_secrets;
                    let total = external_secrets.total;
                    let source = IssueSource::ExternalSecrets;
                    let freshness = &external_secrets.freshness;
                    if let Some(reason) = untold(source, freshness, total, ov::ESO_UNTRACKED) {
                        stat.reason = Some(reason);
                        return stat;
                    }
                    let failing = external_secrets.segments.failing;
                    stat.value = Some(count(total.saturating_sub(failing)));
                    stat.of = Some(of(total));
                    stat.spark = spark(buckets, |bucket| {
                        bucket
                            .external_secrets_failing
                            .map(|failing| f64::from(total.saturating_sub(failing)))
                    });
                    stat.worse = oldest(buckets, |bucket| bucket.external_secrets_failing)
                        .is_some_and(|before| failing > before);
                }
            }
            stat.reason = None;
            stat
        })
        .collect()
}

// ---------------------------------------------------------------- the permission

/// The verbs of the Kubernetes API a denial may name.
const VERBS: [&str; 15] = [
    "get",
    "list",
    "watch",
    "create",
    "update",
    "patch",
    "delete",
    "deletecollection",
    "impersonate",
    "bind",
    "escalate",
    "approve",
    "sign",
    "use",
    "proxy",
];

/// A standard denial of the API server, read from a cause message:
/// `User "system:serviceaccount:<ns>:<sa>" cannot <verb> resource "<resource>" in API
/// group "<group>" [in the namespace "<ns>" | at the cluster scope]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Denial {
    /// The verb.
    pub verb: String,
    /// The resource (plural).
    pub resource: String,
    /// The API group, empty for the core group.
    pub group: String,
    /// The namespace, `None` at the cluster scope.
    pub namespace: Option<String>,
    /// The namespace of the service account.
    pub account_namespace: String,
    /// The name of the service account.
    pub account: String,
}

/// An RFC 1123 DNS label (a namespace, a service account name).
pub(crate) fn is_label(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 63
        && text
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        && !text.starts_with('-')
        && !text.ends_with('-')
}

/// An RFC 1123 DNS subdomain (a resource, an API group).
fn is_subdomain(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 253
        && text.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-' || byte == b'.'
        })
        && text
            .split('.')
            .all(|part| !part.is_empty() && !part.starts_with('-') && !part.ends_with('-'))
}

/// A context name in a conservative charset: ASCII letters, digits and `. _ : @ / -`.
fn is_context_name(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 253
        && text
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "._:@/-".contains(character))
}

/// Reads `prefix` at the start of `text`, returns the rest.
fn expect<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    text.strip_prefix(prefix)
}

/// Reads a quoted value (up to the next `"`), returns it and the rest.
fn quoted(text: &str) -> Option<(&str, &str)> {
    let end = text.find('"')?;
    Some((&text[..end], &text[end + 1..]))
}

/// The denial in a cause message, read strictly: the message holds no control or bidi
/// character, exactly one `User "`, and every part of the sentence after it is the
/// standard wording with valid values (a known verb, DNS names, a service account).
/// Anything else, a user that is not a service account included, gives `None`.
pub fn parse_denial(message: &str) -> Option<Denial> {
    if message
        .chars()
        .any(|character| character.is_control() || kd_api::text::is_unsafe_for_display(character))
    {
        return None;
    }
    if message.matches("User \"").count() != 1 {
        return None;
    }
    let start = message.find("User \"")?;
    let rest = expect(&message[start..], "User \"")?;
    let (user, rest) = quoted(rest)?;
    let account = user.strip_prefix("system:serviceaccount:")?;
    let (account_namespace, account) = account.split_once(':')?;
    if !is_label(account_namespace) || !is_label(account) {
        return None;
    }
    let rest = expect(rest, " cannot ")?;
    let (verb, rest) = rest.split_once(' ')?;
    if !VERBS.contains(&verb) {
        return None;
    }
    let rest = expect(rest, "resource \"")?;
    let (resource, rest) = quoted(rest)?;
    if !is_subdomain(resource) {
        return None;
    }
    let rest = expect(rest, " in API group \"")?;
    let (group, rest) = quoted(rest)?;
    if !group.is_empty() && !is_subdomain(group) {
        return None;
    }
    let namespace = if let Some(rest) = rest.strip_prefix(" in the namespace \"") {
        let (namespace, after) = quoted(rest)?;
        if !is_label(namespace) || after.starts_with(|c: char| c.is_alphanumeric()) {
            return None;
        }
        Some(namespace.to_string())
    } else {
        // Nothing else than the cluster scope, and the sentence ends there.
        let after = rest.strip_prefix(" at the cluster scope")?;
        if after.starts_with(|c: char| c.is_alphanumeric()) {
            return None;
        }
        None
    };
    Some(Denial {
        verb: verb.to_string(),
        resource: resource.to_string(),
        group: group.to_string(),
        namespace,
        account_namespace: account_namespace.to_string(),
        account: account.to_string(),
    })
}

/// `kubectl auth can-i <verb> <resource>[.<group>] [-n <namespace>] --as
/// system:serviceaccount:<ns>:<sa> --context <context>`: every part checked again and
/// quoted as every copied command line is ([`kd_api::text::shell_word`]); `None` when a
/// part fails (never a partly built command). Copied, never run.
pub fn can_i_command(denial: &Denial, context: Option<&str>) -> Option<String> {
    let context = context.filter(|context| is_context_name(context))?;
    if !VERBS.contains(&denial.verb.as_str())
        || !is_subdomain(&denial.resource)
        || (!denial.group.is_empty() && !is_subdomain(&denial.group))
        || !denial.namespace.as_deref().is_none_or(is_label)
        || !is_label(&denial.account_namespace)
        || !is_label(&denial.account)
    {
        return None;
    }
    let word = kd_api::text::shell_word;
    let resource = if denial.group.is_empty() {
        denial.resource.clone()
    } else {
        format!("{}.{}", denial.resource, denial.group)
    };
    let mut words = vec![
        "kubectl".to_string(),
        "auth".to_string(),
        "can-i".to_string(),
        word(&denial.verb)?,
        word(&resource)?,
    ];
    if let Some(namespace) = &denial.namespace {
        words.push("-n".to_string());
        words.push(word(namespace)?);
    }
    words.push("--as".to_string());
    words.push(word(&format!(
        "system:serviceaccount:{}:{}",
        denial.account_namespace, denial.account
    ))?);
    words.push("--context".to_string());
    words.push(word(context)?);
    Some(words.join(" "))
}

/// The "Check the permission" command of an issue: from the denial in the message of
/// its cause, with the context in use. `None` when there is none.
pub fn permission_command(issue: &Issue, context: Option<&str>) -> Option<String> {
    let denial = parse_denial(issue.cause.message.as_deref()?)?;
    can_i_command(&denial, context)
}

#[cfg(test)]
mod tests;
