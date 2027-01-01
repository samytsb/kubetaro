//! The CPU and memory used ([`kd_api::usage`]), drawn the same way everywhere:
//!
//! - in a list, a number and a thin bar ([`cell`]);
//! - in the detail of a Pod, a Node or a workload, one chart for each of the two
//!   ([`section`]), and a bar for each container ([`container`]).
//!
//! The end of a bar is the limit (for a Node, what it offers), its fill is what is used and
//! its tick what is asked for. A chart has the same three: a curve, a solid line, a dashed
//! line. Calm until the limit is near ([`kd_api::usage::NEAR_LIMIT_PERCENT`]); a container
//! without a limit has nothing to come near to. What was not measured is said, never drawn
//! as a zero.
//!
//! A chart takes the keyboard: the arrows, Home and End mark a reading on both charts, `t`
//! shows the readings as a table ([`crate::state::UsageUi`]).
//!
//! Once the user picked the Prometheus of the context, the charts have a period and go back
//! in time ([`crate::usage_history`], the parts of [`super::usage_history`]).
//!
//! The charts are drawn in a frame of 1000 by 100 stretched to its place, so they need no
//! width: the lines keep their thickness (`vector-effect` in `assets/app.css`), and
//! everything that must not stretch is HTML over them.

use std::fmt::Write as _;

use dioxus::prelude::*;
use kd_api::overview::OverviewRange;
use kd_api::time::{DurationMillis, UnixMillis};
use kd_api::usage::{HISTORY_MS, Meter, Meters, Resource, Usage, UsageState};
use kd_api::usage_history::{HistoryPoint, step_ms};
use kd_api::view::SortColumn;
use kd_api::{Kind, ObjectKey};
use kd_catalog::usage::keys;
use kd_catalog::{Catalog, room};

use super::View;
use super::usage_history::{self as past, Past};
use crate::keys::{KeyInput, KeyName};
use crate::usage_history::Series;

/// The width of a bar in a list, and the gap before it (`.use-bar` in `assets/app.css`).
const BAR_WIDTH: f64 = 40.0;
const BAR_GAP: f64 = 8.0;

/// The frame a chart is drawn in.
pub(super) const FRAME: (f64, f64) = (1_000.0, 100.0);

/// The times a chart can cover: the shortest that holds every reading, so that the curve of
/// an app just opened is not a stain at the end of an hour.
const SPANS: [DurationMillis; 4] = [5 * 60_000, 15 * 60_000, 30 * 60_000, HISTORY_MS];

/// A line is drawn in the frame of a chart that goes back in time up to this many times the
/// top of its curve.
const OVER_THE_CURVE: u32 = 3;

/// What the end of a bar is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Top {
    /// The limits of the containers.
    Limit,
    /// What a Node offers.
    Allocatable,
}

// ------------------------------------------------------------------ numbers

/// An amount of memory, in the unit that keeps two or three digits: "812 Mi", "15,6 Gi".
pub fn memory(catalog: &Catalog, mib: u64) -> String {
    let (value, unit) = in_unit(mib);
    let text = if value < 100.0 && unit != "Mi" {
        catalog.percent_number(value)
    } else {
        catalog.count(value.round() as u64)
    };
    format!("{text}\u{a0}{unit}")
}

/// `mib` in the unit it is written in.
pub fn in_unit(mib: u64) -> (f64, &'static str) {
    match mib {
        0..1_024 => (mib as f64, "Mi"),
        1_024..1_048_576 => (mib as f64 / 1_024.0, "Gi"),
        _ => (mib as f64 / 1_048_576.0, "Ti"),
    }
}

/// An amount as a column shows it, under a header that names it: "120m", "1,5", "812 Mi".
pub(super) fn short(catalog: &Catalog, resource: Resource, amount: u32) -> String {
    match resource {
        Resource::Cpu if amount < 1_000 => format!("{amount}m"),
        Resource::Cpu => cores(catalog, amount),
        Resource::Memory => memory(catalog, u64::from(amount)),
    }
}

/// Cores with their first decimal under ten: "1,5", "12".
fn cores(catalog: &Catalog, milli: u32) -> String {
    let value = f64::from(milli) / 1_000.0;
    if milli < 10_000 {
        catalog.percent_number(value)
    } else {
        catalog.count(value.round() as u64)
    }
}

/// `value` rounded as it is written: with its first decimal under ten. The words around a
/// number agree with this one.
pub fn written(value: f64) -> f64 {
    if value < 10.0 {
        (value * 10.0).round() / 10.0
    } else {
        value.round()
    }
}

/// An amount in a sentence: "120m", "1,5 cœur", "812 Mi".
pub(crate) fn full(catalog: &Catalog, resource: Resource, amount: u32) -> String {
    match resource {
        Resource::Cpu if amount >= 1_000 => catalog.text_amount(
            room::keys::CORES,
            written(f64::from(amount) / 1_000.0),
            &[("value", &cores(catalog, amount))],
        ),
        _ => short(catalog, resource, amount),
    }
}

/// `amount` of `whole` in percent, without a decimal that says nothing.
fn share(catalog: &Catalog, amount: u32, whole: u32) -> String {
    let percent = f64::from(amount) * 100.0 / f64::from(whole.max(1));
    catalog.percent(if percent < 1.0 {
        percent
    } else {
        percent.round()
    })
}

/// "CPU", "Memory".
fn name(catalog: &Catalog, resource: Resource) -> String {
    catalog.column(match resource {
        Resource::Cpu => SortColumn::Cpu,
        Resource::Memory => SortColumn::Memory,
    })
}

/// One number with its name: "Demandé : 100m".
fn part(catalog: &Catalog, key: &str, value: &str) -> String {
    catalog.text_with(
        keys::PART,
        &[("name", &catalog.text(key)), ("value", value)],
    )
}

/// The three numbers of a meter, for the tooltip of its bar and for who does not see it:
/// "Utilisé : 120m, Demandé : 100m, Limite : 500m".
fn say(catalog: &Catalog, resource: Resource, meter: &Meter, top: Top) -> String {
    let used = meter.used.map_or_else(
        || catalog.text(keys::NOT_MEASURED),
        |used| full(catalog, resource, used),
    );
    let used = part(catalog, keys::USED, &used);
    format!("{used}, {}", say_asked(catalog, resource, meter, top))
}

/// What is asked for and the limit: "Demandé : 100m, Limite : 500m".
fn say_asked(catalog: &Catalog, resource: Resource, meter: &Meter, top: Top) -> String {
    let text = |amount: u32| full(catalog, resource, amount);
    let mut parts = Vec::new();
    if let Some(request) = meter.request {
        parts.push(part(catalog, keys::REQUESTED, &text(request)));
    }
    parts.push(match (meter.limit, top) {
        (Some(limit), Top::Limit) => part(catalog, keys::LIMIT, &text(limit)),
        (Some(limit), Top::Allocatable) => part(catalog, keys::ALLOCATABLE, &text(limit)),
        (None, _) => catalog.text(keys::NO_LIMIT),
    });
    parts.join(", ")
}

/// Whether the meter must be seen: a container near its limit. A Node near what it offers
/// is only busy.
fn is_hot(meter: &Meter, top: Top) -> bool {
    top == Top::Limit && meter.is_near_limit()
}

// ------------------------------------------------------------------ bars

/// The bar of a meter. Only its place when nothing was measured, or when nothing is asked
/// for nor limited: there is nothing to compare with, and a full bar would be a lie.
fn bar(meter: &Meter, top: Top) -> Element {
    let compared = [meter.request, meter.limit]
        .into_iter()
        .flatten()
        .any(|amount| amount > 0);
    let Some(used) = meter.used.filter(|_| compared) else {
        return rsx! {
            span { class: "use-bar none", "aria-hidden": "true" }
        };
    };
    let class = if is_hot(meter, top) {
        "use-bar hot"
    } else {
        "use-bar"
    };
    let percent = |amount: u32| meter.share(amount) * 100.0;
    let used = percent(used);
    let request = meter.request.filter(|request| *request > 0).map(percent);
    rsx! {
        span { class: class, "aria-hidden": "true",
            i { width: "{used:.1}%" }
            if let Some(request) = request {
                u { left: "{request:.1}%" }
            }
        }
    }
}

/// The cell of a list: what is used, then its bar.
pub fn cell(catalog: &Catalog, resource: Resource, meter: &Meter, top: Top) -> Element {
    let say = say(catalog, resource, meter, top);
    let class = if is_hot(meter, top) {
        "cell num use hot"
    } else {
        "cell num use"
    };
    let value = value(catalog, resource, meter);
    rsx! {
        div { key: "{resource:?}", class: class, role: "gridcell", title: "{say}",
            span { "{value}" }
            {bar(meter, top)}
        }
    }
}

/// What is used, "–" when it was not measured.
fn value(catalog: &Catalog, resource: Resource, meter: &Meter) -> String {
    meter
        .used
        .map_or_else(|| "–".to_string(), |used| short(catalog, resource, used))
}

/// The room [`cell`] wants.
pub fn cell_width(catalog: &Catalog, resource: Resource, meter: &Meter) -> f64 {
    crate::table::cell_width(&value(catalog, resource, meter)) + BAR_GAP + BAR_WIDTH
}

/// The line of a container under its name: its CPU and its memory, each with its bar. Not
/// measured, what it asks for and may take is written: that needs no metrics-server. `None`
/// when nothing is known.
pub fn container(view: &View, pod: &ObjectKey, name: &str, asked: &Meters) -> Option<Element> {
    let catalog = view.catalog();
    let measured = view.frame.usage.pods.get(pod).and_then(|usage| {
        usage
            .containers
            .iter()
            .find(|container| container.name.as_ref() == name)
            .map(|container| container.meters)
    });
    let meters = measured.unwrap_or(*asked);
    if meters.is_empty() {
        return None;
    }
    let lines = Resource::ALL.into_iter().map(|resource| {
        let meter = meters.of(resource);
        let title = say(catalog, resource, meter, Top::Limit);
        let name = self::name(catalog, resource);
        let class = if is_hot(meter, Top::Limit) {
            "use-line hot"
        } else {
            "use-line"
        };
        if meter.used.is_none() {
            let asked = say_asked(catalog, resource, meter, Top::Limit);
            return rsx! {
                span { key: "{resource:?}", class: class, title: "{title}",
                    "{name} "
                    span { class: "of", "{asked}" }
                }
            };
        }
        let used = value(catalog, resource, meter);
        let end = match meter.limit {
            Some(limit) => format!("/ {}", full(catalog, resource, limit)),
            None => catalog.text(keys::NO_LIMIT),
        };
        rsx! {
            span { key: "{resource:?}", class: class, title: "{title}",
                span { class: "nm", "{name}" }
                {bar(meter, Top::Limit)}
                b { "{used}" }
                span { class: "of", "{end}" }
            }
        }
    });
    Some(rsx! {
        div { class: "use-lines", {lines} }
    })
}

// ------------------------------------------------------------------ the section of a detail

/// What a section is about.
#[derive(Debug, Clone, Copy)]
pub enum Subject<'a> {
    /// A Pod.
    Pod(&'a ObjectKey),
    /// A Node.
    Node(&'a str),
    /// A workload: its namespace, its kind and its name.
    Workload(&'a str, &'a str, &'a str),
}

impl<'a> Subject<'a> {
    /// The subject of the detail of `key`, a resource of the kind `kind_name`; `None` for the
    /// kinds that use nothing by themselves.
    pub fn of(key: &'a ObjectKey, kind_name: &'a str, api_version: &str) -> Option<Subject<'a>> {
        if matches!(key.kind, Kind::Pod) {
            return None;
        }
        match (api_version, kind_name) {
            ("v1", "Node") => Some(Subject::Node(&key.name)),
            ("apps/v1", "Deployment" | "ReplicaSet" | "StatefulSet" | "DaemonSet")
            | ("batch/v1", "Job") => Some(Subject::Workload(
                key.namespace.as_deref()?,
                kind_name,
                &key.name,
            )),
            _ => None,
        }
    }
}

/// "Consommation": the CPU and the memory of `subject` over the readings of the app, or
/// one sentence that says why there is nothing.
pub fn section(view: &View, subject: Subject<'_>) -> Element {
    let catalog = view.catalog();
    let snapshot = &view.frame.usage;
    let (usage, state, top) = match subject {
        Subject::Pod(key) => (
            snapshot.pods.get(key).cloned(),
            snapshot.pods_state,
            Top::Limit,
        ),
        Subject::Node(name) => (
            snapshot.nodes.get(name).cloned(),
            snapshot.nodes_state,
            Top::Allocatable,
        ),
        Subject::Workload(namespace, kind, name) => (
            snapshot.workload(namespace, kind, name).cloned(),
            snapshot.pods_state,
            Top::Limit,
        ),
    };
    let usage = usage.filter(|usage| !usage.points.is_empty());
    let past = past::of(view);
    let drawn = Drawn::of(view, usage.as_deref(), past.as_ref());
    // The past says enough: what metrics-server does not know is only the present then.
    let covered = past.as_ref().is_some_and(Past::shows);
    let note = match state {
        UsageState::Waiting if !covered => Some(catalog.text(keys::WAITING)),
        UsageState::NotServed if !covered => Some(catalog.text(keys::NOT_SERVED)),
        UsageState::Forbidden => Some(catalog.text(keys::FORBIDDEN)),
        UsageState::Failed(code) => {
            Some(catalog.text_with(keys::FAILED, &[("code", code.as_str())]))
        }
        UsageState::Ready if usage.is_none() && !covered => Some(catalog.text(keys::NOTHING)),
        _ => None,
    };
    let sum = usage
        .as_ref()
        .filter(|usage| usage.pods > 0)
        .map(|usage| catalog.text_count(keys::SUM, u64::from(usage.pods), &[]));
    let chosen = view.ui.detail.as_ref().map(|detail| detail.usage);
    let chosen = chosen.unwrap_or_default();
    let link = drawn.is_some().then(|| table_link(view, chosen.table));
    let link = match (&past, link) {
        (Some(past), link) => Some(past::heading(view, past, link)),
        (None, link) => link,
    };
    let charts = drawn.map(|drawn| {
        if chosen.table {
            return table(view, &drawn, top);
        }
        let charts = Resource::ALL
            .into_iter()
            .map(|resource| chart(view, &drawn, resource, top, chosen.mark));
        let marked = drawn
            .series
            .points
            .iter()
            .find(|point| Some(point.at) == chosen.mark)
            .map(|point| say_reading(view, &drawn, point));
        rsx! {
            div { class: "use-charts", {charts} }
            p { class: "vh", role: "status", "aria-live": "polite", {marked} }
        }
    });
    let past_notes = past.as_ref().map(|past| past::notes(view, past));
    super::detail::section(
        catalog.text(keys::TITLE),
        link,
        rsx! {
            if let Some(charts) = charts {
                {charts}
            }
            if let Some(notes) = past_notes {
                {notes}
            }
            if let Some(note) = note {
                p { class: "muted use-note", role: "status", "{note}" }
            }
            if let Some(sum) = sum {
                p { class: "muted use-note", "{sum}" }
            }
        },
    )
}

/// What the two charts draw.
struct Drawn {
    /// What the object uses now, asks for and may take. `None`: metrics-server said nothing
    /// of it, so neither its request nor its limit is known here.
    meters: Option<Meters>,
    /// The points.
    series: Series,
    /// The time they cover.
    window: Window,
    /// The period picked, when the charts go back in time.
    range: Option<OverviewRange>,
}

impl Drawn {
    /// The readings of `usage`, after what Prometheus kept when it is there or on its way.
    /// `None`: there is nothing to draw.
    fn of(view: &View, usage: Option<&Usage>, past: Option<&Past>) -> Option<Drawn> {
        let snapshot = &view.frame.usage;
        let now = view.frame.now;
        let readings = usage.map_or(&[][..], |usage| &usage.points);
        let meters = usage.map(|usage| usage.meters);
        if let Some(past) = past.filter(|past| past.shows() || past.is_reading()) {
            let range = past.asked.range;
            let window = Window::over(range, readings.last().map(|last| last.at), now);
            let step = step_ms(range);
            return Some(Drawn {
                meters,
                series: Series::joined(past.history(), window.from, step, readings, snapshot),
                window,
                range: Some(range),
            });
        }
        let first = readings.first()?;
        let last = readings.last().unwrap_or(first);
        Some(Drawn {
            meters,
            series: Series::live(readings, snapshot),
            window: Window::of(first.at, last.at, now),
            range: None,
        })
    }

    /// When a point was measured: with its day over a long period.
    fn time(&self, view: &View, at: UnixMillis) -> String {
        time_of(view, self.range, at)
    }
}

/// When a point of a chart over `range` was measured: with its day over a long period.
pub(super) fn time_of(view: &View, range: Option<OverviewRange>, at: UnixMillis) -> String {
    match range {
        Some(OverviewRange::Day | OverviewRange::Week) => {
            view.catalog().date_time(at, view.frame.now)
        }
        _ => view.catalog().time(at),
    }
}

/// "08:46, CPU : 230m, Mémoire : 512 Mi".
fn say_reading(view: &View, drawn: &Drawn, point: &HistoryPoint) -> String {
    let catalog = view.catalog();
    let parts = Resource::ALL.map(|resource| {
        let used = point.of(resource).map_or_else(
            || catalog.text(keys::NOT_MEASURED),
            |used| full(catalog, resource, used),
        );
        let name = name(catalog, resource);
        catalog.text_with(keys::PART, &[("name", &name), ("value", &used)])
    });
    format!("{}, {}", drawn.time(view, point.at), parts.join(", "))
}

/// "En tableau `T`", at the end of the title of the section.
pub(super) fn table_link(view: &View, open: bool) -> Element {
    let label = view.catalog().text(if open {
        room::keys::TABLE_CLOSE
    } else {
        room::keys::TABLE
    });
    let view = view.clone();
    rsx! {
        button {
            class: "lnk",
            r#type: "button",
            onclick: move |_| {
                view.update(|ui| {
                    if let Some(detail) = ui.detail.as_mut() {
                        detail.usage.table = !detail.usage.table;
                    }
                    Vec::new()
                });
            },
            "{label} "
            span { class: "kbd", "t" }
        }
    }
}

/// The readings as a table, the last one first, under what is asked for and the limit.
fn table(view: &View, drawn: &Drawn, top: Top) -> Element {
    let catalog = view.catalog();
    let meters = drawn.meters.unwrap_or_default();
    let line = |key: UnixMillis, name: String, amount: &dyn Fn(Resource) -> Option<u32>| {
        let cells = Resource::ALL.map(|resource| {
            amount(resource)
                .map_or_else(|| "–".to_string(), |amount| full(catalog, resource, amount))
        });
        rsx! {
            tr { key: "{key}",
                th { scope: "row", "{name}" }
                for (index , cell) in cells.iter().enumerate() {
                    td { key: "{index}", "{cell}" }
                }
            }
        }
    };
    let end = match top {
        Top::Limit => keys::LIMIT,
        Top::Allocatable => keys::ALLOCATABLE,
    };
    let asked = [
        line(-1, catalog.text(end), &|resource| meters.of(resource).limit),
        line(-2, catalog.text(keys::REQUESTED), &|resource| {
            meters.of(resource).request
        }),
    ];
    let readings = drawn.series.points.iter().rev().map(|point| {
        let time = match drawn.range {
            Some(_) => drawn.time(view, point.at),
            None => catalog.time_seconds(point.at),
        };
        line(point.at, time, &|resource| point.of(resource))
    });
    let time = catalog.text(room::keys::COL_TIME);
    let names = Resource::ALL.map(|resource| name(catalog, resource));
    rsx! {
        div { class: "use-table", tabindex: "0", role: "region", "aria-label": catalog.text(keys::TITLE),
            table {
                thead {
                    tr {
                        th { scope: "col", "{time}" }
                        for (index , name) in names.iter().enumerate() {
                            th { key: "{index}", scope: "col", "{name}" }
                        }
                    }
                }
                tbody {
                    {asked.into_iter()}
                    {readings}
                }
            }
        }
    }
}

/// Where a key moves the mark among `readings` (their times, the oldest first): the arrows
/// go from the last one when none is marked, Escape releases it. `None`: the key is not for
/// the chart.
fn moved(
    mark: Option<UnixMillis>,
    readings: &[UnixMillis],
    key: &KeyName,
) -> Option<Option<UnixMillis>> {
    let last = readings.len().checked_sub(1)?;
    // The hour goes on: a mark that left it stands on the first reading.
    let at = mark.map(|mark| readings.partition_point(|at| *at < mark).min(last));
    let to = match (key, at) {
        (KeyName::Escape, Some(_)) => return Some(None),
        (KeyName::ArrowLeft | KeyName::ArrowRight, None) | (KeyName::End, _) => last,
        (KeyName::ArrowLeft, Some(at)) => at.saturating_sub(1),
        (KeyName::ArrowRight, Some(at)) => (at + 1).min(last),
        (KeyName::Home, _) => 0,
        _ => return None,
    };
    Some(Some(readings[to]))
}

/// The keys of a chart that has the focus; the others go on to the window.
fn chart_key(view: &View, event: &KeyboardEvent, readings: &[UnixMillis]) {
    let input = KeyInput::from_dioxus(&event.key(), event.code(), event.modifiers());
    if input.command || input.alt || input.shift {
        return;
    }
    let mark = view
        .state
        .peek()
        .detail
        .as_ref()
        .and_then(|detail| detail.usage.mark);
    let Some(mark) = moved(mark, readings, &input.key) else {
        return;
    };
    event.prevent_default();
    event.stop_propagation();
    view.update(|ui| {
        if let Some(detail) = ui.detail.as_mut() {
            detail.usage.mark = mark;
        }
        Vec::new()
    });
}

/// The time a chart covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Window {
    pub(super) from: UnixMillis,
    pub(super) to: UnixMillis,
    /// When the readings begin.
    since: UnixMillis,
}

impl Window {
    /// The shortest of [`SPANS`] that holds the readings from `since` to `last`.
    fn of(since: UnixMillis, last: UnixMillis, now: UnixMillis) -> Window {
        // A reading can be a moment ahead of the clock of the frame.
        let to = last.max(now);
        let span = SPANS
            .into_iter()
            .find(|span| to - since <= *span)
            .unwrap_or(HISTORY_MS);
        Window {
            from: to - span,
            to,
            since,
        }
    }

    /// The whole of `range`, up to now. It moves by a tenth of the step of its points, not
    /// at each second: that would not be seen, and every point would be drawn again.
    pub(super) fn over(range: OverviewRange, last: Option<UnixMillis>, now: UnixMillis) -> Window {
        let beat = step_ms(range) / 10;
        let now = now - now.rem_euclid(beat);
        let to = last.map_or(now, |last| last.max(now));
        let from = to - range.span_ms();
        Window {
            from,
            to,
            since: from,
        }
    }

    /// Where `at` stands, from 0 to 1.
    fn share(&self, at: UnixMillis) -> f64 {
        let span = (self.to - self.from).max(1) as f64;
        ((at - self.from) as f64 / span).clamp(0.0, 1.0)
    }
}

/// The curve of one resource, in [`FRAME`].
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct Curve {
    /// The line: one stroke for each run of readings without a hole.
    line: String,
    /// The same, closed on the ground.
    area: String,
    /// The readings near the limit that are higher than their neighbours, in shares of the
    /// frame.
    near: Vec<(f64, f64)>,
}

/// The curve of `values` (when, how much) up to `max`; `hole` tells whether nothing was read
/// between two of them.
pub(super) fn curve(
    values: &[(UnixMillis, u32)],
    window: Window,
    max: f64,
    near: Option<f64>,
    hole: impl Fn(UnixMillis, UnixMillis) -> bool,
) -> Curve {
    let place = |(at, value): (UnixMillis, u32)| {
        let x = window.share(at);
        let y = 1.0 - (f64::from(value) / max.max(1.0)).min(1.0);
        (x, y)
    };
    let mut drawn = Curve::default();
    let mut start: Option<f64> = None;
    let mut last = 0.0;
    let ground = |drawn: &mut Curve, start: Option<f64>, last: f64| {
        if let Some(start) = start {
            let _ = write!(drawn.area, "L{last:.1} {0:.0}L{start:.1} {0:.0}Z", FRAME.1);
        }
    };
    for (index, value) in values.iter().enumerate() {
        let (x, y) = place(*value);
        let (left, high) = (x * FRAME.0, y * FRAME.1);
        let begins = index
            .checked_sub(1)
            .is_none_or(|before| hole(values[before].0, value.0));
        if begins {
            ground(&mut drawn, start, last);
            start = Some(left);
            // A reading alone is a dot: a line as long as its round ends.
            let _ = write!(drawn.line, "M{left:.1} {high:.1}h0.1");
            let _ = write!(drawn.area, "M{left:.1} {high:.1}");
        } else {
            let _ = write!(drawn.line, "L{left:.1} {high:.1}");
            let _ = write!(drawn.area, "L{left:.1} {high:.1}");
        }
        last = left;
        let side = |other: Option<usize>| {
            other
                .and_then(|other| values.get(other))
                .is_none_or(|other| other.1 <= value.1)
        };
        if near.is_some_and(|near| f64::from(value.1) >= near)
            && side(index.checked_sub(1))
            && side(Some(index + 1))
        {
            drawn.near.push((x, y));
        }
    }
    ground(&mut drawn, start, last);
    drawn
}

/// One reading under the pointer: its slice of the chart, its place in it and its text.
pub(super) struct Slice {
    /// When it was read.
    when: UnixMillis,
    left: f64,
    width: f64,
    /// The reading in the slice, from 0 to 1.
    at: f64,
    y: f64,
    text: String,
    /// The text goes to the left of the reading: it is near the right edge.
    flip: bool,
}

/// The slices of the readings: each goes half way to its neighbours.
pub(super) fn slices(
    values: &[(UnixMillis, u32)],
    window: Window,
    max: f64,
    text: impl Fn(UnixMillis, u32) -> String,
) -> Vec<Slice> {
    let x: Vec<f64> = values.iter().map(|(at, _)| window.share(*at)).collect();
    values
        .iter()
        .enumerate()
        .map(|(index, (at, value))| {
            let own = x[index];
            let left = index
                .checked_sub(1)
                .map_or(own - 0.02, |before| (x[before] + own) / 2.0);
            let right = x.get(index + 1).map_or(1.0, |after| (own + after) / 2.0);
            let left = left.max(0.0);
            let width = (right - left).max(0.001);
            Slice {
                when: *at,
                left,
                width,
                at: ((own - left) / width).clamp(0.0, 1.0),
                y: 1.0 - (f64::from(*value) / max.max(1.0)).min(1.0),
                text: text(*at, *value),
                flip: own > 0.5,
            }
        })
        .collect()
}

/// The chart of one resource: its name and what is used now, the curve against what is asked
/// for and the limit, then these two and what the use is of them.
fn chart(
    view: &View,
    drawn: &Drawn,
    resource: Resource,
    top: Top,
    mark: Option<UnixMillis>,
) -> Element {
    let catalog = view.catalog();
    let window = drawn.window;
    let meters = drawn.meters.unwrap_or_default();
    let meter = meters.of(resource);
    let mut values = drawn.series.values(resource);
    values.retain(|(at, _)| *at >= window.from);
    let peak = values.iter().copied().max_by_key(|(_, value)| *value);
    // Back in time the shape comes first: a limit far over the curve stays out of the
    // frame, and the legend says so.
    let held = |amount: Option<u32>| match (drawn.range, amount, peak) {
        (Some(_), Some(amount), Some((_, peak))) => amount <= peak.saturating_mul(OVER_THE_CURVE),
        _ => true,
    };
    let limit_held = held(meter.limit);
    let request_held = held(meter.request);
    let highest = [
        meter.limit.filter(|_| limit_held),
        meter.request.filter(|_| request_held),
        peak.map(|(_, value)| value),
    ]
    .into_iter()
    .flatten()
    .max()
    .unwrap_or(0);
    // Some air over the highest line.
    let max = f64::from(highest.max(1)) * 1.08;
    let hot = is_hot(meter, top);
    let near = meter
        .limit
        .filter(|limit| *limit > 0 && top == Top::Limit)
        .map(|limit| f64::from(limit) * kd_api::usage::NEAR_LIMIT_PERCENT as f64 / 100.0);
    let curve = curve(&values, window, max, near, |first, second| {
        drawn.series.is_hole(first, second)
    });
    let level = |amount: Option<u32>| {
        amount
            .filter(|amount| *amount > 0)
            .map(|amount| (1.0 - f64::from(amount) / max) * FRAME.1)
    };
    let limit_y = level(meter.limit.filter(|_| limit_held));
    let request_y = level(meter.request.filter(|_| request_held));
    let above = catalog.text(kd_catalog::usage_history::keys::ABOVE);
    let text = |amount: u32| full(catalog, resource, amount);
    let title = name(catalog, resource);
    let used = meter
        .used
        .map_or_else(|| catalog.text(keys::NOT_MEASURED), text);
    let mut spoken = vec![say(catalog, resource, meter, top)];
    if let Some((at, value)) = peak {
        spoken.push(catalog.text_with(
            keys::PEAK,
            &[("value", &text(value)), ("time", &drawn.time(view, at))],
        ));
    }
    let spoken = catalog.text_with(
        keys::PART,
        &[("name", &title), ("value", &spoken.join(". "))],
    );
    // What the use is of the limit; without one, of what is asked for.
    let of = match (meter.used, meter.limit, meter.request) {
        (Some(used), Some(limit), _) if limit > 0 => {
            let key = match top {
                Top::Limit => keys::OF_LIMIT,
                Top::Allocatable => keys::OF_ALLOCATABLE,
            };
            Some((key, share(catalog, used, limit)))
        }
        (Some(used), None, Some(request)) if request > 0 => {
            Some((keys::OF_REQUESTED, share(catalog, used, request)))
        }
        _ => None,
    }
    .map(|(key, share)| catalog.text_with(key, &[("share", &share)]));
    let request = meter.request.map(|request| {
        let name = catalog.text(keys::REQUESTED);
        (name, text(request))
    });
    let limit = match (meter.limit, top) {
        (Some(limit), Top::Limit) => Some((catalog.text(keys::LIMIT), text(limit))),
        (Some(limit), Top::Allocatable) => Some((catalog.text(keys::ALLOCATABLE), text(limit))),
        // Not known is not "no limit".
        (None, _) if drawn.meters.is_none() => None,
        (None, _) => Some((catalog.text(keys::NO_LIMIT), String::new())),
    };
    let has_limit = meter.limit.is_some();
    let axis = drawn
        .range
        .map(|range| past::axis(view, range, window.from, window.to));
    let times = times(view, window, axis.as_deref());
    // Over a long time, how high it went is what sets a request and a limit.
    let highest = drawn.range.and(peak).map(|(at, value)| {
        let name = catalog.text(kd_catalog::usage_history::keys::PEAK);
        (name, format!("{} · {}", text(value), drawn.time(view, at)))
    });
    let slices = slices(&values, window, max, |at, value| {
        format!("{} · {}", drawn.time(view, at), text(value))
    });
    let plot = Plot {
        spoken,
        window,
        axis: axis.as_deref(),
        curve,
        limit_y,
        request_y,
        slices,
        mark,
    }
    .draw(view);
    let class = match (drawn.range.is_some(), hot) {
        (true, true) => "use-chart past hot",
        (true, false) => "use-chart past",
        (false, true) => "use-chart hot",
        (false, false) => "use-chart",
    };
    rsx! {
        div { key: "{resource:?}", class: class,
            div { class: "head",
                span { class: "nm", "{title}" }
                b { "{used}" }
                if let Some(of) = of {
                    span { class: "of", "{of}" }
                }
            }
            {plot}
            {times}
            div { class: "legend",
                if let Some((name, value)) = request {
                    span {
                        i { class: "k-request" }
                        "{name} "
                        b { "{value}" }
                        if !request_held {
                            span { class: "above", title: "{above}", "↑" }
                        }
                    }
                }
                if let Some((name, value)) = limit {
                    span {
                        if has_limit {
                            i { class: "k-limit" }
                        }
                        "{name} "
                        b { "{value}" }
                        if !limit_held {
                            span { class: "above", title: "{above}", "↑" }
                        }
                    }
                }
                if let Some((name, value)) = highest {
                    span {
                        "{name} "
                        b { "{value}" }
                    }
                }
            }
        }
    }
}

/// The frame of a chart, with all that is drawn in it.
pub(super) struct Plot<'a> {
    /// What it says to who does not see it.
    pub(super) spoken: String,
    /// The time it covers.
    pub(super) window: Window,
    /// The marks of its axis.
    pub(super) axis: Option<&'a [past::Tick]>,
    /// Its curve.
    pub(super) curve: Curve,
    /// Where the solid line stands, in [`FRAME`].
    pub(super) limit_y: Option<f64>,
    /// Where the dashed line stands.
    pub(super) request_y: Option<f64>,
    /// Its readings, under the pointer.
    pub(super) slices: Vec<Slice>,
    /// The reading marked by the keyboard.
    pub(super) mark: Option<UnixMillis>,
}

impl Plot<'_> {
    pub(super) fn draw(self, view: &View) -> Element {
        let Plot {
            spoken,
            window,
            axis,
            curve,
            limit_y,
            request_y,
            slices,
            mark,
        } = self;
        let grid: String = axis
            .iter()
            .copied()
            .flatten()
            .fold(String::new(), |mut grid, tick| {
                let _ = write!(grid, "M{:.1} 0V100", tick.share * FRAME.0);
                grid
            });
        // Where the readings begin, when it is not the edge.
        let begins = Some(window.share(window.since) * 100.0).filter(|begins| *begins > 3.0);
        let near = curve.near.into_iter().map(|(x, y)| {
            let (x, y) = (x * 100.0, y * 100.0);
            rsx! {
                i { key: "{x:.2}", class: "near", left: "{x:.2}%", top: "{y:.2}%" }
            }
        });
        let readings: Vec<UnixMillis> = slices.iter().map(|slice| slice.when).collect();
        let slices = slices.into_iter().map(|slice| {
            let class = if slice.flip { "at flip" } else { "at" };
            let marked = mark == Some(slice.when);
            rsx! {
                div {
                    key: "{slice.when}",
                    class: if marked { "slice on" } else { "slice" },
                    left: "{slice.left * 100.0:.3}%",
                    width: "{slice.width * 100.0:.3}%",
                    span { class: class, left: "{slice.at * 100.0:.1}%",
                        i { top: "{slice.y * 100.0:.2}%" }
                        b { "{slice.text}" }
                    }
                }
            }
        });
        let key_view = view.clone();
        rsx! {
            div {
                class: "plot",
                role: "img",
                tabindex: "0",
                "aria-label": "{spoken}",
                onkeydown: move |event: KeyboardEvent| chart_key(&key_view, &event, &readings),
                svg {
                    view_box: "0 0 1000 100",
                    "preserveAspectRatio": "none",
                    "aria-hidden": "true",
                    if let Some(begins) = begins {
                        path { class: "begin", d: "M{begins * 10.0:.1} 0V100" }
                    }
                    if !grid.is_empty() {
                        path { class: "grid", d: "{grid}" }
                    }
                    path { class: "area", d: "{curve.area}" }
                    if let Some(y) = limit_y {
                        path { class: "limit", d: "M0 {y:.1}H1000" }
                    }
                    if let Some(y) = request_y {
                        path { class: "request", d: "M0 {y:.1}H1000" }
                    }
                    path { class: "line", d: "{curve.line}" }
                }
                {near}
                {slices}
            }
        }
    }
}

/// The line under a chart: the marks of its `axis`, or when the readings began; then now.
pub(super) fn times(view: &View, window: Window, axis: Option<&[past::Tick]>) -> Element {
    let catalog = view.catalog();
    let now = catalog.time(window.to);
    let Some(axis) = axis else {
        let since = catalog.text_with(keys::SINCE, &[("time", &catalog.time(window.since))]);
        return rsx! {
            div { class: "times",
                span { "{since}" }
                span { "{now}" }
            }
        };
    };
    let marks = axis.iter().filter_map(|tick| {
        let label = tick.label.as_ref()?;
        let left = tick.share * 100.0;
        // The first ones would leave the chart on the left.
        let class = if tick.share < 0.04 {
            "mark first"
        } else {
            "mark"
        };
        Some(rsx! {
            span { key: "{left:.2}", class: class, left: "{left:.2}%", "{label}" }
        })
    });
    rsx! {
        div { class: "times axis",
            {marks}
            span { class: "now", "{now}" }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: Window = Window {
        from: 0,
        to: 1_000,
        since: 0,
    };

    #[test]
    fn amounts_keep_the_units_people_read() {
        let catalog = Catalog::french_utc();
        let cpu = |amount| short(&catalog, Resource::Cpu, amount);
        assert_eq!((cpu(0), cpu(120)), ("0m".into(), "120m".into()));
        assert_eq!((cpu(1_500), cpu(12_400)), ("1,5".into(), "12".into()));
        assert_eq!(full(&catalog, Resource::Cpu, 1_500), "1,5 cœur");
        let memory = |amount| short(&catalog, Resource::Memory, amount);
        assert_eq!(memory(5), "5\u{a0}Mi");
        assert_eq!(memory(1_536), "1,5\u{a0}Gi");
        assert_eq!(memory(15_983), "15,6\u{a0}Gi");
        assert_eq!(
            (memory(16_384), memory(128_000)),
            ("16\u{a0}Gi".into(), "125\u{a0}Gi".into())
        );
    }

    /// The word after the cores agrees with the number that is written.
    #[test]
    fn a_core_and_a_half_is_plural_where_the_language_says_so() {
        let words = |locale| {
            let catalog = Catalog::french_utc().with_locale(locale);
            [1_000, 1_500, 1_960].map(|amount| full(&catalog, Resource::Cpu, amount))
        };
        assert_eq!(
            words(kd_catalog::Locale::Fr),
            ["1 cœur", "1,5 cœur", "2 cœurs"]
        );
        assert_eq!(
            words(kd_catalog::Locale::En),
            ["1 core", "1.5 cores", "2 cores"]
        );
    }

    #[test]
    fn a_tooltip_says_the_three_numbers() {
        let catalog = Catalog::french_utc();
        let meter = Meter {
            used: Some(120),
            request: Some(100),
            limit: None,
        };
        assert_eq!(
            say(&catalog, Resource::Cpu, &meter, Top::Limit),
            "Utilisé\u{a0}: 120m, Demandé\u{a0}: 100m, sans limite"
        );
    }

    #[test]
    fn a_hole_breaks_the_line_and_a_reading_alone_is_a_dot() {
        let values = [(0, 50), (100, 100), (900, 0)];
        let drawn = curve(&values, WINDOW, 100.0, Some(90.0), |first, second| {
            second - first > 250
        });
        assert_eq!(drawn.line, "M0.0 50.0h0.1L100.0 0.0M900.0 100.0h0.1");
        assert_eq!(
            drawn.area,
            "M0.0 50.0L100.0 0.0L100.0 100L0.0 100ZM900.0 100.0L900.0 100L900.0 100Z"
        );
        assert_eq!(drawn.near, [(0.1, 0.0)]);
    }

    #[test]
    fn the_arrows_mark_a_reading_and_escape_releases_it() {
        let readings = [100, 200, 300];
        let moved = |mark, key: KeyName| moved(mark, &readings, &key);
        assert_eq!(moved(None, KeyName::ArrowLeft), Some(Some(300)));
        assert_eq!(moved(Some(300), KeyName::ArrowLeft), Some(Some(200)));
        assert_eq!(moved(Some(300), KeyName::ArrowRight), Some(Some(300)));
        assert_eq!(moved(Some(200), KeyName::Home), Some(Some(100)));
        assert_eq!(moved(Some(20), KeyName::ArrowRight), Some(Some(200)));
        assert_eq!(moved(Some(200), KeyName::Escape), Some(None));
        // Nothing to release: Escape closes the drawer, as everywhere else.
        assert_eq!(moved(None, KeyName::Escape), None);
        assert_eq!(moved(None, KeyName::Enter), None);
    }

    #[test]
    fn a_chart_covers_the_shortest_time_that_holds_the_readings() {
        let window = Window::of(0, 6 * 60_000, 6 * 60_000);
        assert_eq!(window.to - window.from, 15 * 60_000);
        assert_eq!(window.since, 0);
    }
}
