//! The page "All my clusters" without drawing (Z1 to Z12 of `docs/behaviour.md`): one row per
//! context the user put there, what each says, the choice of the contexts, the keys.
//! [`crate::ui::clusters`] draws it; [`kd_shell::clusters`] reads the clusters, on its own thread,
//! beside the host.
//!
//! - Nothing is contacted before a click: opening the page shows what is known already.
//! - The row of the open cluster is what the window knows of it, live; it is never read again.
//! - "Nothing to report" is said only of a cluster that was read whole.
//! - A reading older than [`OLD_AFTER`] is dimmed, goes to the end and is not counted.
//! - The rows keep their places while something is read, and leaving the page stops it.
//!
//! # Keys
//!
//! `j`/`k`, ↑↓, Page and Home/End move through the clusters and their problems; Enter does what
//! the button of a cluster does, or opens it on its problem; `r` reads them all. In the choice,
//! the field keeps the focus: ↑↓ move, Enter ticks, ⌘Enter is done, Escape gives up.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use dioxus::prelude::try_consume_context;
use kd_api::clusters::{CLUSTER_WORST, ClusterPart, ClusterReading, GapWhy};
use kd_api::connection::{ConnectionState, PluginApprovalRequest};
use kd_api::issues::{Issue, IssueId, IssueSeverity, IssueSource};
use kd_api::view::NamespaceFilter;
use kd_api::{Freshness, IssueList, UnixMillis};
use kd_catalog::Catalog;
use kd_catalog::clusters::keys;
use kd_shell::ContextEntry;
use kd_shell::clusters::{ClusterReadings, ClusterState, ClusterStates, ClusterStep};
use tokio::sync::Notify;

use crate::issues::IssueTab;
use crate::keys::{Effect, KeyInput, KeyName, KeyOutcome, focus_region, go_to};
use crate::live::{Banner, state_banner};
use crate::source::{Frame, HostData};
use crate::state::{Region, Screen, UiState};
use crate::text::{display_safe, search_form};

/// From when a reading is old.
pub const OLD_AFTER: i64 = 30 * MINUTE;

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;

/// How far Page Up and Page Down go.
const PAGE: usize = 10;

/// How long a problem is waited for once its cluster is opened: its lists arrive one by one.
const ARRIVAL: Duration = Duration::from_secs(60);

// ---------------------------------------------------------------- the readings

/// The readings of the app, and what wakes the window when they change.
#[derive(Debug, Clone)]
pub struct ClusterNews {
    readings: ClusterReadings,
    changed: Arc<Notify>,
}

impl Default for ClusterNews {
    fn default() -> ClusterNews {
        ClusterNews::new()
    }
}

impl ClusterNews {
    /// Nothing runs before the first reading.
    pub fn new() -> ClusterNews {
        let changed = Arc::new(Notify::new());
        let tell = Arc::clone(&changed);
        let readings = ClusterReadings::new(move || tell.notify_one());
        ClusterNews { readings, changed }
    }

    /// Where the clusters stand.
    pub fn states(&self) -> ClusterStates {
        self.readings.states()
    }

    /// Waits until [`ClusterNews::states`] may have changed.
    pub async fn changed(&self) {
        self.changed.notified().await;
    }

    /// The readings themselves.
    pub fn readings(&self) -> &ClusterReadings {
        &self.readings
    }
}

/// The readings of the app that runs; `None` in a page of the tests.
pub fn news() -> Option<ClusterNews> {
    try_consume_context::<Option<ClusterNews>>().flatten()
}

// ---------------------------------------------------------------- the state

/// What the UI owns about the page.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ClustersUi {
    /// The contexts of the page, in the order of the kubeconfig. Kept in the preferences.
    pub chosen: Vec<String>,
    /// What was read of them, or is being read.
    pub states: ClusterStates,
    /// The contexts of the last "Read them all", and those asked while it ran.
    pub asked: Vec<String>,
    /// The order of the rows when the reading began: they keep it until it ends.
    pub order: Vec<String>,
    /// The choice of the contexts, while it is made.
    pub choosing: Option<Choosing>,
    /// The row of the keyboard.
    pub selected: Option<String>,
    /// The fingerprint of the approval the user has just answered.
    pub answered: Option<String>,
    /// The cluster that is being opened from here.
    pub landing: Option<Landing>,
    /// The problem to show once the page "Issues" has it.
    pub awaited: Option<Awaited>,
    /// What is on screen, noted right before a key or a click.
    pub noted: Noted,
}

/// What the page shows when a key or a click comes.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Noted {
    /// What the keyboard moves through.
    pub stops: Vec<Stop>,
    /// The contexts of the kubeconfig, while the choice shows.
    pub contexts: Vec<ContextEntry>,
    /// The context that is open.
    pub open: Option<String>,
}

impl Noted {
    /// What the page shows in the state `ui`.
    pub fn of(catalog: &Catalog, world: &World<'_>, ui: &ClustersUi) -> Noted {
        let open = world.open.as_ref().map(|open| open.context.to_string());
        if chooses(ui) {
            return Noted {
                contexts: world.contexts.to_vec(),
                open,
                ..Noted::default()
            };
        }
        Noted {
            stops: stops(&page(catalog, world, ui)),
            open,
            ..Noted::default()
        }
    }

    fn is_open(&self, name: &str) -> bool {
        self.open.as_deref() == Some(name)
    }
}

/// The choice of the contexts.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Choosing {
    /// Those that are ticked.
    pub ticked: BTreeSet<String>,
    /// The text of the field.
    pub query: String,
    /// The row of the keyboard.
    pub cursor: usize,
}

/// A cluster that is being opened from the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Landing {
    /// Its context.
    pub context: String,
    /// The problem to land on, and its namespace.
    pub problem: Option<(IssueId, Option<String>)>,
}

/// A problem that may not be in the list yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Awaited {
    /// Which.
    pub id: IssueId,
    /// Until when.
    pub until: std::time::Instant,
}

impl ClustersUi {
    /// What stays in another context: all but what is under way.
    #[must_use]
    pub fn for_new_context(&self) -> ClustersUi {
        ClustersUi {
            chosen: self.chosen.clone(),
            states: Arc::clone(&self.states),
            landing: self.landing.clone(),
            selected: self.selected.clone(),
            ..ClustersUi::default()
        }
    }

    /// Something is being read.
    pub fn busy(&self) -> bool {
        self.states.values().any(|state| state.step.is_busy())
    }
}

/// What the page asks of its readings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    /// Read these contexts once.
    Read(Vec<String>),
    /// The plugin of this fingerprint may run.
    Approve(String),
    /// Go on without this context.
    Skip(String),
    /// Stop what is being read.
    Stop,
    /// These are the contexts of the page from now on.
    Keep(Vec<String>),
    /// Open this context.
    Open(String),
}

// ---------------------------------------------------------------- the rows

/// What the page is about: the window and the clusters.
pub struct World<'a> {
    /// The contexts of the kubeconfig.
    pub contexts: &'a [ContextEntry],
    /// What the window knows of the cluster that is open.
    pub open: Option<Open<'a>>,
    /// Now.
    pub now: UnixMillis,
}

/// The cluster that is open.
pub struct Open<'a> {
    /// Its context.
    pub context: &'a str,
    /// Its problems, once it was read.
    pub reading: Option<ClusterReading>,
    /// Its user.
    pub user: Option<&'a str>,
    /// Its connection, while it is not there.
    pub connection: &'a ConnectionState,
}

impl<'a> World<'a> {
    /// What `frame` and `data` know.
    pub fn of(frame: &'a Frame, data: &HostData) -> World<'a> {
        let connection = &frame.status.connection;
        let open = frame.open_context().map(|context| Open {
            context: &context.name,
            reading: data.issues.as_deref().and_then(|issues| {
                let nodes = data.overview_summary.as_deref();
                let nodes = nodes.and_then(|summary| summary.kinds.nodes.value());
                let nodes = nodes.map(|nodes| kd_api::clusters::ClusterNodes {
                    total: nodes.total(),
                    not_ready: u32::try_from(nodes.not_ready_nodes.len())
                        .unwrap_or(u32::MAX)
                        .max(nodes.not_ready),
                });
                live_reading(issues, nodes, connection.server_version.clone())
            }),
            user: connection.identity.user(),
            connection: &connection.state,
        });
        World {
            contexts: &frame.contexts,
            open,
            now: frame.now,
        }
    }

    fn is_open(&self, name: &str) -> bool {
        self.open.as_ref().is_some_and(|open| open.context == name)
    }
}

/// The problems of the open cluster in the form of a reading. `None` before its Pods came.
fn live_reading(
    issues: &IssueList,
    nodes: Option<kd_api::clusters::ClusterNodes>,
    version: Option<String>,
) -> Option<ClusterReading> {
    let gaps: Vec<_> = issues
        .unreadable
        .iter()
        .map(|source| kd_api::clusters::ClusterGap {
            part: part_of(*source),
            why: GapWhy::Forbidden,
            within: Vec::new(),
        })
        .collect();
    if issues.pods == Freshness::Untracked && gaps.is_empty() {
        return None;
    }
    Some(ClusterReading {
        at: issues.at,
        version: version.map(|version| display_safe(&version).into_owned()),
        nodes,
        critical: issues.counts.critical,
        attention: issues.counts.needs_attention,
        worst: issues.open.iter().take(CLUSTER_WORST).cloned().collect(),
        gaps,
        blank: false,
    })
}

fn part_of(source: IssueSource) -> ClusterPart {
    match source {
        IssueSource::Pods => ClusterPart::Pods,
        IssueSource::ExternalSecrets => ClusterPart::ExternalSecrets,
        IssueSource::SecretStores => ClusterPart::SecretStores,
        IssueSource::Deployments => ClusterPart::Deployments,
        IssueSource::Nodes => ClusterPart::Nodes,
        IssueSource::PersistentVolumeClaims => ClusterPart::PersistentVolumeClaims,
        IssueSource::Applications => ClusterPart::Applications,
        IssueSource::Certificates => ClusterPart::Certificates,
    }
}

/// The mark of a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// A critical problem.
    Critical,
    /// A problem to look at.
    Attention,
    /// Read whole, and nothing is wrong.
    Good,
    /// Nothing is known, or not all of it.
    Unknown,
}

/// What the button of a row does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    /// Opens the cluster on its problems.
    Open,
    /// Reads it for the first time.
    Read,
    /// Reads it again: what is shown is old.
    Again,
    /// Tries again.
    Retry,
    /// Takes it off the page.
    Remove,
    /// Goes on without it.
    Skip,
}

impl Act {
    /// The catalog key of its button.
    pub fn key(self) -> &'static str {
        match self {
            Act::Open => keys::OPEN,
            Act::Read => keys::READ,
            Act::Again => keys::AGAIN,
            Act::Retry => kd_catalog::keys::ACTION_RETRY,
            Act::Remove => keys::REMOVE,
            Act::Skip => keys::SKIP,
        }
    }
}

/// A problem of a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// Its DOM key.
    pub id: String,
    /// It is critical.
    pub critical: bool,
    /// Its title, as on the page "Issues".
    pub title: String,
    /// Its namespace, empty for an object of the cluster.
    pub namespace: String,
    /// How long it has lasted, empty when the cluster does not say.
    pub age: String,
    /// Which one it is.
    pub issue: (IssueId, Option<String>),
}

/// What a row says of the problems of its cluster.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Told {
    /// "At least 1 critical", "Nothing to report".
    pub first: String,
    /// "and 3 to look at".
    pub second: Option<String>,
    /// The worst ones.
    pub worst: Vec<Problem>,
    /// "and 2 others".
    pub more: Option<String>,
    /// "Read in part.", then what is missing.
    pub gap: Option<(String, String)>,
}

/// A line of text of a row.
#[derive(Debug, Clone, PartialEq)]
pub enum Said {
    /// In grey.
    Quiet(String),
    /// In the colour of a text.
    Plain(String),
    /// The same, for what goes on right now.
    Busy(String),
    /// A login or a failure, with what to do.
    Banner(Box<Banner>),
}

/// One cluster of the page.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// Its context: also its DOM key, after [`row_id`].
    pub name: String,
    /// What its mark is.
    pub mark: Mark,
    /// It is the cluster that is open.
    pub open: bool,
    /// Its version, or how the kubeconfig signs in before it was read.
    pub about: Option<String>,
    /// Its Nodes, and whether one is not ready.
    pub nodes: Option<(String, bool)>,
    /// What its reading says.
    pub told: Option<Told>,
    /// What else there is to say.
    pub said: Vec<Said>,
    /// "Read at 14:05", and whether that is too long ago.
    pub when: Option<(String, bool)>,
    /// It can be read again while its button does something else.
    pub again: bool,
    /// Its button.
    pub act: Option<Act>,
    /// Its reading is old: everything is dimmed.
    pub old: bool,
    /// Its place among the others: the smallest first.
    rank: (u8, std::cmp::Reverse<u32>, std::cmp::Reverse<u32>),
    /// How it counts in the sentence over the rows.
    count: Count,
}

/// How a cluster counts in the sentence over the rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Count {
    /// Read whole.
    Whole { critical: u32, attention: u32 },
    /// Read in part.
    Half { critical: u32, attention: u32 },
    /// It could not be read.
    Failed,
    /// Nobody read it yet.
    Never,
    /// Its reading is old.
    Old,
}

/// The page, once clusters were chosen.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    /// The sentence over the rows.
    pub lede: String,
    /// The one under it.
    pub sub: String,
    /// When the clusters were read, or how far the reading is.
    pub when: String,
    /// The rows, in order.
    pub rows: Vec<Row>,
    /// What "Read them all" reads.
    pub readable: Vec<String>,
    /// Something is being read.
    pub busy: bool,
}

/// The DOM key of the row of `context`.
pub fn row_id(context: &str) -> String {
    format!("clu-{context}")
}

/// The page of the contexts of `ui`.
pub fn page(catalog: &Catalog, world: &World<'_>, ui: &ClustersUi) -> Page {
    let mut rows: Vec<Row> = ui
        .chosen
        .iter()
        .map(|name| row(catalog, world, ui, name))
        .collect();
    let busy = ui.busy();
    if busy && !ui.order.is_empty() {
        let place = |name: &String| ui.order.iter().position(|own| own == name);
        rows.sort_by_key(|row| place(&row.name).unwrap_or(usize::MAX));
    } else {
        rows.sort_by_key(|row| row.rank);
    }
    let readable = readable(world, ui);
    Page {
        lede: lede(catalog, &rows, busy),
        sub: sub(catalog, &rows, ui, &readable),
        when: when(catalog, world, ui, busy),
        rows,
        readable,
        busy,
    }
}

/// The contexts that can be read: not the one that is open, nor those the kubeconfig lost.
fn readable(world: &World<'_>, ui: &ClustersUi) -> Vec<String> {
    let known = |name: &&String| {
        let entry = crate::live::context_named(world.contexts, name);
        entry.is_some_and(|entry| entry.auth.is_supported()) && !world.is_open(name)
    };
    ui.chosen.iter().filter(known).cloned().collect()
}

fn row(catalog: &Catalog, world: &World<'_>, ui: &ClustersUi, name: &str) -> Row {
    let entry = crate::live::context_named(world.contexts, name);
    let mut row = Row {
        name: name.to_string(),
        mark: Mark::Unknown,
        open: false,
        about: entry.map(|entry| auth_text(catalog, entry)),
        nodes: None,
        told: None,
        said: Vec::new(),
        when: None,
        again: false,
        act: None,
        old: false,
        rank: (4, std::cmp::Reverse(0), std::cmp::Reverse(0)),
        count: Count::Never,
    };
    if let Some(open) = world.open.as_ref().filter(|open| open.context == name) {
        live_row(catalog, world, open, &mut row);
        return row;
    }
    if entry.is_none() {
        row.said.push(Said::Plain(catalog.text(keys::GONE)));
        row.act = Some(Act::Remove);
        return row;
    }
    let none = ClusterState::default();
    let state = ui.states.get(name).unwrap_or(&none);
    match &state.step {
        ClusterStep::Rest => match &state.reading {
            Some(reading) => {
                let old = world.now - reading.at > OLD_AFTER;
                tell(
                    catalog,
                    world,
                    state.user.as_deref(),
                    reading,
                    old,
                    &mut row,
                );
            }
            None => {
                row.said.push(Said::Quiet(catalog.text(keys::NEVER)));
                row.act = Some(Act::Read);
            }
        },
        step => {
            step_row(catalog, world, name, step, &mut row);
            if let Some(reading) = &state.reading {
                row.said.push(Said::Quiet(last(catalog, world, reading)));
                if row.about.is_some() && reading.version.is_some() {
                    row.about.clone_from(&reading.version);
                }
            }
        }
    }
    row
}

/// The row of the cluster that is open: what the window knows, live.
fn live_row(catalog: &Catalog, world: &World<'_>, open: &Open<'_>, row: &mut Row) {
    row.open = true;
    row.act = Some(Act::Open);
    if *open.connection != ConnectionState::Connected {
        let name = display_safe(open.context);
        let banner = state_banner(catalog, open.connection, &name, world.now);
        row.said.push(Said::Plain(banner.title));
        return;
    }
    let Some(reading) = &open.reading else {
        row.said.push(Said::Busy(catalog.text(keys::READING)));
        return;
    };
    // Its problems come again only when they change: their time is not the one of a reading.
    tell(catalog, world, open.user, reading, false, row);
    // Its Nodes come a moment after its problems: nothing is said of them before.
    let refused = |gap: &kd_api::clusters::ClusterGap| gap.part == ClusterPart::Nodes;
    if reading.nodes.is_none() && !reading.gaps.iter().any(refused) {
        row.nodes = None;
    }
    row.when = Some((catalog.text(keys::LIVE), false));
    row.again = false;
}

/// What is being done for a cluster, or why it could not be read.
fn step_row(catalog: &Catalog, world: &World<'_>, name: &str, step: &ClusterStep, row: &mut Row) {
    let shown = display_safe(name);
    let banner = |state: &ConnectionState| state_banner(catalog, state, &shown, world.now);
    match step {
        ClusterStep::Rest => {}
        ClusterStep::Waiting { sign_in } => {
            let key = if *sign_in {
                keys::WAITING_SIGN_IN
            } else {
                keys::WAITING
            };
            row.said.push(Said::Quiet(catalog.text(key)));
        }
        ClusterStep::Approval(request) => {
            let plugin = display_safe(&request.plugin);
            let text = catalog.text_with(keys::ASKS, &[("plugin", &plugin)]);
            row.said.push(Said::Plain(text));
            row.act = Some(Act::Skip);
        }
        ClusterStep::Connecting(state) => {
            let mut banner = banner(state);
            banner.buttons.clear();
            row.said.push(Said::Banner(Box::new(banner)));
            row.act = Some(Act::Skip);
        }
        ClusterStep::Reading => row.said.push(Said::Busy(catalog.text(keys::READING))),
        ClusterStep::Failed { at, failure } => {
            // "Tries again by itself", as those of the open cluster say, is not true here.
            let of_watch = failure.code.as_str().starts_with("watch.");
            let failure = failure.clone();
            let mut banner = banner(&ConnectionState::Failed { failure });
            banner.detail.take_if(|_| of_watch);
            row.said.push(Said::Banner(Box::new(banner)));
            let time = catalog.date_time(*at, world.now);
            let tried = catalog.text_with(keys::TRIED_AT, &[("time", &time)]);
            row.when = Some((tried, false));
            row.act = Some(Act::Retry);
            row.count = Count::Failed;
            row.rank.0 = 3;
        }
    }
}

/// What a reading that came to its end says; `old`: it is one of too long ago.
fn tell(
    catalog: &Catalog,
    world: &World<'_>,
    user: Option<&str>,
    reading: &ClusterReading,
    old: bool,
    row: &mut Row,
) {
    let (critical, attention) = (reading.critical, reading.attention);
    row.old = old;
    row.about = reading.version.clone();
    row.nodes = Some(nodes(catalog, reading));
    row.mark = match (critical, attention) {
        (1.., _) => Mark::Critical,
        (0, 1..) => Mark::Attention,
        _ if reading.whole() => Mark::Good,
        _ => Mark::Unknown,
    };
    row.told = Some(told(catalog, world, user, reading, &row.name));
    let when = if old {
        ago(catalog, world.now - reading.at)
    } else {
        let time = catalog.date_time(reading.at, world.now);
        catalog.text_with(keys::READ_AT, &[("time", &time)])
    };
    row.when = Some((when, old));
    row.again = !old;
    row.act = Some(if old { Act::Again } else { Act::Open });
    row.count = match (old, reading.whole()) {
        (true, _) => Count::Old,
        (false, true) => Count::Whole {
            critical,
            attention,
        },
        (false, false) => Count::Half {
            critical,
            attention,
        },
    };
    let place = match (critical, attention) {
        _ if old => 6,
        (1.., _) => 0,
        (0, 1..) => 1,
        _ if reading.whole() => 5,
        _ => 2,
    };
    row.rank = (
        place,
        std::cmp::Reverse(critical),
        std::cmp::Reverse(attention),
    );
}

/// "9 Nodes", "1 of 9 Nodes not ready", "Nodes not read".
fn nodes(catalog: &Catalog, reading: &ClusterReading) -> (String, bool) {
    let Some(nodes) = reading.nodes else {
        return (catalog.text(keys::NODES_UNKNOWN), false);
    };
    let total = catalog.count(u64::from(nodes.total));
    if nodes.not_ready > 0 {
        let bad = u64::from(nodes.not_ready);
        let text = catalog.text_count(keys::NODES_BAD, bad, &[("total", &total)]);
        return (text, true);
    }
    let text = catalog.text_count(keys::NODES, u64::from(nodes.total), &[]);
    (text, false)
}

fn told(
    catalog: &Catalog,
    world: &World<'_>,
    user: Option<&str>,
    reading: &ClusterReading,
    context: &str,
) -> Told {
    let (first, second) = numbers(catalog, reading);
    let worst: Vec<Problem> = reading
        .worst
        .iter()
        .map(|issue| problem(catalog, issue, context, world.now))
        .collect();
    let others = u64::from(reading.problems()).saturating_sub(worst.len() as u64);
    let gap = (!reading.whole()).then(|| (catalog.text(keys::HALF), gaps(catalog, user, reading)));
    Told {
        first,
        second,
        more: (others > 0 && !worst.is_empty())
            .then(|| catalog.text_count(keys::MORE, others, &[])),
        worst,
        gap,
    }
}

/// The problems of a reading in numbers: "At least 1 critical", "and 3 to look at".
fn numbers(catalog: &Catalog, reading: &ClusterReading) -> (String, Option<String>) {
    let part = |key: &str, count: u32| catalog.text_count(key, u64::from(count), &[]);
    let least = |text: String| {
        if reading.whole() {
            text
        } else {
            catalog.text_with(keys::LEDE_AT_LEAST, &[("text", &text)])
        }
    };
    match (reading.critical, reading.attention) {
        (0, 0) if reading.blank => (catalog.text(keys::BLANK), None),
        (0, 0) if reading.whole() => (catalog.text(keys::QUIET), None),
        (0, 0) => (catalog.text(keys::QUIET_PART), None),
        (0, attention) => (least(part(keys::ATTENTION, attention)), None),
        (critical, 0) => (least(part(keys::CRITICAL, critical)), None),
        (critical, attention) => {
            let first = least(part(keys::CRITICAL, critical));
            let both = catalog.text_with(
                keys::AND,
                &[("first", ""), ("last", &part(keys::ATTENTION, attention))],
            );
            (first, Some(both.trim().to_string()))
        }
    }
}

fn problem(catalog: &Catalog, issue: &Issue, context: &str, now: UnixMillis) -> Problem {
    let namespace = issue.cause.key.namespace.as_deref();
    Problem {
        id: format!("clu-{context}/{}", issue.id.as_str()),
        critical: issue.severity == IssueSeverity::Critical,
        title: crate::issues::title(catalog, issue, now),
        namespace: display_safe(namespace.unwrap_or_default()).into_owned(),
        age: crate::issues::age(issue, now),
        issue: (issue.id.clone(), namespace.map(str::to_string)),
    }
}

/// The names of `parts`, as Kubernetes writes them.
fn part_names(parts: impl Iterator<Item = ClusterPart>) -> String {
    let names: Vec<&str> = parts
        .map(|part| match part {
            ClusterPart::Nodes => "Nodes",
            ClusterPart::Pods => "Pods",
            ClusterPart::Deployments => "Deployments",
            ClusterPart::PersistentVolumeClaims => "PersistentVolumeClaims",
            ClusterPart::Namespaces => "Namespaces",
            ClusterPart::ExternalSecrets => "ExternalSecrets",
            ClusterPart::SecretStores => "SecretStores",
            ClusterPart::Applications => "Applications",
            ClusterPart::Certificates => "Certificates",
        })
        .collect();
    names.join(", ")
}

/// What is missing in a reading, and why.
fn gaps(catalog: &Catalog, user: Option<&str>, reading: &ClusterReading) -> String {
    let of = |why: GapWhy| {
        let own = reading.gaps.iter().filter(move |gap| gap.why == why);
        let names = part_names(own.map(|gap| gap.part));
        (!names.is_empty()).then_some(names)
    };
    let mut parts = Vec::new();
    if let Some(names) = of(GapWhy::Forbidden) {
        parts.push(match user {
            Some(user) => {
                let user = display_safe(user);
                let values = [("user", user.as_ref()), ("parts", names.as_str())];
                catalog.text_with(keys::GAP_FORBIDDEN, &values)
            }
            None => catalog.text_with(keys::GAP_FORBIDDEN_YOU, &[("parts", &names)]),
        });
    }
    // The namespaces a refused list was read in all the same.
    let within = reading.gaps.iter().filter(|gap| !gap.within.is_empty());
    if let Some(first) = within.clone().next() {
        let names = part_names(within.map(|gap| gap.part));
        let namespaces = display_safe(&first.within.join(", ")).into_owned();
        let values = [("namespaces", namespaces.as_str()), ("parts", &names)];
        parts.push(catalog.text_with(keys::GAP_WITHIN, &values));
    }
    for (why, key) in [
        (GapWhy::Timeout, keys::GAP_TIMEOUT),
        (GapWhy::TooMuch, keys::GAP_TOO_MUCH),
        (GapWhy::Failed, keys::GAP_FAILED),
    ] {
        if let Some(names) = of(why) {
            parts.push(catalog.text_with(key, &[("parts", &names)]));
        }
    }
    parts.join(" ")
}

/// "Last reading at 13:21: nothing to report".
fn last(catalog: &Catalog, world: &World<'_>, reading: &ClusterReading) -> String {
    let text = match (reading.problems(), reading.whole()) {
        (0, true) => catalog.text(keys::LAST_QUIET),
        (0, false) => catalog.text(keys::LAST_PART),
        _ => {
            let (first, second) = numbers(catalog, reading);
            second.map_or(first.clone(), |second| format!("{first} {second}"))
        }
    };
    let time = catalog.date_time(reading.at, world.now);
    catalog.text_with(keys::LAST, &[("time", &time), ("text", &text)])
}

/// "Read 45 min ago".
fn ago(catalog: &Catalog, millis: i64) -> String {
    let (key, count) = match millis {
        ..HOUR => (keys::AGO_MINUTES, millis / MINUTE),
        HOUR.. if millis < 48 * HOUR => (keys::AGO_HOURS, millis / HOUR),
        _ => (keys::AGO_DAYS, millis / (24 * HOUR)),
    };
    let count = catalog.count(u64::try_from(count).unwrap_or_default());
    catalog.text_with(key, &[("count", &count)])
}

/// How a context signs in, in the words of the picker.
pub fn auth_text(catalog: &Catalog, entry: &ContextEntry) -> String {
    let key = entry.auth.catalog_key();
    match (entry.auth.plugin(), entry.auth.unsupported_name()) {
        (Some(plugin), _) => catalog.text_with(key, &[("plugin", &display_safe(plugin))]),
        (None, Some(name)) => catalog.text_with(key, &[("name", &display_safe(name))]),
        (None, None) => catalog.text(key),
    }
}

// ---------------------------------------------------------------- the sentence

/// The sentence over the rows: what the clusters that were read have together.
fn lede(catalog: &Catalog, rows: &[Row], busy: bool) -> String {
    let (mut critical, mut attention, mut with, mut read) = (0_u32, 0_u32, 0_u64, 0_u64);
    let (mut half, mut never) = (false, 0_u64);
    // The open cluster alone is not a reading of the page.
    let mut others = false;
    for row in rows {
        match row.count {
            Count::Whole {
                critical: own,
                attention: watch,
            }
            | Count::Half {
                critical: own,
                attention: watch,
            } => {
                critical += own;
                attention += watch;
                with += u64::from(own > 0);
                read += 1;
                half |= matches!(row.count, Count::Half { .. });
                others |= !row.open;
            }
            Count::Never => never += u64::from(!row.open),
            Count::Failed | Count::Old => others = true,
        }
    }
    let whole = !half && read == rows.len() as u64;
    let on = |count: u64| catalog.text_count(keys::CLUSTERS, count, &[]);
    let text = if !others && busy {
        return format!("{}.", catalog.text(keys::LEDE_READING));
    } else if !others && never > 0 {
        catalog.text_count(keys::LEDE_NEVER, never, &[])
    } else if critical > 0 {
        let values = on(with);
        let values = [("clusters", values.as_str())];
        let text = catalog.text_count(keys::LEDE_CRITICAL, u64::from(critical), &values);
        if half {
            catalog.text_with(keys::LEDE_AT_LEAST, &[("text", &text)])
        } else {
            text
        }
    } else if attention > 0 {
        let watched = |row: &&Row| match row.count {
            Count::Whole { attention, .. } | Count::Half { attention, .. } => attention > 0,
            _ => false,
        };
        let values = on(rows.iter().filter(watched).count() as u64);
        let key = if whole {
            keys::LEDE_ATTENTION
        } else {
            keys::LEDE_ATTENTION_PART
        };
        catalog.text_count(key, u64::from(attention), &[("clusters", &values)])
    } else if read == 0 {
        let old = rows.iter().any(|row| row.count == Count::Old);
        catalog.text(if old { keys::LEDE_OLD } else { keys::LEDE_NONE })
    } else if whole {
        catalog.text_with(keys::LEDE_QUIET, &[("clusters", &on(read))])
    } else {
        catalog.text(keys::LEDE_QUIET_PART)
    };
    if busy {
        format!(
            "{}.",
            catalog.text_with(keys::LEDE_STILL, &[("text", &text)])
        )
    } else {
        format!("{text}.")
    }
}

/// The sentence under it: how the reading goes, else what the first one leaves out.
fn sub(catalog: &Catalog, rows: &[Row], ui: &ClustersUi, readable: &[String]) -> String {
    let signs_in = |state: &ClusterState| {
        matches!(
            state.step,
            ClusterStep::Waiting { sign_in: true }
                | ClusterStep::Approval(_)
                | ClusterStep::Connecting(ConnectionState::Interactive { .. })
        )
    };
    if ui.busy() {
        let one = ui.states.values().any(signs_in);
        return catalog.text(if one {
            keys::SUB_ONE_AT_A_TIME
        } else {
            keys::SUB_CLOSED
        });
    }
    let of = |which: fn(&Count) -> bool| rows.iter().filter(|row| which(&row.count)).count();
    // The open cluster is not there to be read: its row says why it knows nothing of it.
    let unread = rows.iter().filter(|row| row.count == Count::Never);
    let never = unread.filter(|row| !row.open).count();
    let live = rows.iter().any(|row| row.open && row.count != Count::Never);
    if never > 0 && never >= rows.iter().filter(|row| !row.open).count() && !readable.is_empty() {
        let mut text = catalog.text(keys::SUB_READ_ALL);
        if live {
            text = format!("{text} {}", catalog.text(keys::SUB_LIVE));
        }
        return text;
    }
    let quiet = of(|count| {
        let nothing = Count::Whole {
            critical: 0,
            attention: 0,
        };
        *count == nothing
    });
    // "Nothing to report on 3 clusters" says it already.
    let quiet = if quiet == rows.len() { 0 } else { quiet };
    let facts: Vec<String> = [
        (keys::SUB_QUIET, quiet),
        (
            keys::SUB_HALF,
            of(|count| matches!(count, Count::Half { .. })),
        ),
        (keys::SUB_FAILED, of(|count| *count == Count::Failed)),
        (keys::SUB_NEVER, never),
        (keys::SUB_OLD, of(|count| *count == Count::Old)),
    ]
    .into_iter()
    .filter(|(_, count)| *count > 0)
    .map(|(key, count)| catalog.text_count(key, count as u64, &[]))
    .collect();
    match facts.as_slice() {
        [] => String::new(),
        [one] => format!("{one}."),
        [first @ .., last] => {
            let first = first.join(", ");
            let text = catalog.text_with(keys::AND, &[("first", &first), ("last", last)]);
            format!("{text}.")
        }
    }
}

/// When the clusters were read, or how far the reading is.
fn when(catalog: &Catalog, world: &World<'_>, ui: &ClustersUi, busy: bool) -> String {
    if busy {
        let is_done = |name: &&String| {
            let state = ui.states.get(*name);
            state.is_none_or(|state| !state.step.is_busy())
        };
        let done = ui.asked.iter().filter(is_done).count() as u64;
        let (done, total) = (catalog.count(done), catalog.count(ui.asked.len() as u64));
        let values = [("done", done.as_str()), ("total", total.as_str())];
        return catalog.text_with(keys::WHEN_PROGRESS, &values);
    }
    match read_between(ui) {
        None => catalog.text(keys::WHEN_NEVER),
        Some((from, to)) => {
            let (from, to) = (
                catalog.date_time(from, world.now),
                catalog.date_time(to, world.now),
            );
            if from == to {
                catalog.text_with(keys::WHEN_AT, &[("time", &to)])
            } else {
                catalog.text_with(keys::WHEN_BETWEEN, &[("from", &from), ("to", &to)])
            }
        }
    }
}

/// The oldest and the newest of the readings of the page.
fn read_between(ui: &ClustersUi) -> Option<(UnixMillis, UnixMillis)> {
    let times = ui.chosen.iter().filter_map(|name| {
        let reading = ui.states.get(name)?.reading.as_ref()?;
        Some(reading.at)
    });
    times.fold(None, |both, at| match both {
        None => Some((at, at)),
        Some((from, to)) => Some((from.min(at), to.max(at))),
    })
}

/// What the line of the context picker says after the name of the page.
pub fn wall_hint(catalog: &Catalog, now: UnixMillis, ui: &ClustersUi) -> String {
    if ui.chosen.is_empty() {
        return catalog.text(keys::WALL_HINT);
    }
    let clusters = catalog.text_count(keys::CLUSTERS, ui.chosen.len() as u64, &[]);
    let world = World {
        contexts: &[],
        open: None,
        now,
    };
    match read_between(ui) {
        Some(_) => format!("{clusters} · {}", when(catalog, &world, ui, false)),
        None => clusters,
    }
}

// ---------------------------------------------------------------- the approval

/// The approval the page asks for: only while it is on screen, and until it is answered.
pub fn approval(ui: &UiState) -> Option<&PluginApprovalRequest> {
    if ui.screen != Screen::Clusters {
        return None;
    }
    let asked = ui
        .clusters
        .states
        .values()
        .find_map(|state| match &state.step {
            ClusterStep::Approval(request) => Some(request),
            _ => None,
        })?;
    (ui.clusters.answered.as_deref() != Some(asked.fingerprint.as_str())).then_some(asked)
}

/// "2 other clusters wait for their turn to sign in.", under the approval of one.
pub fn others_wait(catalog: &Catalog, ui: &ClustersUi) -> Option<String> {
    let wait = |state: &&ClusterState| state.step == ClusterStep::Waiting { sign_in: true };
    let count = ui.states.values().filter(wait).count() as u64;
    (count > 0).then(|| catalog.text_count(keys::APPROVAL_OTHERS, count, &[]))
}

/// The user answered [`approval`]: its plugin runs, or the page goes on without its cluster.
pub fn answer(ui: &mut UiState, approve: bool) -> Vec<Effect> {
    let Some(request) = approval(ui).cloned() else {
        return Vec::new();
    };
    ui.clusters.answered = Some(request.fingerprint.clone());
    vec![Effect::Clusters(if approve {
        Ask::Approve(request.fingerprint)
    } else {
        Ask::Skip(request.context)
    })]
}

/// Takes the news of the readings. The answer to an approval is forgotten once it was heard.
pub fn follow(ui: &mut ClustersUi, states: ClusterStates) {
    let still = states.values().any(|state| match &state.step {
        ClusterStep::Approval(request) => ui.answered.as_ref() == Some(&request.fingerprint),
        _ => false,
    });
    if !still {
        ui.answered = None;
    }
    ui.states = states;
}

// ---------------------------------------------------------------- the clicks and the keys

/// What the keyboard stops on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stop {
    /// Its DOM key.
    pub id: String,
    /// What Enter does.
    pub enter: Enter,
}

/// What Enter, or a click, does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Enter {
    /// What the button of this context does.
    Act(String, Act),
    /// Opens this context on this problem.
    Problem(String, (IssueId, Option<String>)),
    /// Nothing.
    Nothing,
}

/// The rows of `page` and their problems, for the keyboard.
pub fn stops(page: &Page) -> Vec<Stop> {
    let mut stops = Vec::new();
    for row in &page.rows {
        stops.push(Stop {
            id: row_id(&row.name),
            enter: row
                .act
                .map_or(Enter::Nothing, |act| Enter::Act(row.name.clone(), act)),
        });
        for problem in row.told.iter().flat_map(|told| &told.worst) {
            stops.push(Stop {
                id: problem.id.clone(),
                enter: Enter::Problem(row.name.clone(), problem.issue.clone()),
            });
        }
    }
    stops
}

/// The DOM key of the current row of `page`: the one the user went to, else the first one.
pub fn current_id(page: &Page, ui: &ClustersUi) -> Option<String> {
    let stops = stops(page);
    let own = ui.selected.as_ref();
    let own = own.and_then(|own| stops.iter().find(|stop| stop.id == *own));
    own.or(stops.first()).map(|stop| stop.id.clone())
}

/// Opens the page: from the list of the contexts, the palette or `G` then `A`. The list
/// closes, also when no context is open yet: it comes back with Escape.
pub fn open(ui: &mut UiState) -> Vec<Effect> {
    let pinned = ui.picker.pinned;
    ui.picker = crate::state::PickerState {
        pinned,
        ..crate::state::PickerState::default()
    };
    go_to(ui, Screen::Clusters)
}

/// Before any context is open, the list of the contexts is behind this page: the way back.
fn back_to_the_contexts(ui: &mut UiState) -> Option<Vec<Effect>> {
    ui.picker
        .pinned
        .then(|| crate::picker::open_picker(ui, None))
}

/// Before any context is open the window has this page and the list of the contexts, nothing
/// else: any other way leads to the list. Run after each change.
pub fn hold_the_contexts(ui: &mut UiState) {
    if ui.picker.pinned && !ui.picker.open && ui.screen != Screen::Clusters {
        // Its field takes the focus when it mounts.
        let _focus = crate::picker::open_picker(ui, None);
    }
}

/// Reads `contexts`: the rows keep their places until it ends.
pub fn read(ui: &mut UiState, contexts: Vec<String>) -> Vec<Effect> {
    if contexts.is_empty() {
        return Vec::new();
    }
    let page = &mut ui.clusters;
    if !page.busy() {
        page.asked.clear();
        page.order.clear();
        for stop in &page.noted.stops {
            if let Enter::Act(name, _) = &stop.enter {
                page.order.push(name.clone());
            }
        }
    }
    for name in &contexts {
        if !page.asked.contains(name) {
            page.asked.push(name.clone());
        }
    }
    vec![Effect::Clusters(Ask::Read(contexts))]
}

/// Opens `context` on its problems: the one that is open shows its page "Issues" at once.
fn go(
    ui: &mut UiState,
    context: String,
    problem: Option<(IssueId, Option<String>)>,
) -> Vec<Effect> {
    let is_open = ui.clusters.noted.is_open(&context);
    let landing = Landing { context, problem };
    if is_open {
        return land(ui, landing);
    }
    let name = landing.context.clone();
    ui.clusters.landing = Some(landing);
    vec![Effect::Clusters(Ask::Open(name))]
}

/// Shows the page "Issues" of the context that is open now, on the problem it was opened for.
fn land(ui: &mut UiState, landing: Landing) -> Vec<Effect> {
    let mut effects = go_to(ui, Screen::Issues);
    let Some((id, namespace)) = landing.problem else {
        return effects;
    };
    // What would hide it: another tab, a search, other namespaces. The choice of the
    // namespaces saved for this context stays as it is.
    ui.issues.tab = IssueTab::Open;
    ui.issues.search.clear();
    ui.table_mut(kd_api::view::TableId::Pods)
        .filter_draft
        .clear();
    let hidden = !ui.namespace.is_all()
        && namespace.is_none_or(|namespace| !ui.namespace.contains(&namespace));
    if hidden {
        effects.extend(crate::lists::set_namespace(ui, NamespaceFilter::all()));
        effects.retain(|effect| !matches!(effect, Effect::SaveNamespaces(_)));
    }
    let until = ui.clock.now() + ARRIVAL;
    ui.clusters.awaited = Some(Awaited { id, until });
    effects
}

/// The context `name` was opened: where the page wanted to go in it.
pub fn arrived(ui: &mut UiState, name: &str) -> Vec<Effect> {
    match ui.clusters.landing.take() {
        Some(landing) if landing.context == name => {
            let mut effects = land(ui, landing);
            // The new host gets the filters of its lists right after, with these.
            effects.retain(|effect| !matches!(effect, Effect::Send { .. }));
            effects
        }
        _ => Vec::new(),
    }
}

/// Highlights the problem the cluster was opened for once `list` has it. Returns its DOM key.
pub fn show_awaited(ui: &mut UiState, list: Option<&IssueList>) -> Option<String> {
    let awaited = ui.clusters.awaited.clone()?;
    if ui.screen != Screen::Issues || ui.clock.now() > awaited.until {
        ui.clusters.awaited = None;
        return None;
    }
    let own = |issue: &&Issue| issue.id == awaited.id || issue.members.contains(&awaited.id);
    let id = list?.open.iter().find(own)?.id.clone();
    // It waits no more ([`crate::issues::select`]): the user goes where they like.
    crate::issues::select(ui, id.clone());
    Some(id.as_str().to_string())
}

/// Does what Enter, or a click, does on the row `id`.
pub fn enter(ui: &mut UiState, id: &str, enter: Enter) -> Vec<Effect> {
    ui.clusters.selected = Some(id.to_string());
    match enter {
        Enter::Problem(name, problem) => go(ui, name, Some(problem)),
        Enter::Act(name, act) => match act {
            Act::Open => go(ui, name, None),
            Act::Read | Act::Again | Act::Retry => read(ui, vec![name]),
            Act::Skip => vec![Effect::Clusters(Ask::Skip(name))],
            Act::Remove => {
                ui.clusters.chosen.retain(|own| *own != name);
                vec![Effect::Clusters(Ask::Keep(ui.clusters.chosen.clone()))]
            }
        },
        Enter::Nothing => Vec::new(),
    }
}

/// The field of the choice has the keyboard: letters type.
pub fn typing(ui: &UiState) -> bool {
    ui.screen == Screen::Clusters && ui.focus == Region::Table && chooses(&ui.clusters)
}

/// Keys while the page has the focus (see the module documentation).
pub fn list_key(ui: &mut UiState, input: &KeyInput) -> KeyOutcome {
    if chooses(&ui.clusters) {
        return choose_key(ui, input);
    }
    if input.is(&KeyName::Escape) {
        // Before any context is open, the list of the contexts is behind this page.
        return match back_to_the_contexts(ui) {
            Some(effects) => KeyOutcome::handled(effects),
            None => KeyOutcome::ignored(),
        };
    }
    if input.command || input.alt {
        return KeyOutcome::ignored();
    }
    let stops = ui.clusters.noted.stops.clone();
    if input.is_char("r") {
        let named = |stop: &Stop| match &stop.enter {
            Enter::Act(name, act) if !matches!(act, Act::Remove | Act::Skip) => {
                (!ui.clusters.noted.is_open(name)).then(|| name.clone())
            }
            _ => None,
        };
        let contexts: Vec<String> = stops.iter().filter_map(named).collect();
        if ui.clusters.busy() {
            return KeyOutcome::handled(Vec::new());
        }
        return KeyOutcome::handled(read(ui, contexts));
    }
    let own = ui.clusters.selected.as_ref();
    let at = own.and_then(|own| stops.iter().position(|stop| stop.id == *own));
    let at = at.unwrap_or(0);
    if input.is(&KeyName::Enter) || input.is_char("d") {
        let Some(stop) = stops.get(at).cloned() else {
            return KeyOutcome::ignored();
        };
        return KeyOutcome::handled(enter(ui, &stop.id, stop.enter));
    }
    let last = stops.len().saturating_sub(1);
    let target = if input.is_char("j") || input.is(&KeyName::ArrowDown) {
        at + 1
    } else if input.is_char("k") || input.is(&KeyName::ArrowUp) {
        at.saturating_sub(1)
    } else if input.is(&KeyName::PageDown) {
        at + PAGE
    } else if input.is(&KeyName::PageUp) {
        at.saturating_sub(PAGE)
    } else if input.is(&KeyName::Home) {
        0
    } else if input.is(&KeyName::End) {
        last
    } else {
        return KeyOutcome::ignored();
    };
    let Some(stop) = stops.get(target.min(last)) else {
        return KeyOutcome::handled(Vec::new());
    };
    ui.clusters.selected = Some(stop.id.clone());
    KeyOutcome::handled(vec![Effect::RevealIssue(stop.id.clone())])
}

// ---------------------------------------------------------------- the choice

/// The choice shows: the user makes it, or no cluster was chosen yet.
pub fn chooses(ui: &ClustersUi) -> bool {
    ui.choosing.is_some() || ui.chosen.is_empty()
}

/// Opens the choice on the contexts of the page.
pub fn choose(ui: &mut UiState) -> Vec<Effect> {
    ui.clusters.choosing = Some(Choosing {
        ticked: ui.clusters.chosen.iter().cloned().collect(),
        ..Choosing::default()
    });
    Vec::new()
}

/// The contexts whose name or server holds the text of the field.
pub fn choices<'a>(contexts: &'a [ContextEntry], query: &str) -> Vec<&'a ContextEntry> {
    let wanted = search_form(query.trim());
    let holds = |text: &str| search_form(text).contains(&wanted);
    contexts
        .iter()
        .filter(|entry| wanted.is_empty() || holds(&entry.name) || holds(&entry.server))
        .collect()
}

fn choosing(ui: &mut UiState) -> &mut Choosing {
    ui.clusters.choosing.get_or_insert_default()
}

/// Ticks a context of the choice, or unticks it: not one Kubetaro cannot sign in to.
pub fn tick(ui: &mut UiState, entry: &ContextEntry) {
    let ticked = &mut choosing(ui).ticked;
    if !ticked.remove(&entry.name) && entry.auth.is_supported() {
        ticked.insert(entry.name.clone());
    }
}

/// Ticks every context the field leaves, or unticks them when they all are.
pub fn tick_all(ui: &mut UiState, contexts: &[ContextEntry]) {
    let own = choosing(ui);
    let shown = choices(contexts, &own.query);
    let names = shown.iter().filter(|entry| entry.auth.is_supported());
    let names: Vec<String> = names.map(|entry| entry.name.clone()).collect();
    if names.iter().all(|name| own.ticked.contains(name)) {
        own.ticked.retain(|name| !names.contains(name));
    } else {
        own.ticked.extend(names);
    }
}

/// The text of the field changed.
pub fn set_query(ui: &mut UiState, text: String) {
    let own = choosing(ui);
    own.query = text;
    own.cursor = 0;
}

/// Puts what is ticked on the page, in the order of the kubeconfig. It contacts nothing.
pub fn put(ui: &mut UiState, contexts: &[ContextEntry]) -> Vec<Effect> {
    let ticked = ui.clusters.choosing.take().unwrap_or_default().ticked;
    let known = contexts.iter().map(|entry| &entry.name);
    // One the kubeconfig lost keeps its row until the user takes it off.
    let lost = ui.clusters.chosen.iter();
    let lost = lost.filter(|name| !contexts.iter().any(|entry| entry.name == **name));
    let chosen: Vec<String> = known
        .chain(lost)
        .filter(|name| ticked.contains(*name))
        .cloned()
        .collect();
    ui.clusters.chosen.clone_from(&chosen);
    let mut effects = vec![Effect::Clusters(Ask::Keep(chosen))];
    effects.extend(focus_region(ui, Region::Table));
    effects
}

/// Gives the choice up: the page as it was.
pub fn give_up(ui: &mut UiState) -> Vec<Effect> {
    ui.clusters.choosing = None;
    if ui.clusters.chosen.is_empty() {
        return back_to_the_contexts(ui).unwrap_or_default();
    }
    focus_region(ui, Region::Table)
}

/// Keys in the field of the choice: it types the ones that are not handled.
fn choose_key(ui: &mut UiState, input: &KeyInput) -> KeyOutcome {
    if input.is(&KeyName::Escape) {
        return KeyOutcome::handled(give_up(ui));
    }
    let contexts = ui.clusters.noted.contexts.clone();
    let contexts = contexts.as_slice();
    let own = choosing(ui);
    let shown = choices(contexts, &own.query);
    let last = shown.len().saturating_sub(1);
    let at = own.cursor.min(last);
    if input.key == KeyName::Enter {
        if input.command {
            return KeyOutcome::handled(put(ui, contexts));
        }
        if let Some(entry) = shown.get(at) {
            tick(ui, entry);
        }
        return KeyOutcome::handled(Vec::new());
    }
    own.cursor = match input.key {
        KeyName::ArrowDown if !input.command => (at + 1).min(last),
        KeyName::ArrowUp if !input.command => at.saturating_sub(1),
        _ => return KeyOutcome::ignored(),
    };
    KeyOutcome::handled(vec![Effect::RevealIssue(choice_id(own.cursor))])
}

/// The DOM key of the row `index` of the choice.
pub fn choice_id(index: usize) -> String {
    format!("clu-choice-{index}")
}
