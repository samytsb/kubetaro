//! How full the volumes of the claims are (M19 to M25 of `docs/behaviour.md`), drawn:
//!
//! - in their list, a cell with the amounts, the share and a thin bar ([`cell`]), the time left
//!   ([`soon_cell`]), and one quiet word over the list when there is nothing to show
//!   ([`list_word`]);
//! - in the detail of a claim, its first section ([`section`]): the share now, in how long it is
//!   full, and the curve against the size. The chart is the one of the CPU and memory
//!   ([`super::usage`]), with its periods, its keyboard and its table.
//!
//! From 90 % on the share is written in the colour of a warning and in a heavier face. Nothing is
//! drawn after the present: the estimate is words ([`crate::volume_words`]).

use dioxus::prelude::*;
use kd_api::ObjectKey;
use kd_api::codes::{Code, Params};
use kd_api::overview::OverviewRange;
use kd_api::time::UnixMillis;
use kd_api::usage_history::VolumePoint;
use kd_api::view::SortColumn;
use kd_api::volume_usage::{Filled, VolumeLimit, VolumeMeter, VolumeUse, VolumesState};
use kd_catalog::usage::keys as usage_keys;
use kd_catalog::usage_history::keys as history_keys;
use kd_catalog::volume_fill::keys;
use kd_catalog::{Catalog, room};

use super::View;
use super::protected::reason_text;
use super::usage::{FRAME, Plot, Window, curve, slices, table_link, time_of, times};
use super::usage_history::{self as past, Past};
use crate::volume_words as words;

/// The parts of a cell (`.vol-cell` in `assets/volumes.css`): the gap between two, the least room
/// of the share, and the bar.
const CELL_GAP: f64 = 10.0;
const SHARE_WIDTH: f64 = 38.0;
const BAR_WIDTH: f64 = 40.0;

/// How finely a curve is drawn: its amounts are counted in so many parts of its highest line.
const GRAIN: u64 = 1_000_000;

// ------------------------------------------------------------------ the list

/// What a cell of the list says: the amounts, and the share when there is an end.
fn cell_texts(catalog: &Catalog, volume: Option<&VolumeUse>) -> (String, Option<(String, Filled)>) {
    let Some(meter) = volume.and_then(VolumeUse::meter) else {
        return ("–".to_string(), None);
    };
    match meter.fullest() {
        Some((limit, filled)) => (
            words::amounts(catalog, limit, &filled),
            Some((words::share(catalog, &filled), filled)),
        ),
        None => (words::amount(catalog, VolumeLimit::Bytes, meter.used), None),
    }
}

/// The cell of the list: what is used of what size, the share, then its bar. Only the place of
/// the bar when there is nothing to draw.
pub fn cell(catalog: &Catalog, volume: Option<&VolumeUse>) -> Element {
    let title = volume.map(|volume| words::say(catalog, volume));
    let (amounts, share) = cell_texts(catalog, volume);
    let near = is_near(volume);
    let class = if near {
        "cell num use vol-cell near"
    } else {
        "cell num use vol-cell"
    };
    let bar = if near { "use-bar vol-near" } else { "use-bar" };
    rsx! {
        div { class: class, role: "gridcell", title: title,
            span { class: "of", "{amounts}" }
            if let Some((share, filled)) = share {
                b { "{share}" }
                span { class: bar, "aria-hidden": "true",
                    i { width: "{f64::from(filled.permille()) / 10.0:.1}%" }
                }
            } else {
                span { class: "use-bar none", "aria-hidden": "true" }
            }
        }
    }
}

/// Whether the volume must be seen.
fn is_near(volume: Option<&VolumeUse>) -> bool {
    volume
        .and_then(VolumeUse::meter)
        .is_some_and(VolumeMeter::is_nearly_full)
}

/// The room [`cell`] wants.
pub fn cell_width(catalog: &Catalog, volume: Option<&VolumeUse>) -> f64 {
    let (amounts, share) = cell_texts(catalog, volume);
    let share = share.map_or(0.0, |(share, _)| {
        crate::table::cell_width(&share).max(SHARE_WIDTH) + CELL_GAP
    });
    crate::table::cell_width(&amounts) + CELL_GAP + share + BAR_WIDTH
}

/// The cell of the time left: "≈ 3 jours", "–" without a date, with why in its tooltip.
pub fn soon_cell(catalog: &Catalog, volume: Option<&VolumeUse>) -> Element {
    let text = words::soon(catalog, volume);
    let title = volume.map(|volume| {
        let forecast = volume.meter().and_then(|meter| meter.forecast);
        forecast.map_or_else(
            || words::say(catalog, volume),
            |forecast| words::when(catalog, &forecast),
        )
    });
    rsx! {
        div { class: "cell num vol-soon", role: "gridcell", title: title,
            span { "{text}" }
        }
    }
}

/// The word over the list of the claims that has no number, or an old one: a Prometheus gives
/// them, or the one picked does not. It opens the setting.
pub fn list_word(view: &View) -> Element {
    let catalog = view.catalog();
    let state = view.data.volumes.as_ref().map(|data| &data.state);
    let (word, title) = match (&view.ui.prometheus, state) {
        (None, _) => (keys::PICK, None),
        (Some(_), Some(VolumesState::Failed { code, params })) => {
            (keys::WORD_FAILED, Some(reason_text(view, *code, params)))
        }
        (
            Some(_),
            Some(VolumesState::Read {
                none_measured: true,
                ..
            }),
        ) => (keys::WORD_NONE, Some(catalog.text(keys::NO_MEASURE))),
        _ => return rsx! {},
    };
    let name = catalog.text(keys::WORD);
    let word = catalog.text(word);
    let open_view = view.clone();
    rsx! {
        button {
            class: "vol-word",
            r#type: "button",
            title: title,
            "aria-haspopup": "dialog",
            onclick: move |_| open_view.update(crate::prometheus_setting::open),
            "{name} "
            span { class: "k", "{word}" }
        }
    }
}

// ------------------------------------------------------------------ the detail of a claim

/// "Occupation": how full the volume of the claim `key` is, in how long it is full, and how it
/// came there.
pub fn section(view: &View, key: &ObjectKey) -> Element {
    let catalog = view.catalog();
    let title = catalog.text(keys::TITLE);
    let Some(past) = past::of(view) else {
        return super::detail::section(title, None, no_prometheus(view));
    };
    let volumes = view.data.volumes.as_ref();
    let volume = volumes.and_then(|volumes| volumes.volume_of(key));
    let meter = volume.as_ref().and_then(VolumeUse::meter);
    let state = volumes.map(|volumes| &volumes.state);
    let present = match (state, meter) {
        (Some(VolumesState::Read { at, .. }), Some(meter)) => Some(VolumePoint {
            at: *at,
            used: meter.used,
        }),
        _ => None,
    };
    let step = past.history().map_or(1, |history| history.step);
    let points = crate::volume_usage::curve_points(past.history(), present);
    let chosen = view.ui.detail.as_ref().map(|detail| detail.usage);
    let chosen = chosen.unwrap_or_default();
    let link = (!points.is_empty()).then(|| table_link(view, chosen.table));
    let heading = heading(view, &past, link);
    let now = meter.map(|meter| now(catalog, meter));
    let drawn = Drawn {
        points,
        step,
        range: past.asked.range,
        meter,
    };
    let body = if chosen.table && !drawn.points.is_empty() {
        table(view, &drawn)
    } else {
        chart(view, &drawn, chosen.mark)
    };
    let marked = drawn
        .points
        .iter()
        .find(|point| Some(point.at) == chosen.mark)
        .map(|point| {
            format!(
                "{}, {}",
                drawn.time(view, point.at),
                drawn.reading(catalog, point.used)
            )
        });
    let notes = notes(view, &past, state, volume.as_ref());
    super::detail::section(
        title,
        Some(heading),
        rsx! {
            if let Some(now) = now {
                {now}
            }
            {body}
            p { class: "vh", role: "status", "aria-live": "polite", {marked} }
            {notes}
        },
    )
}

/// What stands there without a Prometheus: who knows, and the way to pick one.
fn no_prometheus(view: &View) -> Element {
    let catalog = view.catalog();
    let text = catalog.text(keys::PICK_DETAIL);
    let pick = catalog.text(keys::PICK);
    let open_view = view.clone();
    rsx! {
        p { class: "muted vol-none",
            "{text} "
            button {
                class: "vol-word",
                r#type: "button",
                "aria-haspopup": "dialog",
                onclick: move |_| open_view.update(crate::prometheus_setting::open),
                span { class: "k", "{pick}" }
            }
        }
    }
}

/// The end of the title: where the numbers come from, the period, then the link to the table.
fn heading(view: &View, past: &Past, table: Option<Element>) -> Element {
    let service = past.asked.prometheus.to_string();
    let hint = view
        .catalog()
        .text_with(keys::SOURCE_HINT, &[("service", &service)]);
    let open_view = view.clone();
    rsx! {
        button {
            class: "use-source",
            r#type: "button",
            title: "{hint}",
            "aria-haspopup": "dialog",
            onclick: move |_| open_view.update(crate::prometheus_setting::open),
            "{past::PROMETHEUS}"
        }
        {past::range_switch(view, past.asked.range)}
        if let Some(table) = table {
            {table}
        }
    }
}

/// The share now with its amounts, then in how long it is full.
fn now(catalog: &Catalog, meter: &VolumeMeter) -> Element {
    let share = meter
        .fullest()
        .map(|(_, filled)| words::share(catalog, &filled));
    let used = words::used(catalog, meter);
    let when = meter
        .forecast
        .map(|forecast| words::when(catalog, &forecast));
    let class = if meter.is_nearly_full() {
        "vol-now near"
    } else {
        "vol-now"
    };
    rsx! {
        p { class: class,
            if let Some(share) = share {
                b { "{share}" }
            }
            span { class: "of", "{used}" }
        }
        if let Some(when) = when {
            p { class: "vol-when", "{when}" }
        }
    }
}

/// What the chart draws.
struct Drawn<'a> {
    /// What was used, the oldest first.
    points: Vec<VolumePoint>,
    /// The time between two points.
    step: i64,
    /// The period.
    range: OverviewRange,
    /// What is measured now. `None`: its size is not known here.
    meter: Option<&'a VolumeMeter>,
}

impl Drawn<'_> {
    fn time(&self, view: &View, at: UnixMillis) -> String {
        time_of(view, Some(self.range), at)
    }

    /// "94,2 Gi (94 %)".
    fn reading(&self, catalog: &Catalog, used: u64) -> String {
        let amount = words::amount(catalog, VolumeLimit::Bytes, used);
        match self.share(catalog, used) {
            Some(share) => format!("{amount} ({share})"),
            None => amount,
        }
    }

    /// What `used` is of the size of now.
    fn share(&self, catalog: &Catalog, used: u64) -> Option<String> {
        let total = self.meter?.size?;
        Some(words::share(catalog, &Filled { used, total }))
    }
}

/// The curve against the size, then the size and the inodes. The curve is the one of the bytes:
/// when the inodes are what is told over it, it has a title of its own.
fn chart(view: &View, drawn: &Drawn<'_>, mark: Option<UnixMillis>) -> Element {
    let catalog = view.catalog();
    let plot = drawn
        .points
        .last()
        .map(|last| plot(view, drawn, last.at, mark));
    let bytes = |value| words::amount(catalog, VolumeLimit::Bytes, value);
    let size = drawn
        .meter
        .and_then(|meter| meter.size)
        .filter(|_| plot.is_some())
        .map(|size| (catalog.text(keys::SIZE), bytes(size)));
    let of_inodes = drawn
        .meter
        .and_then(VolumeMeter::fullest)
        .is_some_and(|(limit, _)| limit == VolumeLimit::Inodes);
    let head = drawn.meter.filter(|_| of_inodes).map(|meter| {
        (
            catalog.text(keys::SPACE),
            drawn.reading(catalog, meter.used),
        )
    });
    let inodes = drawn
        .meter
        .filter(|_| !of_inodes)
        .and_then(|meter| meter.inodes)
        .map(|filled| {
            let text = words::of(catalog, VolumeLimit::Inodes, &filled);
            (catalog.text(keys::INODES), text)
        });
    if plot.is_none() && inodes.is_none() && head.is_none() {
        return rsx! {};
    }
    rsx! {
        div { class: "use-charts",
            div { class: "use-chart past vol-chart",
                if let Some((name, value)) = head {
                    div { class: "head",
                        span { class: "nm", "{name}" }
                        b { "{value}" }
                    }
                }
                if let Some(plot) = plot {
                    {plot}
                }
                div { class: "legend",
                    if let Some((name, value)) = size {
                        span {
                            i { class: "k-limit" }
                            "{name} "
                            b { "{value}" }
                        }
                    }
                    if let Some((name, value)) = inodes {
                        span {
                            "{name} "
                            b { "{value}" }
                        }
                    }
                }
            }
        }
    }
}

/// The frame of the curve and its axis. The size is its top: a curve at the bottom is a volume
/// with room.
fn plot(view: &View, drawn: &Drawn<'_>, last: UnixMillis, mark: Option<UnixMillis>) -> Element {
    let catalog = view.catalog();
    let window = Window::over(drawn.range, Some(last), view.frame.now);
    let points = || drawn.points.iter().filter(|point| point.at >= window.from);
    let size = drawn.meter.and_then(|meter| meter.size);
    let peak = points().map(|point| point.used).max().unwrap_or(0);
    let top = size.unwrap_or(0).max(peak);
    let one = top / GRAIN + 1;
    let values: Vec<(UnixMillis, u32)> = points()
        .map(|point| {
            (
                point.at,
                u32::try_from(point.used / one).unwrap_or(u32::MAX),
            )
        })
        .collect();
    // Some air over the highest line.
    let max = top as f64 / one as f64 * 1.08;
    let limit_y = size.map(|size| (1.0 - size as f64 / one as f64 / max.max(1.0)) * FRAME.1);
    let mut spoken = Vec::new();
    if let Some(meter) = drawn.meter {
        spoken.push(words::say(catalog, &VolumeUse::Measured(*meter)));
    }
    if let Some(peak) = points().max_by_key(|point| point.used) {
        let value = drawn.reading(catalog, peak.used);
        let time = drawn.time(view, peak.at);
        spoken.push(catalog.text_with(usage_keys::PEAK, &[("value", &value), ("time", &time)]));
    }
    let title = catalog.text(keys::TITLE);
    let axis = past::axis(view, drawn.range, window.from, window.to);
    let plot = Plot {
        spoken: catalog.text_with(
            usage_keys::PART,
            &[("name", &title), ("value", &spoken.join(". "))],
        ),
        window,
        axis: Some(&axis),
        curve: curve(&values, window, max, None, |first, second| {
            // The present can be a step after the last point Prometheus gave.
            let steps = if second == last { 5 } else { 3 };
            second - first > drawn.step * steps / 2
        }),
        limit_y,
        request_y: None,
        slices: slices(&values, window, max, |at, value| {
            let used = u64::from(value) * one;
            format!(
                "{} · {}",
                drawn.time(view, at),
                drawn.reading(catalog, used)
            )
        }),
        mark,
    }
    .draw(view);
    rsx! {
        {plot}
        {times(view, window, Some(&axis))}
    }
}

/// The points as a table, the last one first, under the size.
fn table(view: &View, drawn: &Drawn<'_>) -> Element {
    let catalog = view.catalog();
    let bytes = |value| words::amount(catalog, VolumeLimit::Bytes, value);
    let size = drawn
        .meter
        .and_then(|meter| meter.size)
        .map(|size| (catalog.text(keys::SIZE), bytes(size)));
    let readings = drawn.points.iter().rev().map(|point| {
        let time = drawn.time(view, point.at);
        let used = bytes(point.used);
        let share = drawn
            .share(catalog, point.used)
            .unwrap_or_else(|| "–".to_string());
        rsx! {
            tr { key: "{point.at}",
                th { scope: "row", "{time}" }
                td { "{used}" }
                td { "{share}" }
            }
        }
    });
    let time = catalog.text(room::keys::COL_TIME);
    let used = catalog.text(usage_keys::USED);
    let share = catalog.column(SortColumn::Filled);
    rsx! {
        div { class: "use-table", tabindex: "0", role: "region", "aria-label": catalog.text(keys::TITLE),
            table {
                thead {
                    tr {
                        th { scope: "col", "{time}" }
                        th { scope: "col", "{used}" }
                        th { scope: "col", "{share}" }
                    }
                }
                tbody {
                    if let Some((name, size)) = size {
                        tr {
                            th { scope: "row", "{name}" }
                            td { "{size}" }
                            td {}
                        }
                    }
                    {readings}
                }
            }
        }
    }
}

/// What the numbers do not say: why there is none, or whose they are.
fn notes(
    view: &View,
    past: &Past,
    state: Option<&VolumesState>,
    volume: Option<&VolumeUse>,
) -> Element {
    let catalog = view.catalog();
    let failed: Option<(Code, &Params)> = match state {
        Some(VolumesState::Failed { code, params }) => Some((*code, params)),
        _ => past.failed().map(|(code, params)| (*code, params)),
    };
    let refusal =
        failed.map(|(code, params)| past::refusal(view, code, params, past::READ_COMMAND_ID));
    let mut said = Vec::new();
    match (volume, state) {
        (Some(VolumeUse::Unmeasured { why }), _) => said.push(words::why(catalog, *why)),
        (Some(VolumeUse::Measured(meter)), _) => {
            if meter.shared_disk {
                said.push(catalog.text(keys::SHARED_DISK));
            }
            if past.is_reading() {
                said.push(catalog.text(history_keys::READING));
            } else if past.failed().is_none() && !past.shows() {
                said.push(catalog.text(keys::EMPTY));
            }
        }
        (
            None,
            Some(VolumesState::Read {
                none_measured: true,
                ..
            }),
        ) => said.push(catalog.text(keys::NO_MEASURE)),
        (None, _) if refusal.is_none() => said.push(catalog.text(history_keys::READING)),
        (None, _) => {}
    }
    rsx! {
        if let Some(refusal) = refusal {
            div { class: "use-note", {refusal} }
        }
        for (index , text) in said.into_iter().enumerate() {
            p { key: "{index}", class: "muted use-note", role: "status", "{text}" }
        }
    }
}
