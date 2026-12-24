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
//! The charts are drawn in a frame of 1000 by 100 stretched to its place, so they need no
//! width: the lines keep their thickness (`vector-effect` in `assets/app.css`), and
//! everything that must not stretch is HTML over them.

use std::fmt::Write as _;

use dioxus::prelude::*;
use kd_api::time::{DurationMillis, UnixMillis};
use kd_api::usage::{HISTORY_MS, Meter, Meters, Resource, Usage, UsagePoint, UsageState};
use kd_api::view::SortColumn;
use kd_api::{Kind, ObjectKey};
use kd_catalog::usage::keys;
use kd_catalog::{Catalog, room};

use super::View;
use crate::keys::{KeyInput, KeyName};

/// The width of a bar in a list, and the gap before it (`.use-bar` in `assets/app.css`).
const BAR_WIDTH: f64 = 40.0;
const BAR_GAP: f64 = 8.0;

/// The frame a chart is drawn in.
const FRAME: (f64, f64) = (1_000.0, 100.0);

/// The times a chart can cover: the shortest that holds every reading, so that the curve of
/// an app just opened is not a stain at the end of an hour.
const SPANS: [DurationMillis; 4] = [5 * 60_000, 15 * 60_000, 30 * 60_000, HISTORY_MS];

/// What the end of a bar is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Top {
    /// The limits of the containers.
    Limit,
    /// What a Node offers.
    Allocatable,
}

// ------------------------------------------------------------------ numbers

/// An amount of memory, in the unit that keeps two or three digits: "812 Mi", "11 Ti".
pub fn memory(catalog: &Catalog, mib: u64) -> String {
    let (value, unit) = in_unit(mib);
    let text = if value < 10.0 && unit != "Mi" {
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
fn short(catalog: &Catalog, resource: Resource, amount: u32) -> String {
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

/// An amount in a sentence: "120m", "1,5 cœur", "812 Mi".
fn full(catalog: &Catalog, resource: Resource, amount: u32) -> String {
    match resource {
        Resource::Cpu if amount >= 1_000 => catalog.text_count(
            room::keys::CORES,
            u64::from(amount / 1_000),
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
        div { key: "{resource:?}", class: class, title: "{say}",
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
    let note = match state {
        UsageState::Waiting => Some(catalog.text(keys::WAITING)),
        UsageState::NotServed => Some(catalog.text(keys::NOT_SERVED)),
        UsageState::Forbidden => Some(catalog.text(keys::FORBIDDEN)),
        UsageState::Failed(code) => {
            Some(catalog.text_with(keys::FAILED, &[("code", code.as_str())]))
        }
        UsageState::Ready if usage.is_none() => Some(catalog.text(keys::NOTHING)),
        UsageState::Ready => None,
    };
    let sum = usage
        .as_ref()
        .filter(|usage| usage.pods > 0)
        .map(|usage| catalog.text_count(keys::SUM, u64::from(usage.pods), &[]));
    let chosen = view.ui.detail.as_ref().map(|detail| detail.usage);
    let chosen = chosen.unwrap_or_default();
    let link = usage.is_some().then(|| table_link(view, chosen.table));
    let charts = usage.map(|usage| {
        if chosen.table {
            return table(view, &usage, top);
        }
        let window = Window::of(&usage.points, view.frame.now);
        let charts = Resource::ALL
            .into_iter()
            .map(|resource| chart(view, &usage, resource, top, window, chosen.mark));
        let marked = usage
            .points
            .iter()
            .find(|point| Some(point.at) == chosen.mark)
            .map(|point| say_reading(catalog, point));
        rsx! {
            div { class: "use-charts", {charts} }
            p { class: "vh", role: "status", "aria-live": "polite", {marked} }
        }
    });
    super::detail::section(
        catalog.text(keys::TITLE),
        link,
        rsx! {
            if let Some(charts) = charts {
                {charts}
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

/// "08:46, CPU : 230m, Mémoire : 512 Mi".
fn say_reading(catalog: &Catalog, point: &UsagePoint) -> String {
    let parts = Resource::ALL.map(|resource| {
        let used = full(catalog, resource, point.used.of(resource));
        let name = name(catalog, resource);
        catalog.text_with(keys::PART, &[("name", &name), ("value", &used)])
    });
    format!("{}, {}", catalog.time(point.at), parts.join(", "))
}

/// "En tableau `T`", at the end of the title of the section.
fn table_link(view: &View, open: bool) -> Element {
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
fn table(view: &View, usage: &Usage, top: Top) -> Element {
    let catalog = view.catalog();
    let line = |name: String, amount: &dyn Fn(Resource) -> Option<u32>| {
        let cells = Resource::ALL.map(|resource| {
            amount(resource)
                .map_or_else(|| "–".to_string(), |amount| full(catalog, resource, amount))
        });
        rsx! {
            tr { key: "{name}",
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
        line(catalog.text(end), &|resource| {
            usage.meters.of(resource).limit
        }),
        line(catalog.text(keys::REQUESTED), &|resource| {
            usage.meters.of(resource).request
        }),
    ];
    let readings = usage.points.iter().rev().map(|point| {
        line(catalog.time_seconds(point.at), &|resource| {
            Some(point.used.of(resource))
        })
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
struct Window {
    from: UnixMillis,
    to: UnixMillis,
    /// When the readings begin.
    since: UnixMillis,
}

impl Window {
    fn of(points: &[UsagePoint], now: UnixMillis) -> Window {
        let since = points.first().map_or(now, |point| point.at);
        // A reading can be a moment ahead of the clock of the frame.
        let to = points.last().map_or(now, |point| point.at.max(now));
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

    /// Where `at` stands, from 0 to 1.
    fn share(&self, at: UnixMillis) -> f64 {
        let span = (self.to - self.from).max(1) as f64;
        ((at - self.from) as f64 / span).clamp(0.0, 1.0)
    }
}

/// The curve of one resource, in [`FRAME`].
#[derive(Debug, Clone, PartialEq, Default)]
struct Curve {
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
fn curve(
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
struct Slice {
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
fn slices(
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
    usage: &Usage,
    resource: Resource,
    top: Top,
    window: Window,
    mark: Option<UnixMillis>,
) -> Element {
    let catalog = view.catalog();
    let meter = usage.meters.of(resource);
    let values: Vec<(UnixMillis, u32)> = usage
        .points
        .iter()
        .filter(|point| point.at >= window.from)
        .map(|point| (point.at, point.used.of(resource)))
        .collect();
    let peak = values.iter().copied().max_by_key(|(_, value)| *value);
    let highest = [meter.limit, meter.request, peak.map(|(_, value)| value)]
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
    let snapshot = &view.frame.usage;
    let curve = curve(&values, window, max, near, |first, second| {
        snapshot.is_hole(first, second)
    });
    let level = |amount: Option<u32>| {
        amount
            .filter(|amount| *amount > 0)
            .map(|amount| (1.0 - f64::from(amount) / max) * FRAME.1)
    };
    let (limit_y, request_y) = (level(meter.limit), level(meter.request));
    let text = |amount: u32| full(catalog, resource, amount);
    let title = name(catalog, resource);
    let used = meter
        .used
        .map_or_else(|| catalog.text(keys::NOT_MEASURED), text);
    let mut spoken = vec![say(catalog, resource, meter, top)];
    if let Some((at, value)) = peak {
        spoken.push(catalog.text_with(
            keys::PEAK,
            &[("value", &text(value)), ("time", &catalog.time(at))],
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
        (Some(limit), Top::Limit) => (catalog.text(keys::LIMIT), text(limit)),
        (Some(limit), Top::Allocatable) => (catalog.text(keys::ALLOCATABLE), text(limit)),
        (None, _) => (catalog.text(keys::NO_LIMIT), String::new()),
    };
    let has_limit = meter.limit.is_some();
    let since = catalog.text_with(keys::SINCE, &[("time", &catalog.time(window.since))]);
    let now = catalog.time(window.to);
    // Where the readings begin, when it is not the edge.
    let begins = Some(window.share(window.since) * 100.0).filter(|begins| *begins > 3.0);
    let near = curve.near.into_iter().map(|(x, y)| {
        let (x, y) = (x * 100.0, y * 100.0);
        rsx! {
            i { key: "{x:.2}", class: "near", left: "{x:.2}%", top: "{y:.2}%" }
        }
    });
    let slices = slices(&values, window, max, |at, value| {
        format!("{} · {}", catalog.time(at), text(value))
    })
    .into_iter()
    .map(|slice| {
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
    let readings: Vec<UnixMillis> = values.iter().map(|(at, _)| *at).collect();
    let key_view = view.clone();
    rsx! {
        div { key: "{resource:?}", class: if hot { "use-chart hot" } else { "use-chart" },
            div { class: "head",
                span { class: "nm", "{title}" }
                b { "{used}" }
                if let Some(of) = of {
                    span { class: "of", "{of}" }
                }
            }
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
            div { class: "times",
                span { "{since}" }
                span { "{now}" }
            }
            div { class: "legend",
                if let Some((name, value)) = request {
                    span {
                        i { class: "k-request" }
                        "{name} "
                        b { "{value}" }
                    }
                }
                span {
                    if has_limit {
                        i { class: "k-limit" }
                    }
                    "{limit.0} "
                    b { "{limit.1}" }
                }
            }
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
        let point = |at| UsagePoint {
            at,
            used: Default::default(),
        };
        let window = Window::of(&[point(0), point(6 * 60_000)], 6 * 60_000);
        assert_eq!(window.to - window.from, 15 * 60_000);
        assert_eq!(window.since, 0);
    }
}
