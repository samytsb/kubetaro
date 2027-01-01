//! The Overview (O1, O4 to O6 of `docs/behaviour.md`), without drawing: what the UI owns
//! about it, its keyboard, what each thing on it opens, and the plain computations behind
//! it. The drawing is [`crate::ui::overview`].
//!
//! - [`deck`]: the geometry of the page;
//! - [`lead`]: the geometry of the lead chart and of its lanes;
//! - [`marks`]: what is pointed at and what is pinned.
//!
//! # Data
//!
//! The summary and the series come from the host (`Event::OverviewUpdated`,
//! `Event::OverviewSeriesUpdated`), folded into [`crate::source::HostData`]; the counts of
//! this second come from the snapshot of the Nodes ([`kd_api::fleet::FleetSnapshot`]). The UI subscribes once
//! per context generation and range ([`subscription_due`]); the subscription lasts the
//! whole session, so the page is up to date whenever it is shown.
//!
//! # What is pointed at
//!
//! One state for all the charts: [`marks::MarksUi`]. The keyboard writes there too: the mark
//! of a stop is an index here, and what it points at goes to the same place as the pointer's. [`Board`] says what each stop holds: the page fills it just
//! before a key is read ([`crate::ui::overview::board`]), so that this module needs no
//! data of the cluster.
//!
//! # Keyboard (the page is the content region, Cmd+2)
//!
//! - `1`, `2`, `3`: the range (1 h, 24 h, 7 j);
//! - j/k, ↓/↑, Home, End: the stop ([`Stop::ALL`], those that are drawn);
//! - h/l, ←/→: the mark inside the stop;
//! - Space pins what is marked, Enter opens it;
//! - `T`: the chart as a table; `w`: the main issue;
//! - Escape: closes a detail drawer that lies over the page, else gives back one step: the
//!   table, the pin, the point, the mark of the keyboard;
//! - G then O shows the page from anywhere ([`crate::keys`]; Cmd+0 shows the Issues
//!   screen).

pub mod deck;
pub mod lead;
pub mod marks;

use std::sync::Arc;

use kd_api::detail::DetailTab;
use kd_api::fleet::{FleetSnapshot, PodTrouble, Seat};
use kd_api::issues::{Issue, IssueId};
use kd_api::overview::{OverviewBucket, OverviewRange, OverviewSeries, Reading};
use kd_api::resources::ResourceId;
use kd_api::time::DurationMillis;
use kd_api::view::ListView;
use kd_api::view::{NamespaceFilter, SortColumn, SortDirection, SortSpec, TableId};
use kd_api::{Command, ObjectKey, UnixMillis};

use crate::keys::{Effect, KeyInput, KeyName, KeyOutcome, focus_region};
use crate::source::Frame;
use crate::state::{Region, Screen, UiState};

use marks::{Mark, Pinned};

/// One minute, in milliseconds.
const MINUTE: i64 = 60_000;

/// Whether the Overview is in sight, with a context open and no context picker over it. Out
/// of sight the header draws nothing (O8), and the host keeps no snapshot of the Nodes up to
/// date.
pub fn in_sight(ui: &UiState, frame: &Frame) -> bool {
    ui.screen == Screen::Overview && !ui.picker.open && !frame.no_context()
}

/// What the UI owns about the Overview.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OverviewUi {
    /// The history the charts show (24 h by default).
    pub range: OverviewRange,
    /// The stop of the keyboard, `None` before the first move.
    pub cursor: Option<Stop>,
    /// The mark of that stop (h/l), an index in its entries.
    pub mark: Option<usize>,
    /// What each stop holds, while a key is read; empty the rest of the time.
    pub board: Board,
}

/// The stops of the page, in keyboard (and reading) order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Stop {
    /// The headline and its buttons.
    Headline,
    /// The Pods out of Running over the period, and the lanes under them.
    Lead,
    /// The open issues, or what ended in the period when none is open.
    Problems,
    /// One cell per Node.
    Cabinets,
    /// The Pods out of Running by namespace.
    Namespaces,
    /// What no Pod has asked for.
    FreeRoom,
    /// The volumes and the Services.
    LastLine,
}

impl Stop {
    /// Every stop, in order.
    pub const ALL: [Stop; 7] = [
        Stop::Headline,
        Stop::Lead,
        Stop::Problems,
        Stop::Cabinets,
        Stop::Namespaces,
        Stop::FreeRoom,
        Stop::LastLine,
    ];

    /// The id of its element.
    pub fn id(self) -> &'static str {
        match self {
            Stop::Headline => "stop-headline",
            Stop::Lead => "stop-lead",
            Stop::Problems => "stop-problems",
            Stop::Cabinets => "stop-cabinets",
            Stop::Namespaces => "stop-names",
            Stop::FreeRoom => "stop-free",
            Stop::LastLine => "stop-last",
        }
    }

    /// Whether it can be read as a table.
    pub fn has_table(self) -> bool {
        !matches!(self, Stop::Headline | Stop::Problems | Stop::LastLine)
    }
}

/// One thing the mark of the keyboard stands on.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Entry {
    /// What it points at, in every chart; empty for a button.
    pub mark: Mark,
    /// What Enter opens.
    pub target: Option<Target>,
    /// What it says, as a sentence.
    pub say: String,
}

/// A stop that is drawn, and what it holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shelf {
    /// Which one.
    pub stop: Stop,
    /// What the mark goes through, in order.
    pub entries: Vec<Entry>,
    /// Where the mark starts: at now on the lead chart, on the Node with the most failing
    /// Pods in the cabinets.
    pub start: usize,
}

impl Target {
    /// The Issues screen on `issue`.
    pub fn issue(issue: &Issue) -> Target {
        Target::Issue(issue.id.clone(), issue.cause.key.namespace.clone())
    }
}

/// What the page holds now: its stops, in order, and what each one has.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Board {
    /// The stops that are drawn; none: not told, all of them count.
    pub stops: Vec<Shelf>,
    /// The main issue, when one is open: what `w` opens.
    pub issue: Option<Target>,
}

impl Board {
    /// The stops the keyboard goes through.
    fn order(&self) -> Vec<Stop> {
        if self.stops.is_empty() {
            return Stop::ALL.to_vec();
        }
        self.stops.iter().map(|shelf| shelf.stop).collect()
    }

    /// What `stop` has, when it is drawn.
    pub fn shelf(&self, stop: Stop) -> Option<&Shelf> {
        self.stops.iter().find(|shelf| shelf.stop == stop)
    }
}

/// The kinds the page opens in the generic browser.
pub mod kinds {
    use kd_api::resources::ResourceId;

    /// Nodes.
    pub fn nodes() -> ResourceId {
        ResourceId::of("", "nodes")
    }

    /// Namespaces.
    pub fn namespaces() -> ResourceId {
        ResourceId::of("", "namespaces")
    }

    /// Deployments.
    pub fn deployments() -> ResourceId {
        ResourceId::of("apps", "deployments")
    }

    /// Services.
    pub fn services() -> ResourceId {
        ResourceId::of("", "services")
    }

    /// PersistentVolumeClaims.
    pub fn persistent_volume_claims() -> ResourceId {
        ResourceId::of("", "persistentvolumeclaims")
    }

    /// Events.
    pub fn events() -> ResourceId {
        ResourceId::of("", "events")
    }
}

/// What a click (or Enter) on a thing of the page opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// A screen: the Pods table or the ESO view (both sorted by severity, the failing
    /// objects first).
    Screen(Screen),
    /// A list on one of its saved views: a failing figure lands on the failing objects,
    /// with the view's tab and its "Status" token in the filter row.
    View(Screen, ListView),
    /// The Pods that restarted ("Restarting" view), sorted by restarts, most first.
    PodsByRestarts,
    /// The generic table of a kind, in one namespace or in the namespace picked.
    Kind {
        /// The kind.
        kind: ResourceId,
        /// The namespace to pick for every list (a namespace row); `None`
        /// keeps the namespace picked.
        namespace: Option<String>,
    },
    /// The Pods of one namespace, picked for every list as its token does.
    PodsIn(String),
    /// The Issues screen on this issue, whose cause is in this namespace ([`Target::issue`]).
    Issue(IssueId, Option<String>),
    /// The ESO view with the drawer of this ExternalSecret on its Why tab ("Pourquoi ?").
    Chain(ObjectKey),
    /// The drawer of an object on a tab, over its list (`None`: a kind without a list,
    /// over the screen shown; [`crate::palette::list_screen`]).
    Detail(ObjectKey, DetailTab, Option<Screen>),
}

/// Opens `target` from the page: the screen shows with the focus on its table,
/// a kind opens in the generic browser (in a namespace), "Pourquoi ?" opens the drawer
/// of the ExternalSecret on its Why tab over the ESO view, an object opens in the
/// drawer over its own list (⌘[ comes back to the page).
pub fn open(ui: &mut UiState, target: Target) -> Vec<Effect> {
    let show = |ui: &mut UiState, screen: Screen| {
        let mut effects = crate::keys::show_screen(ui, screen);
        ui.sidebar_cursor = screen.into();
        effects.extend(focus_region(ui, Region::Table));
        effects
    };
    match target {
        Target::Screen(screen) => show(ui, screen),
        Target::View(screen, view) => {
            let mut effects = show(ui, screen);
            effects.extend(crate::lists::set_view(ui, screen.table(), view));
            effects
        }
        Target::PodsByRestarts => {
            let mut effects = show(ui, Screen::Pods);
            effects.extend(crate::lists::set_view(
                ui,
                TableId::Pods,
                ListView::Restarting,
            ));
            effects.push(Effect::Send {
                table: TableId::Pods,
                command: Command::SetSort {
                    table: TableId::Pods,
                    sort: SortSpec {
                        column: SortColumn::Restarts,
                        direction: SortDirection::Descending,
                    },
                },
            });
            effects
        }
        Target::Kind { kind, namespace } => {
            let mut effects = show(ui, Screen::Kind(kind));
            // A namespace row picks that namespace alone for every list, as the token
            // does.
            if let Some(namespace) = namespace {
                effects.extend(crate::lists::set_namespace(
                    ui,
                    NamespaceFilter::one(namespace),
                ));
            }
            effects
        }
        Target::PodsIn(namespace) => {
            let mut effects = show(ui, Screen::Pods);
            effects.extend(crate::lists::set_namespace(
                ui,
                NamespaceFilter::one(namespace),
            ));
            effects
        }
        Target::Issue(id, namespace) => {
            let mut effects = show(ui, Screen::Issues);
            effects.extend(crate::issues::uncover(ui, namespace.as_deref()));
            crate::issues::select(ui, id);
            ui.issues.reveal = true;
            effects
        }
        Target::Chain(key) => {
            let list = Some(Screen::ExternalSecrets);
            crate::drawer::open_object(ui, list, key, DetailTab::Why)
        }
        Target::Detail(key, tab, list) => crate::drawer::open_object(ui, list, key, tab),
    }
}

/// What a click on `mark` does, Space too: it is pinned; a second click opens what a
/// status or a namespace stands for, and nothing for a moment, which has no list.
pub fn pin(ui: &mut UiState, mark: Mark) -> Vec<Effect> {
    match ui.marks.pin(mark.clone()) {
        Pinned::New => Vec::new(),
        Pinned::Again => match list_of(&mark) {
            Some(target) => {
                ui.marks.clear();
                open(ui, target)
            }
            None => Vec::new(),
        },
    }
}

/// The list a second click on `mark` opens.
fn list_of(mark: &Mark) -> Option<Target> {
    if let Some(namespace) = &mark.namespace {
        return Some(Target::PodsIn(namespace.to_string()));
    }
    let view = match mark.trouble? {
        PodTrouble::Pending => ListView::Pending,
        _ => ListView::Failing,
    };
    Some(Target::View(Screen::Pods, view))
}

/// Whether `mark` can be pinned: a moment, a status or a namespace. A Node, a Pod and an
/// issue open at once.
fn can_pin(mark: &Mark) -> bool {
    mark.moment.is_some() || mark.trouble.is_some() || mark.namespace.is_some()
}

/// Keys while the page has the focus (see the module documentation).
pub fn overview_key(ui: &mut UiState, input: &KeyInput) -> KeyOutcome {
    if let Some(range) = range_of(input) {
        set_range(ui, range);
        return KeyOutcome::handled(crate::keys::focus_after_pick(ui));
    }
    let arrow = |key: KeyName| input.is(&key);
    let order = ui.overview.board.order();
    let last = order.len() - 1;
    let current = ui
        .overview
        .cursor
        .and_then(|stop| order.iter().position(|of| *of == stop));
    let next = if input.is_char("j") || arrow(KeyName::ArrowDown) {
        Some(current.map_or(0, |index| (index + 1).min(last)))
    } else if input.is_char("k") || arrow(KeyName::ArrowUp) {
        Some(current.map_or(0, |index| index.saturating_sub(1)))
    } else if arrow(KeyName::Home) {
        Some(0)
    } else if arrow(KeyName::End) {
        Some(last)
    } else {
        None
    };
    if let Some(stop) = next.and_then(|index| order.get(index).copied()) {
        if ui.overview.cursor != Some(stop) {
            ui.overview.cursor = Some(stop);
            // What the mark of the other stop pointed at goes with it.
            if ui.overview.mark.take().is_some() {
                ui.marks.clear();
            }
        }
        return KeyOutcome::handled(Vec::new());
    }
    let forward = if input.is_char("l") || arrow(KeyName::ArrowRight) {
        Some(true)
    } else if input.is_char("h") || arrow(KeyName::ArrowLeft) {
        Some(false)
    } else {
        None
    };
    if let Some(forward) = forward {
        move_mark(ui, forward);
        return KeyOutcome::handled(Vec::new());
    }
    if input.is_char("t") || input.is_char("T") {
        let stop = ui.overview.cursor.filter(|stop| stop.has_table());
        let stop = stop.unwrap_or(Stop::Lead);
        ui.marks.table = match ui.marks.table {
            Some(_) => None,
            None => Some(stop),
        };
        return KeyOutcome::handled(Vec::new());
    }
    if input.is_char("w") {
        // Nothing when all is well: the key stays free.
        return match ui.overview.board.issue.clone() {
            Some(issue) => KeyOutcome::handled(open(ui, issue)),
            None => KeyOutcome::ignored(),
        };
    }
    if input.is_char(" ") {
        let mark = marked(ui).map(|entry| entry.mark.clone());
        return match mark.filter(can_pin) {
            // Space never opens: Enter does.
            Some(mark) => {
                ui.marks.pin(mark);
                KeyOutcome::handled(Vec::new())
            }
            None => KeyOutcome::ignored(),
        };
    }
    if input.is(&KeyName::Enter) {
        return match marked(ui).and_then(|entry| entry.target.clone()) {
            Some(target) => {
                ui.marks.clear();
                KeyOutcome::handled(open(ui, target))
            }
            // A thing that ended has no list: Enter keeps its moment, as a click does.
            None if ui.overview.cursor == Some(Stop::Problems) => {
                match marked(ui).map(|entry| entry.mark.clone()).filter(can_pin) {
                    Some(mark) => {
                        ui.marks.pin(mark);
                        KeyOutcome::handled(Vec::new())
                    }
                    None => KeyOutcome::ignored(),
                }
            }
            None => KeyOutcome::ignored(),
        };
    }
    if input.is(&KeyName::Escape) {
        return release(ui);
    }
    KeyOutcome::ignored()
}

/// Escape: a drawer over the page closes first, as on the lists, then one step at a time.
fn release(ui: &mut UiState) -> KeyOutcome {
    if ui.detail.is_some() {
        return KeyOutcome::handled(crate::keys::close_detail(ui));
    }
    if ui.marks.release() {
        return KeyOutcome::handled(Vec::new());
    }
    if ui.overview.cursor.take().is_some() {
        ui.overview.mark = None;
        return KeyOutcome::handled(Vec::new());
    }
    KeyOutcome::ignored()
}

/// What the mark of the keyboard stands on. On the headline Enter works before any move:
/// its first button is the one a reader wants.
fn marked(ui: &UiState) -> Option<&Entry> {
    let stop = ui.overview.cursor?;
    let index = match ui.overview.mark {
        None if stop == Stop::Headline => 0,
        mark => mark?,
    };
    ui.overview.board.shelf(stop)?.entries.get(index)
}

/// Moves the mark inside the stop, and points at what it is on.
fn move_mark(ui: &mut UiState, forward: bool) {
    let stop = *ui.overview.cursor.get_or_insert(Stop::Lead);
    let Some(shelf) = ui.overview.board.shelf(stop) else {
        return;
    };
    let Some(last) = shelf.entries.len().checked_sub(1) else {
        return;
    };
    let index = match ui.overview.mark {
        None => shelf.start.min(last),
        Some(mark) if forward => (mark + 1).min(last),
        Some(mark) => mark.min(last + 1).saturating_sub(1),
    };
    let mark = shelf.entries[index].mark.clone();
    ui.overview.mark = Some(index);
    ui.marks.point(mark);
}

/// The period of `1`, `2` and `3`, here and over the charts of a detail
/// ([`crate::usage_history`]).
pub fn range_of(input: &KeyInput) -> Option<OverviewRange> {
    // The digit keys by physical key too: AZERTY gives `&`, `é`, `"` without Shift.
    let digit = match &input.key {
        _ if input.command || input.alt => None,
        KeyName::Char(text) if text == "1" => Some(1),
        KeyName::Char(text) if text == "2" => Some(2),
        KeyName::Char(text) if text == "3" => Some(3),
        _ => input.digit,
    };
    match digit {
        Some(1) => Some(OverviewRange::Hour),
        Some(2) => Some(OverviewRange::Day),
        Some(3) => Some(OverviewRange::Week),
        _ => None,
    }
}

/// Picks the range of the charts (a click on the switch, or `1` `2` `3`); the moments of
/// the old periods go away. The subscription follows ([`subscription_due`]).
pub fn set_range(ui: &mut UiState, range: OverviewRange) {
    if ui.overview.range != range {
        ui.overview.range = range;
        ui.overview.mark = None;
        ui.marks.point.moment = None;
        ui.marks.pin.moment = None;
    }
}

/// The `SubscribeOverview` to send, if the host has not been asked for `range` in
/// this context generation yet. `sent` is what was last sent (generation, range).
pub fn subscription_due(
    sent: Option<(u64, OverviewRange)>,
    context_gen: u64,
    range: OverviewRange,
) -> Option<Command> {
    (sent != Some((context_gen, range))).then_some(Command::SubscribeOverview { range })
}

// ---------------------------------------------------------------- history

/// How much of the range the history covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum History {
    /// No minute closed yet.
    Starting,
    /// The history started inside the range: `minutes` recorded so far.
    Filling {
        /// The minutes recorded in the range.
        minutes: i64,
    },
    /// The history reaches the start of the range (gaps where the app was closed
    /// are hatched or empty, not reported here).
    Full,
}

/// How much of the range of `series` its samples cover.
pub fn history(series: &OverviewSeries) -> History {
    let covered: DurationMillis = series.buckets.iter().map(|bucket| bucket.covered).sum();
    let range_start = series
        .buckets
        .first()
        .map_or(series.at, |bucket| bucket.start);
    match series.collecting_since {
        None if covered == 0 => History::Starting,
        Some(since) if since <= range_start => History::Full,
        _ if covered == 0 => History::Starting,
        _ => History::Filling {
            minutes: covered / MINUTE,
        },
    }
}

/// Whether a bucket holds no sample (nothing was counted, or before the history).
pub fn empty_bucket(bucket: &OverviewBucket) -> bool {
    bucket.covered <= 0
}

// ---------------------------------------------------------------- readings

/// A reading older than this shows its time ("relevé à 18:31"): longer than the slowest turn of
/// the readings, nine minutes (`kd_core::overview::probe`), and the requests of that turn.
pub const OLD_READING_MS: i64 = 12 * MINUTE;

/// The time of a reading to show next to its numbers: a failed or refused reading
/// that kept no value has none; an old one (offline start, slow probe) has its `at`.
pub fn reading_age<T>(reading: &Reading<T>, now: UnixMillis) -> Option<UnixMillis> {
    match reading {
        Reading::Ready { at, .. } if now - at > OLD_READING_MS => Some(*at),
        _ => None,
    }
}

// ---------------------------------------------------------------- the past

/// What the app knows of a period.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Past {
    /// It counted.
    Counted,
    /// It did not: it was closed, or it read a list again.
    Closed,
    /// It had never run yet.
    Before,
}

/// The period pointed at, or pinned (O5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Moment {
    /// Its place in the series.
    pub index: usize,
    /// Its start: its identity.
    pub start: UnixMillis,
    /// Its end, or now: the time it is named after, when its Pods were counted.
    pub end: UnixMillis,
    /// What is known of it.
    pub past: Past,
}

/// The end of the period pointed at or pinned, without its series: a period counts what was
/// true at its end, and the last one is still open. It is the time the page says ("State at
/// 08:00" for the hour from 07:00); the mark itself holds the start.
pub fn moment_end(ui: &UiState, now: UnixMillis) -> Option<UnixMillis> {
    let start = ui.marks.shown().moment?;
    Some((start + ui.overview.range.bucket_ms()).min(now))
}

/// The period of `series` that starts at `start`; `None` when the series has no such
/// period (another range, or a day that went on).
pub fn moment(series: &OverviewSeries, start: UnixMillis) -> Option<Moment> {
    let index = series
        .buckets
        .iter()
        .position(|bucket| bucket.start == start)?;
    let bucket = &series.buckets[index];
    let past = if index + 1 == series.buckets.len() || bucket.pods.is_some() {
        Past::Counted
    } else if lead::before_history(series, bucket) {
        Past::Before
    } else {
        Past::Closed
    };
    Some(Moment {
        index,
        start,
        end: lead::end_of(series, start),
        past,
    })
}

// ---------------------------------------------------------------- the count again

/// What the page counts again when something is marked: a moment, a status or a namespace.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Question {
    /// The epoch of the snapshot it is asked of.
    pub epoch: u32,
    /// Its revision.
    pub revision: u32,
    /// Only the Pods that failed or waited at that instant already.
    pub end: Option<UnixMillis>,
    /// Only this status.
    pub trouble: Option<PodTrouble>,
    /// Only this namespace.
    pub namespace: Option<Arc<str>>,
}

impl Question {
    /// The question `mark` asks of `snapshot`, the end of its moment being `end`.
    pub fn of(snapshot: &FleetSnapshot, mark: &Mark, end: Option<UnixMillis>) -> Question {
        Question {
            epoch: snapshot.epoch,
            revision: snapshot.revision,
            end,
            trouble: mark.trouble,
            namespace: mark.namespace.clone(),
        }
    }

    /// Nothing is marked: the counts of the snapshot are the answer.
    pub fn is_plain(&self) -> bool {
        self.end.is_none() && self.trouble.is_none() && self.namespace.is_none()
    }
}

/// The Pods that fail or wait and answer a [`Question`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Tally {
    /// Of each Node, by its seat. A question about Pending Pods counts those; any other one counts
    /// the failing Pods.
    pub seats: Vec<u32>,
    /// Of each zone, the same way.
    pub zones: Vec<u32>,
    /// Of each namespace, by status ([`lead::BANDS`]). The status asked is not applied: a
    /// bar keeps its parts and the drawing dims the others.
    pub namespaces: Vec<[u32; 4]>,
}

impl Tally {
    /// Counts the Pods of `snapshot` that answer `question`.
    pub fn of(snapshot: &FleetSnapshot, question: &Question) -> Tally {
        let mut tally = Tally {
            seats: vec![0; snapshot.seats.len()],
            zones: vec![0; snapshot.zones.len()],
            namespaces: vec![[0; 4]; snapshot.namespaces.len()],
        };
        if question.is_plain() {
            for (seat, node) in snapshot.seats.iter().enumerate() {
                tally.seats[seat] = node.as_ref().map_or(0, |node| u32::from(node.failing));
            }
            for (zone, count) in snapshot.zones.iter().zip(&mut tally.zones) {
                *count = zone.failing;
            }
            for (namespace, counts) in snapshot.namespaces.iter().zip(&mut tally.namespaces) {
                *counts = [
                    namespace.crash,
                    namespace.image,
                    namespace.other,
                    namespace.pending,
                ];
            }
            return tally;
        }
        let pods = match question.end {
            Some(end) => snapshot.unwell_at(end),
            None => &snapshot.unwell,
        };
        for pod in pods {
            let Some(band) = lead::band_of(pod.trouble) else {
                continue;
            };
            let namespace = usize::from(pod.namespace);
            if let Some(counts) = tally.namespaces.get_mut(namespace) {
                counts[band] += 1;
            }
            let named = question.namespace.as_ref().is_none_or(|name| {
                snapshot
                    .namespaces
                    .get(namespace)
                    .is_some_and(|of| of.name == *name)
            });
            let lit = match question.trouble {
                Some(trouble) => pod.trouble == trouble,
                None => pod.trouble.is_failing(),
            };
            let Some(seat) = pod.seat.filter(|_| named && lit) else {
                continue;
            };
            if let Some(count) = tally.seats.get_mut(usize::from(seat)) {
                *count += 1;
            }
            let zone = snapshot.node(seat).map(|node| usize::from(node.zone));
            if let Some(count) = zone.and_then(|zone| tally.zones.get_mut(zone)) {
                *count += 1;
            }
        }
        tally
    }

    /// The count of the Node at `seat`.
    pub fn seat(&self, seat: Seat) -> u32 {
        self.seats.get(usize::from(seat)).copied().unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kd_api::Kind;

    fn press(ui: &mut UiState, text: &str) -> KeyOutcome {
        overview_key(ui, &KeyInput::char(text))
    }

    fn tap(ui: &mut UiState, key: KeyName) -> KeyOutcome {
        overview_key(ui, &KeyInput::plain(key))
    }

    fn overview_ui() -> UiState {
        let mut ui = UiState::default();
        ui.show_screen(Screen::Overview);
        ui
    }

    fn at(moment: i64) -> Entry {
        Entry {
            mark: Mark {
                moment: Some(moment),
                ..Mark::default()
            },
            ..Entry::default()
        }
    }

    /// The Services come back every nine minutes at most: a reading made on time has no age.
    #[test]
    fn a_reading_made_on_time_has_no_age() {
        let now = 1_000 * MINUTE;
        let read = |ago: i64| Reading::Ready {
            value: (),
            at: now - ago,
            truncated: false,
        };
        assert_eq!(reading_age(&read(9 * MINUTE + MINUTE / 2), now), None);
        let late = 13 * MINUTE;
        assert_eq!(reading_age(&read(late), now), Some(now - late));
    }

    fn of_namespace(name: &str) -> Entry {
        Entry {
            mark: Mark {
                namespace: Some(name.into()),
                ..Mark::default()
            },
            target: Some(Target::PodsIn(name.to_string())),
            say: String::new(),
        }
    }

    /// A page without the list of the problems nor the cabinets: the headline, three periods
    /// and a lane, two namespaces.
    fn board() -> Board {
        let button = |target| Entry {
            target: Some(target),
            ..Entry::default()
        };
        let shelf = |stop, start, entries| Shelf {
            stop,
            entries,
            start,
        };
        Board {
            stops: vec![
                shelf(
                    Stop::Headline,
                    0,
                    vec![
                        button(Target::Issue(IssueId("main".to_string()), None)),
                        button(Target::Screen(Screen::Issues)),
                    ],
                ),
                shelf(
                    Stop::Lead,
                    2,
                    vec![at(1), at(2), at(3), button(Target::PodsByRestarts)],
                ),
                shelf(
                    Stop::Namespaces,
                    0,
                    vec![of_namespace("api"), of_namespace("cron")],
                ),
            ],
            issue: Some(Target::Issue(IssueId("main".to_string()), None)),
        }
    }

    fn page() -> UiState {
        let mut ui = overview_ui();
        ui.overview.board = board();
        ui
    }

    #[test]
    fn the_range_switches_with_1_2_3_and_forgets_the_pinned_moment() {
        use crate::keys::FocusTarget;
        let mut ui = overview_ui();
        assert_eq!(ui.overview.range, OverviewRange::Day, "24 h by default");
        ui.overview.cursor = Some(Stop::Lead);
        ui.overview.mark = Some(5);
        ui.marks.pin.moment = Some(5);
        ui.marks.pin.trouble = Some(PodTrouble::CrashLoop);
        // The keyboard goes back to the page: the ring is not left on the period that was
        // clicked before.
        assert_eq!(
            press(&mut ui, "1").effects,
            [Effect::Focus(FocusTarget::Table)]
        );
        assert_eq!(ui.overview.range, OverviewRange::Hour);
        assert_eq!((ui.overview.mark, ui.marks.pin.moment), (None, None));
        assert!(ui.marks.pin.trouble.is_some(), "a status is of every range");
        press(&mut ui, "3");
        assert_eq!(ui.overview.range, OverviewRange::Week);
        press(&mut ui, "2");
        assert_eq!(ui.overview.range, OverviewRange::Day);

        // The subscription follows: once per generation and range.
        let sent = Some((4, OverviewRange::Day));
        assert_eq!(subscription_due(sent, 4, OverviewRange::Day), None);
        assert_eq!(
            subscription_due(sent, 4, OverviewRange::Week),
            Some(Command::SubscribeOverview {
                range: OverviewRange::Week
            })
        );
        assert!(subscription_due(sent, 5, OverviewRange::Day).is_some());
        assert!(subscription_due(None, 4, OverviewRange::Day).is_some());
    }

    #[test]
    fn the_cursor_walks_the_stops_that_are_drawn() {
        let mut ui = page();
        for (key, stop) in [
            ("j", Stop::Headline),
            ("j", Stop::Lead),
            // The problems and the cabinets are not drawn: they are passed over.
            ("j", Stop::Namespaces),
            ("j", Stop::Namespaces),
            ("k", Stop::Lead),
        ] {
            assert!(press(&mut ui, key).handled);
            assert_eq!(ui.overview.cursor, Some(stop));
        }
        tap(&mut ui, KeyName::End);
        assert_eq!(ui.overview.cursor, Some(Stop::Namespaces));
        tap(&mut ui, KeyName::ArrowUp);
        assert_eq!(ui.overview.cursor, Some(Stop::Lead));
    }

    #[test]
    fn the_mark_points_at_what_it_is_on_and_opens_it() {
        let mut ui = page();
        ui.overview.cursor = Some(Stop::Lead);
        press(&mut ui, "h");
        assert_eq!(ui.marks.point.moment, Some(3), "it starts at now");
        tap(&mut ui, KeyName::ArrowLeft);
        assert_eq!(ui.marks.point.moment, Some(2));
        assert!(
            !tap(&mut ui, KeyName::Enter).handled,
            "no list for a moment"
        );
        assert!(press(&mut ui, " ").handled);
        assert_eq!(ui.marks.pin.moment, Some(2));
        // Another stop: its marks start again, what is pinned stays.
        press(&mut ui, "j");
        assert_eq!((ui.overview.mark, ui.marks.point.moment), (None, None));
        press(&mut ui, "l");
        press(&mut ui, "l");
        press(&mut ui, "l");
        assert_eq!(ui.marks.shown().namespace.as_deref(), Some("cron"));
        assert_eq!(ui.marks.shown().moment, Some(2));
        assert!(tap(&mut ui, KeyName::Enter).handled);
        assert_eq!(ui.screen, Screen::Pods);
        assert_eq!(ui.namespace.single(), Some("cron"));
        assert!(ui.marks.point.is_empty(), "nothing is pointed at on a list");
    }

    #[test]
    fn enter_opens_an_open_issue_and_keeps_the_moment_of_what_ended() {
        let mut ui = page();
        let issue = Entry {
            target: Some(Target::Issue(IssueId("second".to_string()), None)),
            ..Entry::default()
        };
        ui.overview.board.stops.push(Shelf {
            stop: Stop::Problems,
            entries: vec![at(7), issue],
            start: 0,
        });
        ui.overview.cursor = Some(Stop::Problems);
        press(&mut ui, "l");
        assert!(tap(&mut ui, KeyName::Enter).handled);
        assert_eq!(ui.marks.pin.moment, Some(7));
        assert_eq!(ui.screen, Screen::Overview, "it has no list");
        press(&mut ui, "l");
        assert!(tap(&mut ui, KeyName::Enter).handled);
        assert_eq!(ui.issues.selected, Some(IssueId("second".to_string())));
    }

    #[test]
    fn w_opens_the_main_issue_and_does_nothing_when_all_is_well() {
        let mut ui = page();
        assert!(press(&mut ui, "w").handled);
        assert_eq!(ui.screen, Screen::Issues);
        let mut ui = page();
        ui.overview.board.issue = None;
        assert!(!press(&mut ui, "w").handled);
        // On the headline Enter opens its first button before any move of the mark.
        let mut ui = page();
        press(&mut ui, "j");
        tap(&mut ui, KeyName::Enter);
        assert_eq!(ui.issues.selected, Some(IssueId("main".to_string())));
    }

    #[test]
    fn escape_gives_back_the_drawer_the_table_the_pin_the_point_then_the_cursor() {
        let mut ui = page();
        ui.overview.cursor = Some(Stop::Lead);
        press(&mut ui, "h");
        press(&mut ui, " ");
        assert!(press(&mut ui, "T").handled);
        let pod = ObjectKey::namespaced(Kind::Pod, "checkout", "api-0");
        open(&mut ui, Target::Detail(pod, DetailTab::Overview, None));
        let left = |ui: &UiState| {
            [
                ui.detail.is_some(),
                ui.marks.table.is_some(),
                !ui.marks.pin.is_empty(),
                !ui.marks.point.is_empty(),
                ui.overview.cursor.is_some(),
            ]
        };
        for step in 0..5 {
            let mut expected = [true; 5];
            expected[..step].fill(false);
            assert_eq!(left(&ui), expected);
            assert!(tap(&mut ui, KeyName::Escape).handled);
        }
        assert_eq!(left(&ui), [false; 5]);
        assert!(!tap(&mut ui, KeyName::Escape).handled);
    }

    #[test]
    fn t_shows_the_chart_of_the_cursor_as_a_table_and_hides_it() {
        let mut ui = page();
        press(&mut ui, "t");
        assert_eq!(
            ui.marks.table,
            Some(Stop::Lead),
            "the first chart by default"
        );
        press(&mut ui, "t");
        assert_eq!(ui.marks.table, None);
        ui.overview.cursor = Some(Stop::Namespaces);
        press(&mut ui, "T");
        assert_eq!(ui.marks.table, Some(Stop::Namespaces));
    }

    #[test]
    fn a_second_click_opens_the_list_of_what_is_pinned() {
        let mut ui = overview_ui();
        let moment = Mark {
            moment: Some(4),
            ..Mark::default()
        };
        assert!(pin(&mut ui, moment.clone()).is_empty());
        assert!(pin(&mut ui, moment).is_empty(), "a moment has no list");
        assert_eq!(ui.screen, Screen::Overview);
        for (trouble, view) in [
            (PodTrouble::ImagePull, ListView::Failing),
            (PodTrouble::Pending, ListView::Pending),
        ] {
            let mut ui = overview_ui();
            let mark = Mark {
                trouble: Some(trouble),
                ..Mark::default()
            };
            pin(&mut ui, mark.clone());
            assert_eq!(ui.screen, Screen::Overview);
            pin(&mut ui, mark);
            assert_eq!((ui.screen, ui.pods.view), (Screen::Pods, view));
        }
        let mut ui = overview_ui();
        let mark = of_namespace("api").mark;
        pin(&mut ui, mark.clone());
        pin(&mut ui, mark);
        assert_eq!(ui.namespace.single(), Some("api"));
    }

    #[test]
    fn each_thing_opens_its_list() {
        // The lane of the Nodes opens their table.
        let mut ui = overview_ui();
        let nodes = Target::Kind {
            kind: kinds::nodes(),
            namespace: None,
        };
        let effects = open(&mut ui, nodes);
        assert_eq!(ui.screen, Screen::Kind(kinds::nodes()));
        assert_eq!(ui.sidebar_cursor, Screen::Kind(kinds::nodes()));
        assert_eq!(ui.focus, Region::Table);
        assert!(effects.contains(&Effect::Send {
            table: TableId::Resources,
            command: Command::OpenKind {
                kind: kinds::nodes()
            },
        }));

        // A kind opens in one namespace.
        let mut ui = overview_ui();
        let effects = open(
            &mut ui,
            Target::Kind {
                kind: kinds::deployments(),
                namespace: Some("checkout".to_string()),
            },
        );
        assert!(effects.contains(&Effect::Send {
            table: TableId::Resources,
            command: Command::SetKindNamespace {
                namespace: kd_api::view::NamespaceFilter::one("checkout")
            },
        }));
        assert_eq!(
            ui.namespace.single(),
            Some("checkout"),
            "the namespace of every list"
        );

        // A failing figure lands on the failing view of its list (its tab and its
        // token show it).
        let mut ui = overview_ui();
        let effects = open(&mut ui, Target::View(Screen::Pods, ListView::Failing));
        assert_eq!(ui.screen, Screen::Pods);
        assert_eq!(ui.pods.view, ListView::Failing);
        assert!(effects.contains(&Effect::Send {
            table: TableId::Pods,
            command: Command::SetView {
                table: TableId::Pods,
                view: ListView::Failing
            },
        }));
        let mut ui = overview_ui();
        open(
            &mut ui,
            Target::View(Screen::ExternalSecrets, ListView::Failing),
        );
        assert_eq!(ui.external_secrets.view, ListView::Failing);

        // The lane of the warnings opens the table of the Events kind (its sidebar entry).
        let mut ui = overview_ui();
        let events = Target::Kind {
            kind: kinds::events(),
            namespace: None,
        };
        let effects = open(&mut ui, events);
        assert_eq!(ui.screen, Screen::Kind(kinds::events()));
        assert!(effects.contains(&Effect::Send {
            table: TableId::Resources,
            command: Command::OpenKind {
                kind: kinds::events()
            },
        }));

        // The lane of the restarts shows the Pods that restarted, by restarts.
        let mut ui = overview_ui();
        let effects = open(&mut ui, Target::PodsByRestarts);
        assert_eq!(ui.screen, Screen::Pods);
        assert_eq!(ui.pods.view, ListView::Restarting);
        assert!(effects.iter().any(|effect| matches!(
            effect,
            Effect::Send {
                command: Command::SetSort { sort, .. },
                ..
            } if sort.column == SortColumn::Restarts
        )));

        // A bar opens the Pods of its namespace, picked for every list.
        let mut ui = overview_ui();
        open(&mut ui, Target::PodsIn("checkout".to_string()));
        assert_eq!(ui.screen, Screen::Pods);
        assert_eq!(ui.namespace.single(), Some("checkout"));

        // The headline opens the Issues screen on its issue.
        let mut ui = overview_ui();
        let issue = IssueId("Pod:checkout/api#crash_loop_back_off".to_string());
        open(&mut ui, Target::Issue(issue.clone(), None));
        assert_eq!(ui.screen, Screen::Issues);
        assert_eq!(ui.issues.selected, Some(issue));
        // Its row comes into view; a plain return to the list keeps its scroll.
        assert!(ui.issues.reveal);
        open(&mut ui, Target::Screen(Screen::Pods));
        open(&mut ui, Target::Screen(Screen::Issues));
        assert!(!ui.issues.reveal);

        // Whatever the screen was left on: its tab, its search and the namespaces would hide it.
        let mut ui = overview_ui();
        ui.issues.tab = crate::issues::IssueTab::Resolved;
        ui.issues.search = "spark".to_string();
        ui.issues.folded.insert(crate::issues::IssueGroup::Critical);
        ui.namespace = NamespaceFilter::one("payments");
        let issue = IssueId("Pod:checkout/api#crash_loop_back_off".to_string());
        let target = Target::Issue(issue.clone(), Some("checkout".to_string()));
        let effects = open(&mut ui, target.clone());
        assert_eq!(ui.issues.tab, crate::issues::IssueTab::Open);
        assert_eq!(ui.issues.search, "");
        assert!(ui.issues.folded.is_empty(), "its row is drawn");
        assert!(ui.namespace.is_all(), "{:?}", ui.namespace);
        assert_eq!(ui.issues.selected, Some(issue));
        // The choice saved for the context stays.
        assert!(
            !effects
                .iter()
                .any(|effect| matches!(effect, Effect::SaveNamespaces(_)))
        );
        // Namespaces that show it stay picked.
        let mut ui = overview_ui();
        ui.namespace = NamespaceFilter::one("checkout");
        open(&mut ui, target);
        assert_eq!(ui.namespace.single(), Some("checkout"));

        // The chain of an ExternalSecret opens the ESO view with the drawer of the failing ExternalSecret
        // on its Why tab, which asks for its chain.
        let mut ui = overview_ui();
        let failing = ObjectKey::namespaced(Kind::ExternalSecret, "checkout", "db-creds");
        let effects = open(&mut ui, Target::Chain(failing.clone()));
        assert_eq!(ui.screen, Screen::ExternalSecrets);
        let detail = ui.detail.as_ref().expect("the drawer");
        assert_eq!((&detail.key, detail.tab), (&failing, DetailTab::Why));
        assert_eq!(ui.chain.start, Some(failing.clone()));
        assert!(effects.contains(&Effect::Send {
            table: TableId::ExternalSecrets,
            command: Command::RequestChain { start: failing },
        }));

        // A warning opens the drawer of its object over its list, its row selected
        // once the list holds it; Escape closes the drawer, ⌘[ comes back.
        let mut ui = overview_ui();
        let pod = ObjectKey::namespaced(Kind::Pod, "checkout", "api-0");
        open(
            &mut ui,
            Target::Detail(pod.clone(), DetailTab::Events, Some(Screen::Pods)),
        );
        assert_eq!(ui.screen, Screen::Pods);
        assert_eq!(
            ui.show_pending.as_ref().map(|pending| &pending.key),
            Some(&pod)
        );
        assert_eq!(
            ui.detail.as_ref().map(|detail| detail.tab),
            Some(DetailTab::Events)
        );
        crate::keys::close_detail(&mut ui);
        assert_eq!(ui.screen, Screen::Pods);
        assert_eq!(ui.focus, Region::Table);
        // A kind without a list: the drawer opens over the page.
        let mut ui = overview_ui();
        open(
            &mut ui,
            Target::Detail(pod.clone(), DetailTab::Overview, None),
        );
        assert_eq!(ui.screen, Screen::Overview);
        assert!(ui.detail.is_some());
    }

    #[test]
    fn cmd_0_shows_the_issues_screen_over_an_open_drawer() {
        use crate::keys::{KeyContext, handle_key};
        let pods = crate::fixture::screen_two_pods();
        let press = |ui: &mut UiState, input: KeyInput| {
            handle_key(
                ui,
                &input,
                &KeyContext {
                    table: &pods,
                    picker: &[],
                    picker_files: &[],
                    chain_focus: &[],
                    chain_objects: &[],
                    chain_shown: false,
                    chain_steps: &[],
                    logs: Default::default(),
                    known_chain: false,
                    exec_block: None,
                    edit_block: None,
                    dialog_open: false,
                    current_context: None,
                    palette: &[],
                    kind_views: &[],
                    issues: None,
                    namespace_token: false,
                    kinds: &Default::default(),
                },
            )
        };
        let pod = pods.rows.first().map(|row| row.key.clone()).unwrap();
        let mut ui = UiState::default();
        crate::keys::request_chain(&mut ui, TableId::Pods, pod.clone());
        crate::keys::open_detail(&mut ui, TableId::Pods, pod.clone(), DetailTab::Overview);
        let outcome = press(&mut ui, KeyInput::command_digit(0));
        assert!(outcome.handled);
        assert_eq!(ui.screen, Screen::Issues);
        assert!(ui.detail.is_none(), "the drawer closes first");
        assert!(!ui.pane_visible());
        assert_eq!(ui.focus, Region::Table);
        assert!(outcome.effects.contains(&Effect::Send {
            table: TableId::Pods,
            command: Command::CloseDetail,
        }));
        // G then O: the page.
        press(&mut ui, KeyInput::char("g"));
        press(&mut ui, KeyInput::char("o"));
        assert_eq!(ui.screen, Screen::Overview);
        // `s` does nothing on the page, `2` picks 24 h.
        assert!(!press(&mut ui, KeyInput::char("s")).handled);
        press(&mut ui, KeyInput::char("1"));
        assert_eq!(ui.overview.range, OverviewRange::Hour);
        // Back on the Pods table, its own chain is there again.
        crate::keys::show_screen(&mut ui, Screen::Pods);
        assert_eq!(ui.chain.start, Some(pod));
    }

    fn series(collecting_since: Option<UnixMillis>, covered_minutes: &[i64]) -> OverviewSeries {
        let start = 1_794_594_660_000 - 24 * 60 * MINUTE;
        OverviewSeries {
            range: OverviewRange::Day,
            bucket_ms: 60 * MINUTE,
            at: start + 24 * 60 * MINUTE - 1,
            buckets: covered_minutes
                .iter()
                .enumerate()
                .map(|(index, minutes)| OverviewBucket {
                    start: start + index as i64 * 60 * MINUTE,
                    covered: minutes * MINUTE,
                    ..OverviewBucket::default()
                })
                .collect(),
            collecting_since,
        }
    }

    #[test]
    fn an_empty_history_says_how_much_is_recorded() {
        let mut covered = vec![0; 24];
        assert_eq!(history(&series(None, &covered)), History::Starting);
        covered[23] = 3;
        let since = 1_794_594_660_000 - 3 * MINUTE;
        assert_eq!(
            history(&series(Some(since), &covered)),
            History::Filling { minutes: 3 }
        );
        let full = series(Some(1_794_594_660_000 - 30 * 24 * 60 * MINUTE), &[60; 24]);
        assert_eq!(history(&full), History::Full);
    }

    #[test]
    fn a_period_knows_whether_the_app_counted() {
        let mut series = series(Some(1_794_594_660_000 - 10 * 60 * MINUTE), &[0; 24]);
        let start = |series: &OverviewSeries, index: usize| series.buckets[index].start;
        series.buckets[20].pods = Some(Default::default());
        for (index, past) in [
            (3, Past::Before),
            (20, Past::Counted),
            (21, Past::Closed),
            // The one under way has the counts of this second.
            (23, Past::Counted),
        ] {
            let found = moment(&series, start(&series, index)).expect("a period of the series");
            assert_eq!((found.index, found.past), (index, past));
        }
        let last = moment(&series, start(&series, 23)).expect("the last one");
        assert_eq!(last.end, series.at);
        assert_eq!(moment(&series, 12), None);
    }

    #[test]
    fn still_failing_at_counts_the_pods_that_had_started() {
        // One Pod on the first Node fails since 1 794 643 920 s.
        let since = 1_794_643_920_000;
        let mut snapshot = crate::fixture::fleet::calm(6);
        snapshot.unwell = Arc::new([kd_api::fleet::Unwell {
            since: Some(since),
            trouble: PodTrouble::CrashLoop,
            namespace: 1,
            seat: Some(0),
        }]);
        let ask = |end, trouble, namespace: Option<&str>| {
            let mark = Mark {
                trouble,
                namespace: namespace.map(Into::into),
                ..Mark::default()
            };
            Tally::of(&snapshot, &Question::of(&snapshot, &mark, end))
        };
        assert_eq!(ask(Some(since), None, None).seat(0), 1);
        assert_eq!(ask(Some(since - 1_000), None, None).seat(0), 0);
        let now = ask(None, Some(PodTrouble::CrashLoop), None);
        assert_eq!((now.seat(0), now.namespaces[1][0]), (1, 1));
        assert_eq!(now.zones.iter().sum::<u32>(), 1);
        assert_eq!(ask(None, Some(PodTrouble::ImagePull), None).seat(0), 0);
        let other = snapshot.namespaces[0].name.clone();
        assert_eq!(ask(None, None, Some(&other)).seat(0), 0);
    }

    #[test]
    fn nothing_marked_gives_the_counts_of_the_snapshot() {
        let snapshot = crate::fixture::fleet::snapshot(40);
        let tally = Tally::of(&snapshot, &Question::of(&snapshot, &Mark::default(), None));
        let failing: u32 = snapshot.zones.iter().map(|zone| zone.failing).sum();
        assert_eq!(tally.zones.iter().sum::<u32>(), failing);
        assert_eq!(tally.seats.iter().sum::<u32>(), failing);
        // The same Pods, counted one by one, give the same numbers.
        let all = Question {
            end: Some(crate::fixture::NOW),
            ..Question::default()
        };
        let again = Tally::of(&snapshot, &all);
        assert_eq!(again.zones, tally.zones);
        assert_eq!(again.seats, tally.seats);
        assert_eq!(again.namespaces, tally.namespaces);
    }
}
