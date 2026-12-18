//! The "Vue d'ensemble" dashboard (first drawn for Aurore, `docs/design/aurore/`, now
//! flat on the main panel of Triage): what
//! the UI owns about it, its keyboard, what a click on each card opens, and the plain
//! computations behind its cards (health line, history coverage, storage squares,
//! relative times). Pure: tested without a webview. The drawing is
//! [`crate::ui::overview`].
//!
//! # Data
//!
//! The summary and the series come from the host (`Event::OverviewUpdated`,
//! `Event::OverviewSeriesUpdated`), folded into [`crate::source::HostData`]. The UI
//! subscribes once per context generation and range ([`subscription_due`]); the
//! subscription lasts the whole session, so the dashboard is up to date whenever it is
//! shown.
//!
//! # Keyboard (the dashboard is the content region, Cmd+2)
//!
//! - `1`, `2`, `3`: the range (1 h, 24 h, 7 j);
//! - j/k and the arrows: the card cursor, through the tiles then the cards
//!   ([`Card::ORDER`]); Home and End go to the first and last card;
//! - h/l: the mark of the card under the cursor (a bar, a row, a square) shows its
//!   tooltip, as a hover would;
//! - Enter: opens what the card opens ([`card_target`]);
//! - Escape: closes a detail drawer that lies over the dashboard, else the mark;
//! - G then O shows the dashboard from anywhere ([`crate::keys`]; Cmd+0 shows the Issues
//!   screen).

use kd_api::detail::DetailTab;
use kd_api::overview::{
    OverviewBucket, OverviewRange, OverviewSeries, OverviewSummary, PvcCounts, Reading,
};
use kd_api::resources::ResourceId;
use kd_api::time::DurationMillis;
use kd_api::view::ListView;
use kd_api::view::{SortColumn, SortDirection, SortSpec, TableId};
use kd_api::{Command, ObjectKey, UnixMillis};

use crate::keys::{Effect, KeyInput, KeyName, KeyOutcome, focus_region};
use crate::state::{Region, Screen, UiState};

/// One minute, in milliseconds.
const MINUTE: i64 = 60_000;
/// One hour, in milliseconds.
const HOUR: i64 = 60 * MINUTE;
/// One day, in milliseconds.
const DAY: i64 = 24 * HOUR;

/// The squares of the storage card: two lines of 19, as in the mockup.
pub const STORAGE_SQUARES: usize = 38;
/// The squares per line of the storage card.
pub const STORAGE_COLUMNS: usize = 19;

/// What the UI owns about the dashboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OverviewUi {
    /// The history the charts show (24 h by default).
    pub range: OverviewRange,
    /// The card with the keyboard cursor, `None` before the first move.
    pub cursor: Option<Card>,
    /// The mark of the cursor card drawn hovered (h/l), with its tooltip.
    pub mark: Option<usize>,
}

/// The tiles and cards of the dashboard, in keyboard order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Card {
    /// "Pods en échec".
    FailingPods,
    /// "Redémarrages par heure".
    Restarts,
    /// "Nœuds prêts".
    ReadyNodes,
    /// "ExternalSecrets en échec".
    FailingExternalSecrets,
    /// Workloads: Pods out of Running by status.
    Workloads,
    /// Cluster: the nodes ring.
    Cluster,
    /// Deployments: unavailable replicas by namespace.
    Deployments,
    /// External Secrets: syncs per period.
    ExternalSecrets,
    /// Réseau: Services, Ingresses, Endpoints.
    Network,
    /// Stockage: PersistentVolumeClaims.
    Storage,
    /// Événements récents: the latest Warning Events.
    Events,
}

impl Card {
    /// Every card, in keyboard (and reading) order.
    pub const ORDER: [Card; 11] = [
        Card::FailingPods,
        Card::Restarts,
        Card::ReadyNodes,
        Card::FailingExternalSecrets,
        Card::Workloads,
        Card::Cluster,
        Card::Deployments,
        Card::ExternalSecrets,
        Card::Network,
        Card::Storage,
        Card::Events,
    ];

    /// Its position in [`Card::ORDER`].
    pub fn index(self) -> usize {
        Card::ORDER
            .iter()
            .position(|card| *card == self)
            .unwrap_or(0)
    }

    /// How many marks h/l move through on this card at most, for `range` (a bar per
    /// bucket, a row per namespace or warning, a square); the drawing ignores a mark
    /// past its data.
    pub fn mark_count(self, range: OverviewRange) -> usize {
        match self {
            Card::Workloads | Card::ExternalSecrets => range.bucket_count(),
            Card::Deployments => kd_api::overview::OVERVIEW_TOP_NAMESPACES,
            Card::Events => kd_api::overview::OVERVIEW_MAX_WARNINGS,
            Card::Storage => STORAGE_SQUARES,
            Card::Cluster | Card::Network => 1,
            Card::FailingPods
            | Card::Restarts
            | Card::ReadyNodes
            | Card::FailingExternalSecrets => 0,
        }
    }
}

/// The kinds the cards open in the generic browser.
pub mod kinds {
    use kd_api::resources::ResourceId;

    /// Nodes.
    pub fn nodes() -> ResourceId {
        ResourceId::of("", "nodes")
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

/// What a click (or Enter) on a card opens.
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
        /// The namespace to pick for every list (a namespace row of a card); `None`
        /// keeps the namespace picked.
        namespace: Option<String>,
    },
    /// The ESO view with the drawer of this ExternalSecret on its Why tab ("Pourquoi ?").
    Chain(ObjectKey),
    /// The drawer of an object on a tab, over its list (`None`: a kind without a list,
    /// over the screen shown; [`crate::palette::list_screen`]).
    Detail(ObjectKey, DetailTab, Option<Screen>),
}

/// What a card opens.
pub fn card_target(card: Card) -> Target {
    match card {
        Card::FailingPods => Target::View(Screen::Pods, ListView::Failing),
        Card::Workloads => Target::Screen(Screen::Pods),
        Card::Events => Target::Kind {
            kind: kinds::events(),
            namespace: None,
        },
        Card::Restarts => Target::PodsByRestarts,
        Card::ReadyNodes | Card::Cluster => Target::Kind {
            kind: kinds::nodes(),
            namespace: None,
        },
        Card::FailingExternalSecrets => Target::View(Screen::ExternalSecrets, ListView::Failing),
        Card::ExternalSecrets => Target::Screen(Screen::ExternalSecrets),
        Card::Deployments => Target::Kind {
            kind: kinds::deployments(),
            namespace: None,
        },
        Card::Network => Target::Kind {
            kind: kinds::services(),
            namespace: None,
        },
        Card::Storage => Target::Kind {
            kind: kinds::persistent_volume_claims(),
            namespace: None,
        },
    }
}

/// Opens `target` from the dashboard: the screen shows with the focus on its table,
/// a kind opens in the generic browser (in a namespace), "Pourquoi ?" opens the drawer
/// of the ExternalSecret on its Why tab over the ESO view, an object opens in the
/// drawer over its own list (⌘[ comes back to the dashboard).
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
                    kd_api::view::NamespaceFilter::one(namespace),
                ));
            }
            effects
        }
        Target::Chain(key) => {
            let mut effects = show(ui, Screen::ExternalSecrets);
            effects.extend(crate::drawer::open_object(
                ui,
                Some(Screen::ExternalSecrets),
                key,
                DetailTab::Why,
            ));
            effects
        }
        Target::Detail(key, tab, list) => crate::drawer::open_object(ui, list, key, tab),
    }
}

/// Keys while the dashboard has the focus (see the module documentation).
pub fn overview_key(ui: &mut UiState, input: &KeyInput) -> KeyOutcome {
    // The digit keys by physical key too: AZERTY gives `&`, `é`, `"` without Shift.
    let digit = match &input.key {
        _ if input.command || input.alt => None,
        KeyName::Char(text) if text == "1" => Some(1),
        KeyName::Char(text) if text == "2" => Some(2),
        KeyName::Char(text) if text == "3" => Some(3),
        _ => input.digit,
    };
    let range = match digit {
        Some(1) => Some(OverviewRange::Hour),
        Some(2) => Some(OverviewRange::Day),
        Some(3) => Some(OverviewRange::Week),
        _ => None,
    };
    if let Some(range) = range {
        set_range(ui, range);
        return KeyOutcome::handled(Vec::new());
    }
    let order = Card::ORDER;
    let current = ui.overview.cursor.map(Card::index);
    let last = order.len() - 1;
    let is = |name: KeyName| input.key == name;
    let target = if input.key == KeyName::Char("j".to_string())
        || is(KeyName::ArrowDown)
        || is(KeyName::ArrowRight)
    {
        Some(current.map_or(0, |index| (index + 1).min(last)))
    } else if input.key == KeyName::Char("k".to_string())
        || is(KeyName::ArrowUp)
        || is(KeyName::ArrowLeft)
    {
        Some(current.map_or(0, |index| index.saturating_sub(1)))
    } else if is(KeyName::Home) {
        Some(0)
    } else if is(KeyName::End) {
        Some(last)
    } else {
        None
    };
    if let Some(index) = target {
        let card = order[index];
        if ui.overview.cursor != Some(card) {
            ui.overview.cursor = Some(card);
            ui.overview.mark = None;
        }
        return KeyOutcome::handled(Vec::new());
    }
    let step = match &input.key {
        KeyName::Char(text) if text == "l" => Some(true),
        KeyName::Char(text) if text == "h" => Some(false),
        _ => None,
    };
    if let (Some(forward), Some(card)) = (step, ui.overview.cursor) {
        let count = card.mark_count(ui.overview.range);
        if count == 0 {
            return KeyOutcome::handled(Vec::new());
        }
        ui.overview.mark = Some(match (ui.overview.mark, forward) {
            (None, true) => 0,
            (None, false) => count - 1,
            (Some(mark), true) => (mark + 1).min(count - 1),
            (Some(mark), false) => mark.saturating_sub(1),
        });
        return KeyOutcome::handled(Vec::new());
    }
    if is(KeyName::Enter) {
        return match ui.overview.cursor {
            Some(card) => KeyOutcome::handled(open(ui, card_target(card))),
            None => KeyOutcome::ignored(),
        };
    }
    // A drawer opened over the dashboard closes first, as on the lists.
    if is(KeyName::Escape) && ui.detail.is_some() {
        return KeyOutcome::handled(crate::keys::close_detail(ui));
    }
    if is(KeyName::Escape) && ui.overview.mark.is_some() {
        ui.overview.mark = None;
        return KeyOutcome::handled(Vec::new());
    }
    KeyOutcome::ignored()
}

/// Picks the range of the charts (a click on the switch, or `1` `2` `3`); the marks
/// pinned on the old buckets go away. The subscription follows
/// ([`subscription_due`]).
pub fn set_range(ui: &mut UiState, range: OverviewRange) {
    if ui.overview.range != range {
        ui.overview.range = range;
        ui.overview.mark = None;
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

// ---------------------------------------------------------------- health line

/// How a tile reads: fine, to watch (amber), critical (red).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// Nothing to say.
    Ok,
    /// To watch: more restarts than a day ago, nodes unavailable.
    Watch,
    /// Critical: failing Pods or ExternalSecrets, no ready node.
    Critical,
}

/// The severity of each KPI tile, in [`Card::ORDER`] order (the four tiles).
pub fn tile_severities(summary: &OverviewSummary) -> [Severity; 4] {
    let pods = &summary.pods;
    let failing = if pods.counts.failing() > 0 {
        Severity::Critical
    } else {
        Severity::Ok
    };
    // More restarts than during the same hour yesterday (any restart without history).
    let reference = pods.restarts_day_ago.unwrap_or(0);
    let restarts = if pods.restarts_last_hour > reference {
        Severity::Watch
    } else {
        Severity::Ok
    };
    let nodes = match summary.kinds.nodes.value() {
        Some(nodes) if nodes.total() > 0 && nodes.ready == 0 => Severity::Critical,
        Some(nodes) if nodes.not_ready + nodes.scheduling_disabled > 0 => Severity::Watch,
        _ => Severity::Ok,
    };
    let external_secrets = if summary.external_secrets.segments.failing > 0 {
        Severity::Critical
    } else {
        Severity::Ok
    };
    [failing, restarts, nodes, external_secrets]
}

/// The alerts of the health line: (critical, to watch).
pub fn alerts(summary: &OverviewSummary) -> (u32, u32) {
    tile_severities(summary).into_iter().fold(
        (0, 0),
        |(critical, watch), severity| match severity {
            Severity::Critical => (critical + 1, watch),
            Severity::Watch => (critical, watch + 1),
            Severity::Ok => (critical, watch),
        },
    )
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

/// Whether a bucket holds no sample (the app was closed, or before the history).
pub fn empty_bucket(bucket: &OverviewBucket) -> bool {
    bucket.covered <= 0
}

/// The local hour and minute of a "HH:MM" label (the catalog formats times in its time
/// zone), `None` for another text.
pub fn hour_minute(label: &str) -> Option<(u32, u32)> {
    let (hour, minute) = label.split_once(':')?;
    Some((hour.parse().ok()?, minute.parse().ok()?))
}

/// Whether the bucket whose start reads `time` ("HH:MM", local) and starts at `start`
/// gets a label under the x axis: every 15 minutes over 1 h, every 6 hours over 24 h,
/// each UTC midnight over 7 days (the 6 h buckets are UTC-aligned).
pub fn labelled(range: OverviewRange, start: UnixMillis, time: &str) -> bool {
    match range {
        OverviewRange::Hour => hour_minute(time).is_some_and(|(_, minute)| minute % 15 == 0),
        OverviewRange::Day => {
            hour_minute(time).is_some_and(|(hour, minute)| minute == 0 && hour % 6 == 0)
        }
        OverviewRange::Week => start.rem_euclid(DAY) == 0,
    }
}

// ---------------------------------------------------------------- readings

/// A reading older than this shows its time ("relevé à 18:31").
pub const OLD_READING_MS: i64 = 5 * MINUTE;

/// The time of a reading to show next to its numbers: a failed or refused reading
/// that kept no value has none; an old one (offline start, slow probe) has its `at`.
pub fn reading_age<T>(reading: &Reading<T>, now: UnixMillis) -> Option<UnixMillis> {
    match reading {
        Reading::Ready { at, .. } if now - at > OLD_READING_MS => Some(*at),
        _ => None,
    }
}

// ---------------------------------------------------------------- storage squares

/// One square of the storage card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StorageSquare {
    /// Bound claims (one, or several per square on a large cluster).
    Bound,
    /// A pending claim, with its key when the summary names it.
    Pending(Option<ObjectKey>),
    /// A lost (or other phase) claim.
    Other,
}

/// The squares of the storage card: one per claim up to [`STORAGE_SQUARES`], else
/// each square stands for the same share of claims (returned as the second value);
/// a phase with claims always keeps at least one square. Bound first, then the others,
/// then the pending ones (as in the mockup).
pub fn storage_squares(claims: &PvcCounts) -> (Vec<StorageSquare>, u32) {
    let total = claims.total();
    if total == 0 {
        return (Vec::new(), 1);
    }
    let squares = u32::try_from(STORAGE_SQUARES).unwrap_or(u32::MAX);
    let per_square = total.div_ceil(squares).max(1);
    let share = |count: u32| -> usize {
        if count == 0 {
            0
        } else {
            usize::try_from(count.div_ceil(per_square)).unwrap_or(STORAGE_SQUARES)
        }
    };
    let pending = share(claims.pending);
    let other = share(claims.other);
    let bound = share(claims.bound).min(STORAGE_SQUARES.saturating_sub(pending + other));
    let mut list = vec![StorageSquare::Bound; bound];
    list.extend(std::iter::repeat_n(StorageSquare::Other, other));
    list.extend((0..pending).map(|index| {
        let key = (per_square == 1)
            .then(|| claims.pending_claims.get(index).cloned())
            .flatten();
        StorageSquare::Pending(key)
    }));
    list.truncate(STORAGE_SQUARES);
    (list, per_square)
}

// ---------------------------------------------------------------- times

/// A relative time as a catalog key and its count: "à l'instant", "il y a 3 min",
/// "il y a 2 h", "il y a 4 j".
pub fn ago(at: UnixMillis, now: UnixMillis) -> (&'static str, i64) {
    use kd_catalog::overview::keys;
    let elapsed = (now - at).max(0);
    if elapsed < MINUTE {
        (keys::AGO_NOW, 0)
    } else if elapsed < HOUR {
        (keys::AGO_MINUTES, elapsed / MINUTE)
    } else if elapsed < DAY {
        (keys::AGO_HOURS, elapsed / HOUR)
    } else {
        (keys::AGO_DAYS, elapsed / DAY)
    }
}

/// The window of the warnings listed, from the age of the oldest one: "dernières 10
/// minutes" (5-minute steps up to an hour), "dernières 3 heures", "derniers 2 jours".
pub fn warnings_window(oldest: UnixMillis, now: UnixMillis) -> (&'static str, i64) {
    use kd_catalog::overview::keys;
    let elapsed = (now - oldest).max(0);
    if elapsed <= HOUR {
        let minutes = (elapsed + MINUTE - 1) / MINUTE;
        let rounded = ((minutes + 4) / 5 * 5).max(5);
        (keys::WINDOW_MINUTES, rounded)
    } else if elapsed <= DAY {
        (keys::WINDOW_HOURS, ((elapsed + HOUR - 1) / HOUR).max(2))
    } else {
        (keys::WINDOW_DAYS, ((elapsed + DAY - 1) / DAY).max(2))
    }
}

/// The share of `part` in `total`, in percent (0 when `total` is 0), for
/// `Catalog::percent` and `Catalog::percent_number`, which round it ("98,5", never
/// "100" below 100 %) and write it in the locale.
pub fn percent_of(part: u64, total: u64) -> f64 {
    if total == 0 {
        return 0.0;
    }
    part as f64 * 100.0 / total as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use kd_api::Kind;
    use kd_api::overview::{PodCounts, PodsOverview};

    fn press(ui: &mut UiState, text: &str) -> KeyOutcome {
        overview_key(ui, &KeyInput::char(text))
    }

    fn overview_ui() -> UiState {
        let mut ui = UiState::default();
        ui.show_screen(Screen::Overview);
        ui
    }

    #[test]
    fn the_range_switches_with_1_2_3_and_forgets_the_pinned_mark() {
        let mut ui = overview_ui();
        assert_eq!(ui.overview.range, OverviewRange::Day, "24 h by default");
        ui.overview.cursor = Some(Card::Workloads);
        ui.overview.mark = Some(5);
        assert!(press(&mut ui, "1").handled);
        assert_eq!(ui.overview.range, OverviewRange::Hour);
        assert_eq!(ui.overview.mark, None);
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
    fn the_cursor_walks_the_cards_and_the_marks() {
        let mut ui = overview_ui();
        press(&mut ui, "j");
        assert_eq!(ui.overview.cursor, Some(Card::FailingPods));
        overview_key(&mut ui, &KeyInput::plain(KeyName::End));
        assert_eq!(ui.overview.cursor, Some(Card::Events));
        press(&mut ui, "j");
        assert_eq!(ui.overview.cursor, Some(Card::Events), "stops at the end");
        for _ in 0..4 {
            press(&mut ui, "k");
        }
        assert_eq!(ui.overview.cursor, Some(Card::Deployments));
        press(&mut ui, "l");
        press(&mut ui, "l");
        assert_eq!(ui.overview.mark, Some(1));
        for _ in 0..10 {
            press(&mut ui, "l");
        }
        assert_eq!(ui.overview.mark, Some(4), "five namespaces at most");
        overview_key(&mut ui, &KeyInput::plain(KeyName::ArrowLeft));
        assert_eq!(ui.overview.cursor, Some(Card::Cluster));
        assert_eq!(ui.overview.mark, None, "a new card starts without a mark");
    }

    #[test]
    fn a_card_opens_its_section() {
        // Enter on the Deployments card opens the generic table of Deployments.
        let mut ui = overview_ui();
        ui.overview.cursor = Some(Card::Deployments);
        let outcome = overview_key(&mut ui, &KeyInput::plain(KeyName::Enter));
        assert_eq!(ui.screen, Screen::Kind(kinds::deployments()));
        assert_eq!(ui.sidebar_cursor, Screen::Kind(kinds::deployments()));
        assert_eq!(ui.focus, Region::Table);
        assert!(outcome.effects.contains(&Effect::Send {
            table: TableId::Resources,
            command: Command::OpenKind {
                kind: kinds::deployments()
            },
        }));

        // A namespace row opens the table in that namespace.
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
        let effects = open(&mut ui, card_target(Card::FailingPods));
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
        open(&mut ui, card_target(Card::FailingExternalSecrets));
        assert_eq!(ui.external_secrets.view, ListView::Failing);

        // The recent events open the table of the Events kind (its sidebar entry).
        let mut ui = overview_ui();
        let effects = open(&mut ui, card_target(Card::Events));
        assert_eq!(ui.screen, Screen::Kind(kinds::events()));
        assert!(effects.contains(&Effect::Send {
            table: TableId::Resources,
            command: Command::OpenKind {
                kind: kinds::events()
            },
        }));

        // The restarts tile shows the Pods that restarted, by restarts.
        let mut ui = overview_ui();
        let effects = open(&mut ui, card_target(Card::Restarts));
        assert_eq!(ui.screen, Screen::Pods);
        assert_eq!(ui.pods.view, ListView::Restarting);
        assert!(effects.iter().any(|effect| matches!(
            effect,
            Effect::Send {
                command: Command::SetSort { sort, .. },
                ..
            } if sort.column == SortColumn::Restarts
        )));

        // "Pourquoi ?" opens the ESO view with the drawer of the failing ExternalSecret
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
        // A kind without a list: the drawer opens over the dashboard.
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
        // G then O: the dashboard.
        press(&mut ui, KeyInput::char("g"));
        press(&mut ui, KeyInput::char("o"));
        assert_eq!(ui.screen, Screen::Overview);
        // `s` does nothing on the dashboard, `2` picks 24 h.
        assert!(!press(&mut ui, KeyInput::char("s")).handled);
        press(&mut ui, KeyInput::char("1"));
        assert_eq!(ui.overview.range, OverviewRange::Hour);
        // Back on the Pods table, its own chain is there again.
        crate::keys::show_screen(&mut ui, Screen::Pods);
        assert_eq!(ui.chain.start, Some(pod));
    }

    fn series(collecting_since: Option<UnixMillis>, covered_minutes: &[i64]) -> OverviewSeries {
        let start = 1_794_594_660_000 - 24 * HOUR;
        OverviewSeries {
            range: OverviewRange::Day,
            bucket_ms: HOUR,
            at: start + 24 * HOUR - 1,
            buckets: covered_minutes
                .iter()
                .enumerate()
                .map(|(index, minutes)| OverviewBucket {
                    start: start + index as i64 * HOUR,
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
        let full = series(Some(1_794_594_660_000 - 30 * DAY), &[60; 24]);
        assert_eq!(history(&full), History::Full);
    }

    #[test]
    fn the_health_line_counts_the_tiles_in_trouble() {
        let mut summary =
            crate::fixture::overview::fixture(crate::fixture::NOW, OverviewRange::Day).0;
        assert_eq!(
            alerts(&summary),
            (2, 2),
            "the mockup: 2 critical, 2 to watch"
        );
        summary.pods = PodsOverview {
            counts: PodCounts {
                running: 10,
                ..PodCounts::default()
            },
            restarts_last_hour: 3,
            restarts_day_ago: Some(5),
            ..summary.pods
        };
        summary.external_secrets.segments.failing = 0;
        assert_eq!(alerts(&summary), (0, 1), "only the nodes are left");
    }

    #[test]
    fn storage_squares_keep_every_phase_visible() {
        let claims = PvcCounts {
            bound: 36,
            pending: 2,
            other: 0,
            pending_claims: vec![ObjectKey::namespaced(
                Kind::Resource(kinds::persistent_volume_claims()),
                "data",
                "pg-0",
            )],
        };
        let (squares, per_square) = storage_squares(&claims);
        assert_eq!(per_square, 1);
        assert_eq!(squares.len(), 38);
        assert_eq!(
            squares[36],
            StorageSquare::Pending(claims.pending_claims.first().cloned())
        );
        assert_eq!(squares[37], StorageSquare::Pending(None));
        let large = PvcCounts {
            bound: 4_000,
            pending: 1,
            other: 0,
            pending_claims: Vec::new(),
        };
        let (squares, per_square) = storage_squares(&large);
        assert_eq!(per_square, 106);
        assert_eq!(squares.len(), 38);
        assert_eq!(squares.last(), Some(&StorageSquare::Pending(None)));
    }

    #[test]
    fn times_and_shares_read_as_the_mockup() {
        let now = 1_794_594_660_000;
        assert_eq!(ago(now - 70_000, now).1, 1);
        assert_eq!(warnings_window(now - 7 * MINUTE, now).1, 10);
        let catalog = kd_catalog::Catalog::french_utc();
        let percent = |part, total| catalog.percent_number(percent_of(part, total));
        assert_eq!(percent(49_268, 50_000), "98,5");
        assert_eq!(percent(224, 231), "97");
        assert_eq!(percent(499, 500), "99,8");
        assert_eq!(percent(49_999, 50_000), "99,9");
        assert_eq!(percent(0, 0), "0");
        assert!(labelled(OverviewRange::Day, 0, "18:00"));
        assert!(!labelled(OverviewRange::Day, 0, "17:00"));
        assert!(labelled(OverviewRange::Hour, 0, "09:45"));
    }
}
