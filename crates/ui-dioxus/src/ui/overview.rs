//! The "Vue d'ensemble" dashboard: the health line (with the freshness of the summary
//! when it is not live), four KPI tiles with sparklines, then the cards: Workloads (stacked area), Cluster (ring), Deployments (bars by
//! namespace), External Secrets (bars per period, failure window, "Pourquoi ?"),
//! Réseau, Stockage (squares) and Événements récents.
//!
//! The title and the range switch (1 h, 24 h, 7 j) are in the main bar
//! ([`super::mainbar`]). The cards are flat on the main panel (Triage).
//!
//! Everything is drawn from the summary and the series of the host
//! ([`crate::source::HostData::overview_summary`],
//! [`crate::source::HostData::overview_series`]) with the chart kit
//! ([`super::charts`]): no script, CSS hover only. Every card is clickable and opens
//! its section ([`crate::overview::card_target`]); the keyboard cursor
//! ([`crate::overview`]) gives a card the hover look and pins one of its marks.
//!
//! Sizes: the grid follows the mockup (12 columns, two rows of 264 px) from a 1 340 px
//! window; narrower, it has three rows. The chart widths are computed from the window
//! width ([`Layout`]), since the charts are drawn in Rust.

use std::cell::Cell;
use std::rc::Rc;

use dioxus::prelude::*;
use kd_api::detail::DetailTab;
use kd_api::overview::{
    DeploymentCounts, EndpointCounts, NodeCounts, OverviewBucket, OverviewRange, OverviewSeries,
    OverviewSummary, OverviewWarning, PvcCounts, Reading, ServiceCounts,
};
use kd_api::resources::KindCategory;
use kd_api::{Freshness, Kind, ObjectKey, UnixMillis};
use kd_catalog::keys as ui_keys;
use kd_catalog::kinds::keys as kind_keys;
use kd_catalog::overview::keys;

use super::charts::{
    self, AreaSeries, Bar, BarChart, HBar, LegendItem, Part, Pick, Ring, Square, StackedArea, Tip,
    TipRow, Tone,
};
use super::{View, icons};
use crate::overview::{
    Card, History, STORAGE_COLUMNS, Severity, StorageSquare, Target, card_target, empty_bucket,
    history, labelled, open, reading_age, set_range, storage_squares, tile_severities,
};
use crate::state::Region;
use crate::text::display_safe;

/// One minute, in milliseconds.
const MINUTE: i64 = 60_000;
/// One day, in milliseconds.
const DAY: i64 = 24 * 60 * MINUTE;

/// The mockup layout (two rows of cards) from this content width; narrower, three.
const WIDE_CONTENT: f64 = 1_060.0;
/// Columns of the card grid.
const GRID_COLUMNS: f64 = 12.0;
/// Gap between cards and tiles.
const GAP: f64 = 16.0;
/// Inner padding of a card.
const CARD_PADDING: f64 = 18.0;
/// A tile narrower than this has no sparkline (it would cover the caption).
const SPARK_MIN_TILE: f64 = 230.0;
/// The warnings listed (what a 264 px card holds).
const WARNINGS_SHOWN: usize = 3;

/// The widths the charts are drawn at, from the window width.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layout {
    /// Two rows of cards as in the mockup.
    pub wide: bool,
    /// Width of the Workloads chart.
    pub workloads: f64,
    /// Width of the External Secrets chart.
    pub syncs: f64,
    /// Width of a KPI tile.
    pub tile: f64,
}

impl Layout {
    /// The layout of a window `width` pixels wide (the main panel without its
    /// padding).
    pub fn of(width: f64) -> Layout {
        let content = (f64::from(kd_tokens::layout::main_panel_width(width as f32))
            - 2.0 * f64::from(kd_tokens::layout::CONTENT_PADDING))
        .max(600.0);
        let column = (content - (GRID_COLUMNS - 1.0) * GAP) / GRID_COLUMNS;
        let span = |columns: f64| columns * column + (columns - 1.0) * GAP - 2.0 * CARD_PADDING;
        let wide = content >= WIDE_CONTENT;
        Layout {
            wide,
            workloads: span(if wide { 6.0 } else { 7.0 }).floor(),
            syncs: span(if wide { 4.0 } else { 7.0 }).floor(),
            tile: (content - 3.0 * GAP) / 4.0,
        }
    }
}

/// The dashboard.
pub fn overview_screen(view: &View) -> Element {
    let summary = view.data.overview_summary.as_deref();
    let series = view.data.overview_series.as_deref();
    let layout = Layout::of(view.ui.window.width);
    let grid_class = if layout.wide {
        "ov-grid wide"
    } else {
        "ov-grid compact"
    };
    let mut handle = view.handles.table;
    // A screen change asked for the focus before the dashboard was mounted.
    let focus_on_mount = view.ui.focus == Region::Table && !view.ui.picker.open;
    let focus_view = view.clone();
    rsx! {
        main {
            class: "center ov",
            tabindex: "-1",
            onmounted: move |event| {
                let element = event.data();
                handle.set(Some(element.clone()));
                if focus_on_mount {
                    spawn(async move {
                        let _ = element.set_focus(true).await;
                    });
                }
            },
            onfocus: move |_| {
                focus_view
                    .update(|ui| {
                        if ui.focus != Region::Table {
                            ui.focus = Region::Table;
                        }
                        Vec::new()
                    })
            },
            {health(view, summary)}
            {tiles(view, summary, series, &layout)}
            div { class: grid_class,
                {workloads_card(view, summary, series, &layout)}
                {cluster_card(view, summary)}
                {deployments_card(view, summary)}
                {syncs_card(view, summary, series, &layout)}
                div { class: "ov-stack",
                    {network_card(view, summary)}
                    {storage_card(view, summary)}
                }
                {events_card(view, summary)}
            }
        }
    }
}

// ---------------------------------------------------------------- head

/// The freshness of the summary when it is not live ("état du 13/11 18:31",
/// "possiblement périmé (09:09)"), at the end of the health line; nothing while it is
/// live (the main bar says so).
fn freshness(view: &View, summary: &OverviewSummary) -> Element {
    let catalog = view.catalog();
    let (class, badge) = match &summary.pods.freshness {
        Freshness::Live => return rsx! {},
        stale @ Freshness::PossiblyStale { .. } => (
            "ov-live stale",
            catalog.freshness_badge(stale, view.frame.now),
        ),
        other => (
            "ov-live cache",
            catalog.freshness_badge(other, view.frame.now),
        ),
    };
    rsx! {
        span { class: class, "{badge}" }
    }
}

/// The range switch "1 h · 24 h · 7 j" (a click, or `1` `2` `3`), in the main bar.
pub(super) fn range_switch(view: &View) -> Element {
    let catalog = view.catalog();
    let label = catalog.text(keys::RANGE_LABEL);
    let hint = catalog.text(keys::RANGE_HINT);
    let buttons: Vec<Element> = OverviewRange::ALL
        .into_iter()
        .map(|range| {
            let text = catalog.text(kd_api::catalog::overview_range_key(range));
            let on = view.ui.overview.range == range;
            let click_view = view.clone();
            rsx! {
                button {
                    key: "{text}",
                    class: if on { "on" } else { "" },
                    r#type: "button",
                    role: "tab",
                    "aria-selected": if on { "true" } else { "false" },
                    onclick: move |_| click_view.update(|ui| {
                        set_range(ui, range);
                        Vec::new()
                    }),
                    "{text}"
                }
            }
        })
        .collect();
    rsx! {
        div { class: "ov-seg", role: "tablist", "aria-label": "{label}", title: "{hint}",
            {buttons.into_iter()}
        }
    }
}

/// "Santé du cluster : 4 alertes · 2 critiques, 2 à surveiller".
fn health(view: &View, summary: Option<&OverviewSummary>) -> Element {
    let catalog = view.catalog();
    let Some(summary) = summary else {
        let text = catalog.text(keys::HEALTH_WAITING);
        return rsx! {
            div { class: "ov-health", "{text}" }
        };
    };
    let (critical, watch) = crate::overview::alerts(summary);
    let total = critical + watch;
    if total == 0 {
        let text = catalog.text(keys::HEALTH_OK);
        return rsx! {
            div { class: "ov-health ok",
                "{text}"
                {freshness(view, summary)}
            }
        };
    }
    let text = catalog.text_count(keys::HEALTH, u64::from(total), &[]);
    let critical = catalog.text_count(keys::HEALTH_CRITICAL, u64::from(critical), &[]);
    let watch = catalog.text_count(keys::HEALTH_WATCH, u64::from(watch), &[]);
    let detail = catalog.text_with(
        keys::HEALTH_DETAIL,
        &[("critical", &critical), ("watch", &watch)],
    );
    rsx! {
        div { class: "ov-health",
            "{text}"
            span { class: "hs", "{detail}" }
            {freshness(view, summary)}
        }
    }
}

// ---------------------------------------------------------------- tiles

/// One KPI tile.
struct Tile {
    card: Card,
    label: String,
    value: String,
    of: Option<String>,
    detail: Option<String>,
    severity: Severity,
    spark: Vec<f64>,
}

/// The four KPI tiles.
fn tiles(
    view: &View,
    summary: Option<&OverviewSummary>,
    series: Option<&OverviewSeries>,
    layout: &Layout,
) -> Element {
    let list = match summary {
        Some(summary) => tile_values(view, summary, series),
        None => tile_placeholders(view),
    };
    let with_spark = layout.tile >= SPARK_MIN_TILE;
    let items: Vec<Element> = list
        .into_iter()
        .map(|tile| {
            let mut class = card_class(view, "kpi ov-tile", tile.card);
            class.push_str(match tile.severity {
                Severity::Critical => " crit",
                Severity::Watch => " watch",
                Severity::Ok => "",
            });
            let id = format!("ov-spark-{}", tile.card.index());
            // Flat: a bad series in its status color, the others neutral.
            let tone = match tile.severity {
                Severity::Critical => Tone::Critical,
                Severity::Watch => Tone::Warning,
                Severity::Ok => Tone::Neutral,
            };
            let spark = (with_spark && tile.spark.len() > 1)
                .then(|| charts::sparkline(&tile.spark, 112.0, 42.0, tone));
            if spark.is_some() {
                // The caption stops before the sparkline.
                class.push_str(" spark");
            }
            let onclick = card_click(view, tile.card);
            rsx! {
                section { key: "{id}", class: "{class}", onclick: onclick,
                    div { class: "label",
                        {severity_icon(tile.severity)}
                        span { "{tile.label}" }
                    }
                    div { class: "value",
                        "{tile.value}"
                        if let Some(of) = &tile.of {
                            span { class: "of", "{of}" }
                        }
                    }
                    if let Some(detail) = &tile.detail {
                        div { class: "detail", title: "{detail}", "{detail}" }
                    }
                    if let Some(spark) = spark {
                        {spark}
                    }
                }
            }
        })
        .collect();
    rsx! {
        section { class: "ov-tiles", {items.into_iter()} }
    }
}

/// The tiles from the summary, their sparklines from the series.
fn tile_values(
    view: &View,
    summary: &OverviewSummary,
    series: Option<&OverviewSeries>,
) -> Vec<Tile> {
    let catalog = view.catalog();
    let now = view.frame.now;
    let count = |value: u32| catalog.count(u64::from(value));
    let severities = tile_severities(summary);
    let buckets: &[OverviewBucket] = series.map_or(&[], |series| &series.buckets);
    let spark = |pick: &dyn Fn(&OverviewBucket) -> Option<u32>| -> Vec<f64> {
        buckets
            .iter()
            .filter(|bucket| !empty_bucket(bucket))
            .filter_map(pick)
            .map(f64::from)
            .collect()
    };
    let pods = &summary.pods;
    let day_ago = |value: Option<u32>| {
        value.map(|value| catalog.text_with(keys::DAY_AGO, &[("count", &count(value))]))
    };
    let restarts_detail = if pods.restarts_covered < 60 * MINUTE {
        let minutes = (pods.restarts_covered / MINUTE).max(1).to_string();
        Some(catalog.text_with(keys::RESTARTS_PARTIAL, &[("minutes", &minutes)]))
    } else {
        day_ago(pods.restarts_day_ago)
    };
    let nodes = &summary.kinds.nodes;
    let nodes_read = nodes.value().is_some();
    let (nodes_value, nodes_of, nodes_detail) = match nodes.value() {
        Some(value) => {
            let unavailable = value.not_ready + value.scheduling_disabled;
            let detail = if unavailable > 0 {
                catalog.text_count(keys::UNAVAILABLE, u64::from(unavailable), &[])
            } else {
                catalog.text(keys::ALL_READY)
            };
            (
                reading_count(view, nodes, value.ready),
                Some(catalog.text_with(keys::OF_TOTAL, &[("total", &count(value.total()))])),
                Some(detail),
            )
        }
        None => (
            catalog.text(ui_keys::TABLE_CELL_EMPTY),
            None,
            reading_state(view, nodes, "nodes"),
        ),
    };
    let external_secrets = &summary.external_secrets;
    let (eso_value, eso_of, eso_detail) =
        if external_secrets.freshness == Freshness::Untracked && external_secrets.total == 0 {
            (
                catalog.text(ui_keys::TABLE_CELL_EMPTY),
                None,
                Some(catalog.freshness_badge(&Freshness::Untracked, now)),
            )
        } else {
            let failing = external_secrets.segments.failing;
            let detail = match external_secrets.failing.first() {
                Some(first) if failing > 0 => {
                    let name = display_safe(&first.key.name).into_owned();
                    // The time today, the date another day (the tile is narrow).
                    let since = first.since.map(|since| {
                        if catalog.date_time(since, now) == catalog.time(since) {
                            catalog.time(since)
                        } else {
                            catalog.date(since, now)
                        }
                    });
                    Some(match since {
                        Some(since) => catalog
                            .text_with(keys::NAME_SINCE, &[("name", &name), ("time", &since)]),
                        None => name,
                    })
                }
                _ => Some(catalog.text(keys::ALL_SYNCED)),
            };
            (
                count(failing),
                Some(catalog.text_with(keys::OUT_OF, &[("total", &count(external_secrets.total))])),
                detail,
            )
        };
    vec![
        Tile {
            card: Card::FailingPods,
            label: catalog.text(keys::KPI_FAILING_PODS),
            value: count(pods.counts.failing()),
            of: None,
            detail: day_ago(pods.failing_day_ago),
            severity: severities[0],
            spark: spark(&|bucket| bucket.pods.map(|pods| pods.failing())),
        },
        Tile {
            card: Card::Restarts,
            label: catalog.text(keys::KPI_RESTARTS),
            value: count(pods.restarts_last_hour),
            of: None,
            detail: restarts_detail,
            severity: severities[1],
            spark: spark(&|bucket| Some(bucket.restarts)),
        },
        Tile {
            card: Card::ReadyNodes,
            label: catalog.text(keys::KPI_NODES),
            value: nodes_value,
            of: nodes_of,
            detail: nodes_detail,
            severity: severities[2],
            spark: if nodes_read {
                spark(&|bucket| bucket.nodes_ready)
            } else {
                Vec::new()
            },
        },
        Tile {
            card: Card::FailingExternalSecrets,
            label: catalog.text(keys::KPI_ESO_FAILING),
            value: eso_value,
            of: eso_of,
            detail: eso_detail,
            severity: severities[3],
            spark: spark(&|bucket| bucket.external_secrets_failing),
        },
    ]
}

/// The tiles before the first summary: labels with an empty value.
fn tile_placeholders(view: &View) -> Vec<Tile> {
    let catalog = view.catalog();
    [
        (Card::FailingPods, keys::KPI_FAILING_PODS),
        (Card::Restarts, keys::KPI_RESTARTS),
        (Card::ReadyNodes, keys::KPI_NODES),
        (Card::FailingExternalSecrets, keys::KPI_ESO_FAILING),
    ]
    .into_iter()
    .map(|(card, key)| Tile {
        card,
        label: catalog.text(key),
        value: catalog.text(ui_keys::TABLE_CELL_EMPTY),
        of: None,
        detail: None,
        severity: Severity::Ok,
        spark: Vec::new(),
    })
    .collect()
}

/// The status icon of a tile: a red disc with "!", an amber triangle, or nothing.
fn severity_icon(severity: Severity) -> Element {
    match severity {
        Severity::Critical => rsx! {
            svg {
                class: "sev crit",
                width: "14",
                height: "14",
                view_box: "0 0 16 16",
                "aria-hidden": "true",
                circle { class: "bg", cx: "8", cy: "8", r: "7" }
                path { class: "fg", d: "M8 4.6v4" }
                circle { class: "dot", cx: "8", cy: "11.2", r: "1" }
            }
        },
        Severity::Watch => warning_icon(14),
        Severity::Ok => rsx! {},
    }
}

/// The amber triangle of a warning.
pub(super) fn warning_icon(size: u32) -> Element {
    rsx! {
        svg {
            class: "sev watch",
            width: "{size}",
            height: "{size}",
            view_box: "0 0 16 16",
            "aria-hidden": "true",
            path { class: "bg", d: "M7.1 1.9a1 1 0 0 1 1.8 0l6.2 11.2a1 1 0 0 1-.9 1.5H1.8a1 1 0 0 1-.9-1.5Z" }
            path { class: "fg", d: "M8 6v3.2" }
            circle { class: "dot", cx: "8", cy: "11.6", r: ".95" }
        }
    }
}

// ---------------------------------------------------------------- cards

/// The classes of a card: clickable when its section exists, the keyboard cursor.
fn card_class(view: &View, base: &str, card: Card) -> String {
    let mut class = base.to_string();
    if target_available(view, &card_target(card)) {
        class.push_str(" pick");
    }
    if view.ui.focus == Region::Table && view.ui.overview.cursor == Some(card) {
        class.push_str(" on cur");
    }
    class
}

/// Whether a target can open: a kind the cluster serves (the generic browser knows
/// it), any screen or object.
fn target_available(view: &View, target: &Target) -> bool {
    match target {
        Target::Kind { kind, .. } => view.frame.kinds.get(*kind).is_some(),
        _ => true,
    }
}

/// The click handler of a card: opens its section.
fn card_click(view: &View, card: Card) -> impl FnMut(MouseEvent) + 'static {
    let click_view = view.clone();
    let target = card_target(card);
    let available = target_available(view, &target);
    move |_| {
        if available {
            let target = target.clone();
            click_view.update(move |ui| open(ui, target));
        }
    }
}

/// A click that opens `target` and does not reach the card under it.
fn inner_click(view: &View, target: Target) -> impl FnMut(MouseEvent) + 'static {
    let click_view = view.clone();
    move |event: MouseEvent| {
        event.stop_propagation();
        let target = target.clone();
        click_view.update(move |ui| open(ui, target));
    }
}

/// A [`Pick`] that opens the target of mark `index`, if it has one, and the flag it
/// raises then: the wrapper of the chart reads it (its handler runs next) to keep the
/// click from reaching the card ([`stop_if_picked`]).
fn pick_targets(view: &View, targets: Vec<Option<Target>>) -> (Pick, Rc<Cell<bool>>) {
    let pick_view = view.clone();
    let picked = Rc::new(Cell::new(false));
    let flag = Rc::clone(&picked);
    let pick: Pick = Rc::new(move |index: usize| {
        if let Some(Some(target)) = targets.get(index) {
            flag.set(true);
            let target = target.clone();
            pick_view.update(move |ui| open(ui, target));
        }
    });
    (pick, picked)
}

/// The click handler of a chart wrapper: a mark that opened its own target keeps the
/// click from reaching the card.
fn stop_if_picked(picked: Option<Rc<Cell<bool>>>) -> impl FnMut(MouseEvent) + 'static {
    move |event: MouseEvent| {
        if picked.as_ref().is_some_and(|picked| picked.replace(false)) {
            event.stop_propagation();
        }
    }
}

/// The mark pinned on `card` by the keyboard (h/l), if the cursor is on it.
fn pinned(view: &View, card: Card) -> Option<usize> {
    (view.ui.focus == Region::Table && view.ui.overview.cursor == Some(card))
        .then_some(view.ui.overview.mark)
        .flatten()
}

/// A count of a reading: "1 846", or "1 846+" when the list was cut.
pub(super) fn reading_count<T>(view: &View, reading: &Reading<T>, value: u32) -> String {
    let catalog = view.catalog();
    let text = catalog.count(u64::from(value));
    match reading {
        Reading::Ready {
            truncated: true, ..
        } => catalog.text_with(keys::LOWER_BOUND, &[("count", &text)]),
        _ => text,
    }
}

/// Why a reading has no value: not read yet, refused by RBAC ("Vue limitée : list
/// refusé sur nodes"), or failed ("Lecture impossible (…), nouvel essai…").
pub(super) fn reading_state<T>(
    view: &View,
    reading: &Reading<T>,
    resource: &str,
) -> Option<String> {
    let catalog = view.catalog();
    match reading {
        Reading::Ready { .. } => None,
        Reading::Pending => Some(catalog.text(keys::READING_PENDING)),
        Reading::Forbidden { .. } => Some(catalog.text_with(
            kind_keys::FORBIDDEN,
            &[("verb", "list"), ("resource", resource)],
        )),
        Reading::Failed { code, .. } => Some(catalog.text_with(
            kind_keys::FAILED,
            &[(
                "code",
                &catalog.label(*code, &kd_api::Params::new(), view.frame.now),
            )],
        )),
    }
}

/// The state line of a card whose reading has no value, and the `kubectl auth can-i`
/// command of a refused one: the reading lists every namespace, so the check does too
/// (`--all-namespaces`), in the context in use (`--context=`), quoted for the shell.
fn reading_block<T>(view: &View, reading: &Reading<T>, resource: &str) -> Element {
    let Some(text) = reading_state(view, reading, resource) else {
        return rsx! {};
    };
    let command = matches!(reading, Reading::Forbidden { .. })
        .then(|| kd_shell::can_i_list_all_namespaces(resource, view.frame.context_name()))
        .flatten()
        .map(|command| display_safe(&command).into_owned());
    let class = if matches!(reading, Reading::Forbidden { .. }) {
        "ov-state forbidden"
    } else {
        "ov-state"
    };
    rsx! {
        div { class: class, role: "status",
            p { "{text}" }
            if let Some(command) = command {
                code { "{command}" }
            }
        }
    }
}

/// "relevé à 18:31" next to the title of a card whose reading is old.
pub(super) fn reading_note<T>(view: &View, reading: &Reading<T>) -> Option<String> {
    let catalog = view.catalog();
    reading_age(reading, view.frame.now).map(|at| {
        catalog.text_with(
            keys::READ_AT,
            &[("time", &catalog.date_time(at, view.frame.now))],
        )
    })
}

/// The label of a bucket in a tooltip: "Aujourd'hui, 18:00", "Hier, 18:00",
/// "12/11, 18:00".
pub(super) fn when(view: &View, at: UnixMillis) -> String {
    let catalog = view.catalog();
    let now = view.frame.now;
    let time = catalog.time(at);
    if catalog.date_time(at, now) == time {
        catalog.text_with(keys::TODAY_AT, &[("time", &time)])
    } else if catalog.date(at, now) == catalog.date(now - DAY, now) {
        catalog.text_with(keys::YESTERDAY_AT, &[("time", &time)])
    } else {
        catalog.text_with(
            keys::DAY_AT,
            &[("date", &catalog.date(at, now)), ("time", &time)],
        )
    }
}

/// The x labels of a series: a time (or a date over 7 days) at round buckets, empty
/// elsewhere.
pub(super) fn x_labels(view: &View, series: &OverviewSeries) -> Vec<String> {
    let catalog = view.catalog();
    series
        .buckets
        .iter()
        .map(|bucket| {
            let time = catalog.time(bucket.start);
            if !labelled(series.range, bucket.start, &time) {
                String::new()
            } else if series.range == OverviewRange::Week {
                catalog.date(bucket.start, view.frame.now)
            } else {
                time
            }
        })
        .collect()
}

/// The note over a chart while the history is not as long as the range.
pub(super) fn history_note(view: &View, series: Option<&OverviewSeries>) -> Option<String> {
    let catalog = view.catalog();
    match history(series?) {
        History::Full => None,
        History::Starting => Some(catalog.text(keys::HISTORY_STARTING)),
        History::Filling { minutes } => {
            let duration = minutes_text(view, minutes);
            Some(catalog.text_count(
                keys::HISTORY_FILLING,
                u64::try_from(minutes).unwrap_or(0),
                &[("duration", &duration)],
            ))
        }
    }
}

/// A duration in minutes: "47 min", "2 h", "3 h 15 min".
pub(super) fn minutes_text(view: &View, minutes: i64) -> String {
    let catalog = view.catalog();
    if minutes < 60 {
        catalog.text_with(keys::DURATION_MINUTES, &[("count", &minutes.to_string())])
    } else if minutes % 60 == 0 {
        catalog.text_with(
            keys::DURATION_HOURS,
            &[("hours", &(minutes / 60).to_string())],
        )
    } else {
        catalog.text_with(
            keys::DURATION_HOURS_MINUTES,
            &[
                ("hours", &(minutes / 60).to_string()),
                ("minutes", &(minutes % 60).to_string()),
            ],
        )
    }
}

/// The range label of a series ("24 h"), or of the switch before the first series.
pub(super) fn range_text(view: &View, series: Option<&OverviewSeries>) -> String {
    let range = series.map_or(view.ui.overview.range, |series| series.range);
    view.catalog()
        .text(kd_api::catalog::overview_range_key(range))
}

// ---------------------------------------------------------------- workloads

/// The Workloads card: Pods out of Running by status over the range, Running and
/// its share in the head.
fn workloads_card(
    view: &View,
    summary: Option<&OverviewSummary>,
    series: Option<&OverviewSeries>,
    layout: &Layout,
) -> Element {
    let catalog = view.catalog();
    let title = catalog.category_label(KindCategory::Workloads);
    let subtitle = catalog.text_with(
        keys::WORKLOADS_SUBTITLE,
        &[("range", &range_text(view, series))],
    );
    let running_label = catalog.text(keys::STATUS_RUNNING);
    let head_aside = match summary {
        Some(summary) => {
            let counts = summary.pods.counts;
            let running = catalog.count(u64::from(counts.running));
            let total = u64::from(counts.total());
            let share = catalog.text_with(
                keys::RUNNING_SHARE,
                &[
                    (
                        "share",
                        &catalog.percent_number(crate::overview::percent_of(
                            u64::from(counts.running),
                            total,
                        )),
                    ),
                    (
                        "pods",
                        &catalog.text_count(ui_keys::TABLE_POD_COUNT, total, &[]),
                    ),
                ],
            );
            rsx! {
                div { class: "ov-run",
                    b { "{running}" }
                    " "
                    span { "{running_label}" }
                    p { class: "kc-sub", "{share}" }
                }
            }
        }
        None => rsx! {},
    };
    let crash = catalog.text(keys::STATUS_CRASH_LOOP);
    let image = catalog.text(keys::STATUS_IMAGE_PULL);
    let failed = catalog.text(keys::STATUS_FAILED);
    let pending = catalog.text(keys::STATUS_PENDING);
    let buckets: &[OverviewBucket] = series.map_or(&[], |series| &series.buckets);
    let column = |pick: fn(&kd_api::overview::PodCounts) -> u32| -> Vec<f64> {
        buckets
            .iter()
            .map(|bucket| {
                bucket
                    .pods
                    .as_ref()
                    .map_or(0.0, |pods| f64::from(pick(pods)))
            })
            .collect()
    };
    let other_failures = buckets
        .iter()
        .any(|bucket| bucket.pods.is_some_and(|pods| pods.failed > 0));
    let mut layers = vec![
        AreaSeries {
            label: crash.clone(),
            tone: Tone::Magenta,
            values: column(|pods| pods.crash_loop_back_off),
        },
        AreaSeries {
            label: image.clone(),
            tone: Tone::Violet,
            values: column(|pods| pods.image_pull_back_off),
        },
    ];
    if other_failures {
        layers.push(AreaSeries {
            label: failed.clone(),
            tone: Tone::Pink,
            values: column(|pods| pods.failed),
        });
    }
    layers.push(AreaSeries {
        label: pending.clone(),
        tone: Tone::DeepCyan,
        values: column(|pods| pods.pending),
    });
    let mut legend_items = vec![
        LegendItem::new(Tone::Magenta, crash.clone()),
        LegendItem::new(Tone::Violet, image.clone()),
    ];
    if other_failures {
        legend_items.push(LegendItem::new(Tone::Pink, failed.clone()));
    }
    legend_items.push(LegendItem::new(Tone::DeepCyan, pending.clone()));
    let no_data = catalog.text(keys::NO_DATA);
    let tips: Vec<Tip> = buckets
        .iter()
        .map(|bucket| {
            let title = when(view, bucket.start);
            let Some(pods) = bucket.pods.filter(|_| !empty_bucket(bucket)) else {
                return Tip::new(title, vec![TipRow::new(Tone::Muted, "", no_data.clone())]);
            };
            let count = |value: u32| catalog.count(u64::from(value));
            let mut rows = vec![
                TipRow::new(Tone::DeepCyan, count(pods.pending), pending.clone()),
                TipRow::new(Tone::Violet, count(pods.image_pull_back_off), image.clone()),
                TipRow::new(
                    Tone::Magenta,
                    count(pods.crash_loop_back_off),
                    crash.clone(),
                ),
            ];
            if other_failures {
                rows.insert(
                    1,
                    TipRow::new(Tone::Pink, count(pods.failed), failed.clone()),
                );
            }
            rows.push(TipRow::total(count(pods.running), running_label.clone()));
            Tip::new(title, rows)
        })
        .collect();
    let chart = StackedArea {
        id: "ov-wl".to_string(),
        width: layout.workloads,
        height: 156.0,
        series: layers,
        x_labels: series
            .map(|series| x_labels(view, series))
            .unwrap_or_default(),
        label_every: 1,
        tips,
        hover: pinned(view, Card::Workloads),
        label: subtitle.clone(),
    };
    let ticks = |value: f64| catalog.count(value.round().max(0.0) as u64);
    let note = history_note(view, series);
    let class = card_class(view, "card chart ov-card ov-wl", Card::Workloads);
    rsx! {
        section { class: "{class}", onclick: card_click(view, Card::Workloads),
            {charts::card_head(&title, Some(&subtitle), head_aside)}
            div { class: "ov-legend", {charts::legend(&legend_items)} }
            div { class: "ov-plot",
                {charts::stacked_area(&chart, &ticks)}
                if let Some(note) = note {
                    p { class: "ov-note", "{note}" }
                }
            }
        }
    }
}

// ---------------------------------------------------------------- cluster

/// The Cluster card: the ring of the nodes by state and its legend.
fn cluster_card(view: &View, summary: Option<&OverviewSummary>) -> Element {
    let catalog = view.catalog();
    let title = catalog.category_label(KindCategory::Cluster);
    let subtitle = catalog.text(keys::CLUSTER_SUBTITLE);
    let pending = Reading::Pending;
    let reading = summary.map_or(&pending, |summary| &summary.kinds.nodes);
    let note = reading_note(view, reading);
    let body = match reading.value() {
        Some(nodes) => nodes_ring(view, reading, nodes),
        None => reading_block(view, reading, "nodes"),
    };
    let class = card_class(view, "card chart ov-card ov-cl", Card::Cluster);
    rsx! {
        section { class: "{class}", onclick: card_click(view, Card::Cluster),
            {charts::card_head(&title, Some(&subtitle), aside_note(note))}
            div { class: "ov-cl-body", {body} }
        }
    }
}

/// "relevé à 18:31" on the right of a card head.
fn aside_note(note: Option<String>) -> Element {
    match note {
        Some(note) => rsx! {
            span { class: "ov-aside-note", "{note}" }
        },
        None => rsx! {},
    }
}

/// The ring of the nodes and its legend.
fn nodes_ring(view: &View, reading: &Reading<NodeCounts>, nodes: &NodeCounts) -> Element {
    let catalog = view.catalog();
    let count = |value: u32| catalog.count(u64::from(value));
    let states = [
        (Tone::Neutral, nodes.ready, catalog.text(keys::NODE_READY)),
        (
            Tone::Critical,
            nodes.not_ready,
            catalog.text(keys::NODE_NOT_READY),
        ),
        (
            Tone::Warning,
            nodes.scheduling_disabled,
            catalog.text(keys::NODE_SCHEDULING_DISABLED),
        ),
    ];
    let parts: Vec<Part> = states
        .iter()
        .map(|(tone, value, _)| Part {
            value: f64::from(*value),
            tone: *tone,
        })
        .collect();
    let tip = Tip::new(
        catalog.text(keys::NODES_TIP),
        states
            .iter()
            .map(|(tone, value, label)| TipRow::new(*tone, count(*value), label.clone()))
            .collect(),
    );
    let summary = states
        .iter()
        .map(|(_, value, label)| format!("{} {label}", count(*value)))
        .collect::<Vec<_>>()
        .join(", ");
    let gauge = Ring {
        id: "ov-ring".to_string(),
        size: 140.0,
        total: f64::from(nodes.total()),
        parts,
        value: reading_count(view, reading, nodes.ready),
        caption: catalog.text_with(keys::NODES_CAPTION, &[("total", &count(nodes.total()))]),
        tip: Some(tip),
        hover: pinned(view, Card::Cluster).is_some(),
        label: summary,
    };
    let legend: Vec<Element> = states
        .iter()
        .enumerate()
        .map(|(index, (tone, value, label))| {
            let swatch = format!("kc-sw {}", tone.class());
            let value = count(*value);
            rsx! {
                div { key: "{index}",
                    i { class: "{swatch}" }
                    b { "{value}" }
                    span { "{label}" }
                }
            }
        })
        .collect();
    rsx! {
        {charts::ring(&gauge)}
        div { class: "ov-rl", {legend.into_iter()} }
    }
}

// ---------------------------------------------------------------- deployments

/// The Deployments card: unavailable replicas by namespace, the totals at the foot.
fn deployments_card(view: &View, summary: Option<&OverviewSummary>) -> Element {
    let catalog = view.catalog();
    let title = catalog.text(keys::DEPLOYMENTS_TITLE);
    let subtitle = catalog.text(keys::DEPLOYMENTS_SUBTITLE);
    let pending = Reading::Pending;
    let reading = summary.map_or(&pending, |summary| &summary.kinds.deployments);
    let note = reading_note(view, reading);
    let body = match reading.value() {
        Some(deployments) => deployment_rows(view, reading, deployments),
        None => reading_block(view, reading, "deployments"),
    };
    let class = card_class(view, "card chart ov-card ov-dp", Card::Deployments);
    rsx! {
        section { class: "{class}", onclick: card_click(view, Card::Deployments),
            {charts::card_head(&title, Some(&subtitle), aside_note(note))}
            {body}
        }
    }
}

/// The bars of the namespaces with unavailable replicas, and the foot.
fn deployment_rows(
    view: &View,
    reading: &Reading<DeploymentCounts>,
    deployments: &DeploymentCounts,
) -> Element {
    let catalog = view.catalog();
    let count = |value: u32| catalog.count(u64::from(value));
    let unavailable = catalog.text(keys::REPLICAS_UNAVAILABLE);
    let of_all = catalog.text(keys::OF_ALL);
    let total = deployments.unavailable_replicas.max(1);
    let rows: Vec<HBar> = deployments
        .top_namespaces
        .iter()
        .map(|entry| {
            let namespace = display_safe(&entry.namespace).into_owned();
            let share = catalog.text_with(
                keys::SHARE_OF_TOTAL,
                &[(
                    "share",
                    &catalog.percent_number(crate::overview::percent_of(
                        u64::from(entry.count),
                        u64::from(total),
                    )),
                )],
            );
            HBar {
                label: namespace.clone(),
                value: f64::from(entry.count),
                value_text: count(entry.count),
                tone: Tone::Neutral,
                tip: Some(Tip::mono(
                    namespace,
                    vec![
                        TipRow::new(Tone::Neutral, count(entry.count), unavailable.clone()),
                        TipRow::total(share, of_all.clone()),
                    ],
                )),
            }
        })
        .collect();
    let deployments_text = catalog.text_with(
        keys::DEPLOYMENTS_FOOT,
        &[
            (
                "deployments",
                &catalog.text_count(keys::DEPLOYMENT_COUNT, u64::from(deployments.total), &[]),
            ),
            (
                "degraded",
                &catalog.text_count(keys::DEGRADED_COUNT, u64::from(deployments.degraded), &[]),
            ),
        ],
    );
    let foot = match reading {
        Reading::Ready {
            truncated: true, ..
        } => catalog.text_with(keys::LOWER_BOUND, &[("count", &deployments_text)]),
        _ => deployments_text,
    };
    let can_open = target_available(view, &card_target(Card::Deployments));
    let picker = can_open.then(|| {
        pick_targets(
            view,
            deployments
                .top_namespaces
                .iter()
                .map(|entry| {
                    Some(Target::Kind {
                        kind: crate::overview::kinds::deployments(),
                        namespace: Some(entry.namespace.clone()),
                    })
                })
                .collect(),
        )
    });
    let (pick, picked) = match picker {
        Some((pick, picked)) => (Some(pick), Some(picked)),
        None => (None, None),
    };
    let empty = catalog.text(keys::NONE_UNAVAILABLE);
    let see_all = catalog.text(keys::SEE_ALL);
    rsx! {
        div {
            class: "ov-dp-body",
            // A row opens the table in its namespace; the card opens all of them.
            onclick: stop_if_picked(picked),
            if rows.is_empty() {
                p { class: "ov-empty", "{empty}" }
            } else {
                {charts::hbar_list(&rows, pinned(view, Card::Deployments), pick)}
            }
        }
        div { class: "ov-foot",
            span { "{foot}" }
            if can_open {
                span { class: "ov-link ov-see-all", "{see_all}" }
            }
        }
    }
}

// ---------------------------------------------------------------- external secrets

/// The External Secrets card: successful and failed syncs per period, the failure
/// window, and the failing ExternalSecret with "Pourquoi ?".
fn syncs_card(
    view: &View,
    summary: Option<&OverviewSummary>,
    series: Option<&OverviewSeries>,
    layout: &Layout,
) -> Element {
    let catalog = view.catalog();
    let title = catalog.text(ui_keys::NAV_EXTERNAL_SECRETS);
    let range = range_text(view, series);
    let subtitle_key = match series.map_or(view.ui.overview.range, |series| series.range) {
        OverviewRange::Hour => keys::SYNCS_SUBTITLE_MINUTE,
        OverviewRange::Day => keys::SYNCS_SUBTITLE_HOUR,
        OverviewRange::Week => keys::SYNCS_SUBTITLE_SIX_HOURS,
    };
    let subtitle = catalog.text_with(subtitle_key, &[("range", &range)]);
    let legend_items = [
        LegendItem::new(Tone::Neutral, catalog.text(ui_keys::CHART_LEGEND_SUCCESSES)),
        LegendItem::new(Tone::Critical, catalog.text(keys::LEGEND_FAILED)),
    ];
    let chart = series.map(|series| syncs_chart(view, summary, series, layout, &subtitle));
    let ticks = |value: f64| catalog.count(value.round().max(0.0) as u64);
    let note = history_note(view, series);
    let class = card_class(view, "card chart ov-card ov-es", Card::ExternalSecrets);
    rsx! {
        section { class: "{class}", onclick: card_click(view, Card::ExternalSecrets),
            {charts::card_head(&title, Some(&subtitle), charts::legend(&legend_items))}
            div { class: "ov-plot",
                if let Some(chart) = chart {
                    {charts::bar_chart(&chart, &ticks, None)}
                }
                if let Some(note) = note {
                    p { class: "ov-note", "{note}" }
                }
            }
            {syncs_foot(view, summary)}
        }
    }
}

/// The bars of the External Secrets card.
fn syncs_chart(
    view: &View,
    summary: Option<&OverviewSummary>,
    series: &OverviewSeries,
    layout: &Layout,
    label: &str,
) -> BarChart {
    let catalog = view.catalog();
    let (bars, tips) = syncs_marks(view, series);
    let window_label = summary
        .and_then(failing_since)
        .map(|since| catalog.time(since));
    BarChart {
        id: "ov-es".to_string(),
        width: layout.syncs,
        height: 138.0,
        bars,
        x_labels: x_labels(view, series),
        label_every: 1,
        window_label,
        tips,
        hover: pinned(view, Card::ExternalSecrets),
        label: label.to_string(),
    }
}

/// The bars and tooltips of a syncs chart over `series`, shared by the dashboard card
/// and the "Synchros" card of the ESO view: successful syncs, failed ones stacked in
/// red, the failure window tinted, app-closed periods hatched, periods before the
/// history empty.
pub(super) fn syncs_marks(view: &View, series: &OverviewSeries) -> (Vec<Bar>, Vec<Tip>) {
    let catalog = view.catalog();
    let succeeded = catalog.text(keys::TIP_SUCCEEDED);
    let failed = catalog.text(keys::TIP_FAILED);
    let window = catalog.text(ui_keys::CHART_LEGEND_FAILURE_WINDOW);
    let no_data = catalog.text(keys::NO_DATA);
    let since = series.collecting_since;
    let bars = series
        .buckets
        .iter()
        .map(|bucket| {
            let before = since.is_none_or(|since| bucket.start + series.bucket_ms <= since);
            Bar {
                value: f64::from(bucket.syncs_succeeded),
                alert: f64::from(bucket.syncs_failed),
                flagged: bucket.external_secrets_failing_ms > 0,
                hatched: empty_bucket(bucket) && !before,
                coverage: None,
                empty: before && empty_bucket(bucket),
            }
        })
        .collect();
    let tips = series
        .buckets
        .iter()
        .map(|bucket| {
            let title = period_title(view, bucket, series.bucket_ms);
            if empty_bucket(bucket) {
                return Tip::new(title, vec![TipRow::new(Tone::Muted, "", no_data.clone())]);
            }
            let count = |value: u32| catalog.count(u64::from(value));
            let mut rows = vec![
                TipRow::new(
                    Tone::Neutral,
                    count(bucket.syncs_succeeded),
                    succeeded.clone(),
                ),
                TipRow::new(Tone::Critical, count(bucket.syncs_failed), failed.clone()),
            ];
            if bucket.external_secrets_failing_ms > 0 {
                rows.push(TipRow::new(Tone::Critical, "", window.clone()));
            }
            Tip::new(title, rows)
        })
        .collect();
    (bars, tips)
}

/// When the oldest failing ExternalSecret of the summary started failing: the start of
/// the failure window of a syncs chart.
pub(super) fn failing_since(summary: &OverviewSummary) -> Option<UnixMillis> {
    summary.external_secrets.failing.first()?.since
}

/// "18:00 – 19:00" (the day too when it is not today).
pub(super) fn period_title(view: &View, bucket: &OverviewBucket, bucket_ms: i64) -> String {
    let catalog = view.catalog();
    let now = view.frame.now;
    let start = if catalog.date_time(bucket.start, now) == catalog.time(bucket.start) {
        catalog.time(bucket.start)
    } else {
        when(view, bucket.start)
    };
    let end = catalog.time(bucket.start + bucket_ms);
    catalog.text_with(keys::PERIOD, &[("start", &start), ("end", &end)])
}

/// The foot of the External Secrets card: the oldest failing ExternalSecret and
/// "Pourquoi ?", else that all are synced (or that ESO is not followed).
fn syncs_foot(view: &View, summary: Option<&OverviewSummary>) -> Element {
    let catalog = view.catalog();
    let Some(summary) = summary else {
        return rsx! {};
    };
    let external_secrets = &summary.external_secrets;
    if external_secrets.freshness == Freshness::Untracked && external_secrets.total == 0 {
        let text = catalog.text(keys::ESO_UNTRACKED);
        return rsx! {
            div { class: "ov-es-foot muted", span { "{text}" } }
        };
    }
    let Some(first) = external_secrets
        .failing
        .first()
        .filter(|_| external_secrets.segments.failing > 0)
    else {
        let text = catalog.text(keys::ESO_ALL_SYNCED);
        return rsx! {
            div { class: "ov-es-foot ok",
                {icons::check(14)}
                span { "{text}" }
            }
        };
    };
    let name = display_safe(&first.key.name).into_owned();
    let full_name = match &first.key.namespace {
        Some(namespace) => format!("{}/{name}", display_safe(namespace)),
        None => name.clone(),
    };
    let segments = match first.since {
        Some(since) => catalog.text_segments(
            keys::ESO_FAILING_SINCE,
            &[
                ("name", &name),
                ("time", &catalog.date_time(since, view.frame.now)),
            ],
        ),
        None => catalog.text_segments(keys::ESO_FAILING, &[("name", &name)]),
    };
    let more = external_secrets.segments.failing.saturating_sub(1);
    let more = (more > 0).then(|| catalog.text_count(keys::ESO_MORE, u64::from(more), &[]));
    let why = catalog.text(ui_keys::CHAIN_PANEL_TITLE);
    let parts: Vec<Element> = segments
        .into_iter()
        .enumerate()
        .map(|(index, segment)| {
            // The name in mono; the time stays in the text face.
            let class = if segment.mono && segment.text == name {
                "mono"
            } else {
                ""
            };
            rsx! {
                span { key: "{index}", class: class, "{segment.text}" }
            }
        })
        .collect();
    rsx! {
        div { class: "ov-es-foot", title: "{full_name}",
            {severity_icon(Severity::Critical)}
            span { class: "what", {parts.into_iter()} }
            if let Some(more) = more {
                span { class: "more", "{more}" }
            }
            button {
                class: "ov-link why",
                r#type: "button",
                onclick: inner_click(view, Target::Chain(first.key.clone())),
                "{why}"
            }
        }
    }
}

// ---------------------------------------------------------------- network and storage

/// The Réseau card: Services, Ingresses, and the share of Endpoints with a ready
/// address.
fn network_card(view: &View, summary: Option<&OverviewSummary>) -> Element {
    let catalog = view.catalog();
    let title = catalog.category_label(KindCategory::Network);
    let pending_services: Reading<ServiceCounts> = Reading::Pending;
    let pending_count: Reading<u32> = Reading::Pending;
    let pending_endpoints: Reading<EndpointCounts> = Reading::Pending;
    let services = summary.map_or(&pending_services, |summary| &summary.kinds.services);
    let ingresses = summary.map_or(&pending_count, |summary| &summary.kinds.ingresses);
    let endpoints = summary.map_or(&pending_endpoints, |summary| &summary.kinds.endpoints);
    let empty = catalog.text(ui_keys::TABLE_CELL_EMPTY);
    let services_value = services.value().map_or(empty.clone(), |value| {
        reading_count(view, services, value.total())
    });
    let ingresses_value = ingresses.value().map_or(empty.clone(), |value| {
        reading_count(view, ingresses, *value)
    });
    let figures = [
        (services_value, catalog.text(keys::SERVICES)),
        (ingresses_value, catalog.text(keys::INGRESSES)),
    ];
    let meter = endpoints.value().map(|counts| {
        let value = catalog.percent(crate::overview::percent_of(
            u64::from(counts.ready),
            u64::from(counts.total),
        ));
        let fill = if counts.total == 0 {
            0.0
        } else {
            f64::from(counts.ready) / f64::from(counts.total)
        };
        let count = |value: u32| catalog.count(u64::from(value));
        let tip = Tip::new(
            catalog.text(keys::ENDPOINTS),
            vec![
                TipRow::new(
                    Tone::Neutral,
                    count(counts.ready),
                    catalog.text(keys::ENDPOINTS_WITH_ADDRESS),
                ),
                TipRow::new(
                    Tone::Muted,
                    count(counts.total.saturating_sub(counts.ready)),
                    catalog.text(keys::ENDPOINTS_WITHOUT_ADDRESS),
                ),
            ],
        );
        (fill, value, tip)
    });
    let meter_label = catalog.text(keys::ENDPOINTS_READY);
    let state = reading_state(view, services, "services");
    let note = reading_note(view, services);
    let pinned_meter = pinned(view, Card::Network).is_some();
    let class = card_class(view, "card chart ov-card ov-mini ov-net", Card::Network);
    rsx! {
        section { class: "{class}", onclick: card_click(view, Card::Network),
            div { class: "ov-mini-h",
                h2 { class: "kc-title", "{title}" }
                if let Some(note) = note {
                    span { class: "ov-aside-note", "{note}" }
                }
            }
            div { class: "ov-figs",
                for (index , (value , label)) in figures.into_iter().enumerate() {
                    div { key: "{index}", class: "ov-fig",
                        b { "{value}" }
                        span { "{label}" }
                    }
                }
            }
            if let Some((fill, value, tip)) = meter {
                div { class: if pinned_meter { "ov-meter on" } else { "ov-meter" },
                    {charts::meter(&meter_label, fill, &value, Some(&tip))}
                }
            } else if let Some(state) = state {
                p { class: "ov-state-line", "{state}" }
            }
        }
    }
}

/// The Stockage card: a square per PersistentVolumeClaim (bound in the brand ramp,
/// pending hollow amber), the legend under it.
fn storage_card(view: &View, summary: Option<&OverviewSummary>) -> Element {
    let catalog = view.catalog();
    let title = catalog.category_label(KindCategory::Storage);
    let pending = Reading::Pending;
    let reading = summary.map_or(&pending, |summary| &summary.kinds.persistent_volume_claims);
    let aside = reading
        .value()
        .map(|claims| catalog.text_count(keys::PVC_COUNT, u64::from(claims.total()), &[]));
    let note = reading_note(view, reading);
    let body = match reading.value() {
        Some(claims) => storage_body(view, claims),
        None => {
            let state = reading_state(view, reading, "persistentvolumeclaims").unwrap_or_default();
            rsx! {
                p { class: "ov-state-line", "{state}" }
            }
        }
    };
    let class = card_class(view, "card chart ov-card ov-mini ov-st", Card::Storage);
    rsx! {
        section { class: "{class}", onclick: card_click(view, Card::Storage),
            div { class: "ov-mini-h",
                h2 { class: "kc-title", "{title}" }
                if let Some(note) = note {
                    span { class: "ov-aside-note", "{note}" }
                } else if let Some(aside) = aside {
                    span { class: "kc-sub", "{aside}" }
                }
            }
            {body}
        }
    }
}

/// The squares and the legend of the storage card.
fn storage_body(view: &View, claims: &PvcCounts) -> Element {
    let catalog = view.catalog();
    if claims.total() == 0 {
        let text = catalog.text(keys::PVC_NONE);
        return rsx! {
            p { class: "ov-state-line", "{text}" }
        };
    }
    let count = |value: u32| catalog.count(u64::from(value));
    let bound = catalog.text(keys::PVC_BOUND);
    let pending = catalog.text(keys::PVC_PENDING);
    let other = catalog.text(keys::PVC_OTHER);
    let (list, per_square) = storage_squares(claims);
    let per_square_row = (per_square > 1).then(|| {
        TipRow::total(
            "",
            catalog.text_count(keys::PVC_PER_SQUARE, u64::from(per_square), &[]),
        )
    });
    let squares: Vec<Square> = list
        .iter()
        .map(|square| {
            let (tone, hollow, tip) = match square {
                StorageSquare::Bound => (
                    Tone::Neutral,
                    false,
                    Tip::new(
                        bound.clone(),
                        vec![TipRow::new(
                            Tone::Neutral,
                            count(claims.bound),
                            bound.clone(),
                        )],
                    ),
                ),
                StorageSquare::Other => (
                    Tone::Critical,
                    false,
                    Tip::new(
                        other.clone(),
                        vec![TipRow::new(
                            Tone::Critical,
                            count(claims.other),
                            other.clone(),
                        )],
                    ),
                ),
                StorageSquare::Pending(Some(key)) => (
                    Tone::Warning,
                    true,
                    Tip::mono(
                        object_name(key),
                        vec![TipRow::new(Tone::Warning, "", pending.clone())],
                    ),
                ),
                StorageSquare::Pending(None) => (
                    Tone::Warning,
                    true,
                    Tip::new(
                        pending.clone(),
                        vec![TipRow::new(
                            Tone::Warning,
                            count(claims.pending),
                            pending.clone(),
                        )],
                    ),
                ),
            };
            let mut tip = tip;
            if let Some(row) = &per_square_row {
                tip.rows.push(row.clone());
            }
            Square {
                tone,
                hollow,
                tip: Some(tip),
            }
        })
        .collect();
    let targets: Vec<Option<Target>> = list
        .iter()
        .map(|square| match square {
            StorageSquare::Pending(Some(key)) => Some(Target::Detail(
                key.clone(),
                DetailTab::Overview,
                crate::palette::list_screen(key, &view.frame.kinds),
            )),
            _ => None,
        })
        .collect();
    let has_detail = targets.iter().any(Option::is_some);
    let (pick, picked) = match has_detail.then(|| pick_targets(view, targets)) {
        Some((pick, picked)) => (Some(pick), Some(picked)),
        None => (None, None),
    };
    let mut legend_items = vec![LegendItem {
        value: Some(count(claims.bound)),
        ..LegendItem::new(Tone::Neutral, bound.clone())
    }];
    if claims.other > 0 {
        legend_items.push(LegendItem {
            value: Some(count(claims.other)),
            ..LegendItem::new(Tone::Critical, other.clone())
        });
    }
    legend_items.push(LegendItem {
        value: Some(count(claims.pending)),
        hollow: true,
        ..LegendItem::new(Tone::Warning, pending.clone())
    });
    let label = legend_items
        .iter()
        .map(|item| format!("{} {}", item.value.clone().unwrap_or_default(), item.label))
        .collect::<Vec<_>>()
        .join(", ");
    rsx! {
        div {
            class: "ov-squares",
            // A pending claim opens its detail; the other squares open the table.
            onclick: stop_if_picked(picked),
            {charts::square_grid(&squares, STORAGE_COLUMNS, pinned(view, Card::Storage), pick, &label)}
        }
        div { class: "ov-st-legend", {charts::legend(&legend_items)} }
    }
}

/// "namespace/name" of an object.
pub(super) fn object_name(key: &ObjectKey) -> String {
    match &key.namespace {
        Some(namespace) => format!("{}/{}", display_safe(namespace), display_safe(&key.name)),
        None => display_safe(&key.name).into_owned(),
    }
}

// ---------------------------------------------------------------- events

/// The Événements récents card: the latest Warning Events, a click opens the
/// Événements tab of their object.
fn events_card(view: &View, summary: Option<&OverviewSummary>) -> Element {
    let catalog = view.catalog();
    let now = view.frame.now;
    let title = catalog.text(keys::EVENTS_TITLE);
    let latest: &[OverviewWarning] = summary.map_or(&[], |summary| &summary.warnings.latest);
    let subtitle = match latest.last() {
        Some(oldest) => {
            let (key, value) = crate::overview::warnings_window(oldest.at, now);
            let window = catalog.text_with(key, &[("count", &value.to_string())]);
            catalog.text_count(
                keys::EVENTS_SUBTITLE,
                u64::try_from(latest.len()).unwrap_or(0),
                &[("window", &window)],
            )
        }
        None => catalog.text(keys::EVENTS_EMPTY),
    };
    let freshness = summary.map(|summary| &summary.warnings.freshness);
    let badge = freshness.and_then(|freshness| catalog.badge_if_not_live(freshness, now));
    let pinned_row = pinned(view, Card::Events);
    let rows: Vec<Element> = latest
        .iter()
        .take(WARNINGS_SHOWN)
        .enumerate()
        .map(|(index, warning)| event_row(view, index, warning, pinned_row == Some(index)))
        .collect();
    let class = card_class(view, "card chart ov-card ov-events", Card::Events);
    rsx! {
        section { class: "{class}", onclick: card_click(view, Card::Events),
            {charts::card_head(&title, Some(&subtitle), aside_note(badge))}
            ul { class: "ov-evs", {rows.into_iter()} }
        }
    }
}

/// The object of a warning, when the app can open it: a Pod, an ExternalSecret, or
/// a kind of the generic browser.
pub(super) fn warning_object(view: &View, warning: &OverviewWarning) -> Option<ObjectKey> {
    let kind = match warning.kind.as_str() {
        "Pod" => Kind::Pod,
        "ExternalSecret" => Kind::ExternalSecret,
        other => {
            view.frame
                .kinds
                .kinds
                .iter()
                .find(|kind| kind.name == other && kind.can_list)?
                .kind
        }
    };
    Some(match &warning.namespace {
        Some(namespace) => ObjectKey::namespaced(kind, namespace, &warning.name),
        None => ObjectKey::cluster(kind, &warning.name),
    })
}

/// One warning: reason, object, count, message and age.
fn event_row(view: &View, index: usize, warning: &OverviewWarning, on: bool) -> Element {
    let catalog = view.catalog();
    let reason = display_safe(&warning.reason).into_owned();
    let object = match &warning.namespace {
        Some(namespace) => format!(
            "{}/{}",
            display_safe(namespace),
            display_safe(&warning.name)
        ),
        None => display_safe(&warning.name).into_owned(),
    };
    let times = catalog.text_with(
        keys::EVENT_COUNT,
        &[("count", &catalog.count(u64::from(warning.count)))],
    );
    let message = display_safe(&warning.message).into_owned();
    let (age_key, age_count) = crate::overview::ago(warning.at, view.frame.now);
    let age = catalog.text_with(age_key, &[("count", &age_count.to_string())]);
    let target = warning_object(view, warning).map(|key| {
        let list = crate::palette::list_screen(&key, &view.frame.kinds);
        Target::Detail(key, DetailTab::Events, list)
    });
    let mut class = String::from("ov-ev");
    if target.is_some() {
        class.push_str(" pick");
    }
    if on {
        class.push_str(" on");
    }
    let click_view = view.clone();
    let kind = display_safe(&warning.kind).into_owned();
    rsx! {
        li {
            key: "{index}",
            class: "{class}",
            title: "{kind} {object}",
            onclick: move |event: MouseEvent| {
                if let Some(target) = target.clone() {
                    event.stop_propagation();
                    click_view.update(move |ui| open(ui, target));
                }
            },
            {warning_icon(15)}
            div { class: "eb",
                div { class: "e1",
                    span { class: "er", "{reason}" }
                    span { class: "eo", "{object}" }
                    span { class: "ex", "{times}" }
                }
                div { class: "e2",
                    span { class: "e3", "{message}" }
                    span { class: "et", "{age}" }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layout_follows_the_mockup_at_1440_px() {
        let layout = Layout::of(1440.0);
        assert!(layout.wide);
        // 1162 px of content: 12 columns of 82 px, 16 px gaps, 18 px card padding.
        assert_eq!(layout.workloads, 537.0);
        assert_eq!(layout.syncs, 340.0);
        assert_eq!(layout.tile, 278.5);
        let narrow = Layout::of(1100.0);
        assert!(!narrow.wide);
        assert!(narrow.workloads > 400.0 && narrow.workloads < 500.0);
        assert!(narrow.tile < SPARK_MIN_TILE);
    }
}
