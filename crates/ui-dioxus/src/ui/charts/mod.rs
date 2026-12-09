//! The chart kit (first drawn for Aurore, `docs/design/aurore/dashboard.html`, flat
//! since Triage: no gradient, no glow, 1.5 px lines, the neutral series in
//! `--text-3`, the bad ones in the status colors): plain
//! Rust functions that turn plain data into SVG and HTML elements, styled by
//! `assets/app.css` (`.kc-*` rules). No script and no chart library: the geometry is
//! computed here ([`geom`]) and the hover feedback is pure CSS.
//!
//! # How hover works
//!
//! Each chart is a `div.kc` holding the static SVG (grid, areas, bars, lines) and, on
//! top, an HTML layer of hover targets (`.kc-col`, `.kc-hrow`, `.kc-sq`, ...). A target
//! holds the feedback of its mark (crosshair and dots, a brighter bar, a highlight) and
//! its tooltip, all hidden; `:hover` shows them within a frame (opacity only, 140 ms,
//! cut under reduce motion). The same look is forced with the `on` class: each chart
//! takes `hover: Option<usize>` to pin the hovered mark (keyboard focus, still
//! pictures of the SSR tests). No state, no re-render on mouse moves.
//!
//! # Contract for callers
//!
//! - Sizes are CSS pixels: give the width the chart gets in its card (the layout of
//!   the dashboard is fixed by the window size, see [`super::overview`]).
//! - Every text is already localized (catalog): labels, values, tooltip rows. Value
//!   axes format their ticks with the `ticks` function the caller passes (usually
//!   `|value| catalog.count(value as u64)`).
//! - `id` prefixes the SVG ids (the hatch pattern of the bars): unique on the page.
//! - Missing, negative or NaN values count as 0; empty data draws an empty frame.

pub mod geom;

use std::rc::Rc;

use dioxus::prelude::*;

use geom::{Axis, Plot, clean, max_of, nice_axis, share, tip_on_right};

/// A click on mark `index` of a chart (a bar, a row, a segment, a square).
pub type Pick = Rc<dyn Fn(usize)>;

/// The color of a mark. Each tone is a CSS class that sets `--tone` from the tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tone {
    /// Series 1, blue (`--s1`).
    Cyan,
    /// Series 2, indigo (`--s2`).
    Violet,
    /// Series 3, pink (`--s3`).
    Pink,
    /// Series 4, deep blue (`--s4`, e.g. Pending).
    DeepCyan,
    /// Series 5, magenta (`--s5`, e.g. CrashLoopBackOff).
    Magenta,
    /// The neutral series (`--text-3`): healthy totals, successful syncs, the lines of
    /// what is fine. Only problems get a color.
    Neutral,
    /// Status "good".
    Good,
    /// Status "warning".
    Warning,
    /// Status "critical".
    Critical,
    /// A neutral mark (unknown, no data).
    Muted,
}

impl Tone {
    /// The CSS class of the tone.
    pub fn class(self) -> &'static str {
        match self {
            Tone::Cyan => "t-cyan",
            Tone::Violet => "t-violet",
            Tone::Pink => "t-pink",
            Tone::DeepCyan => "t-deep",
            Tone::Magenta => "t-magenta",
            Tone::Neutral => "t-neutral",
            Tone::Good => "t-good",
            Tone::Warning => "t-warn",
            Tone::Critical => "t-crit",
            Tone::Muted => "t-muted",
        }
    }
}

/// One line of a tooltip: a color mark, a value, a label ("410 Pending").
#[derive(Debug, Clone, PartialEq)]
pub struct TipRow {
    /// The mark; `None` draws a hollow line under a separator (a total, "Running").
    pub tone: Option<Tone>,
    /// The value, formatted ("49 310").
    pub value: String,
    /// The label ("Running").
    pub label: String,
}

impl TipRow {
    /// A row with a color mark.
    pub fn new(tone: Tone, value: impl Into<String>, label: impl Into<String>) -> TipRow {
        TipRow {
            tone: Some(tone),
            value: value.into(),
            label: label.into(),
        }
    }

    /// A total row, under a separator, with a hollow mark.
    pub fn total(value: impl Into<String>, label: impl Into<String>) -> TipRow {
        TipRow {
            tone: None,
            value: value.into(),
            label: label.into(),
        }
    }
}

/// A tooltip: a title ("Aujourd’hui, 18:00") and its rows.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Tip {
    /// The title line.
    pub title: String,
    /// The title is an object name (mono).
    pub mono: bool,
    /// The rows.
    pub rows: Vec<TipRow>,
}

impl Tip {
    /// A tooltip with a plain title.
    pub fn new(title: impl Into<String>, rows: Vec<TipRow>) -> Tip {
        Tip {
            title: title.into(),
            mono: false,
            rows,
        }
    }

    /// A tooltip whose title is an object name (mono).
    pub fn mono(title: impl Into<String>, rows: Vec<TipRow>) -> Tip {
        Tip {
            title: title.into(),
            mono: true,
            rows,
        }
    }
}

/// One entry of a legend.
#[derive(Debug, Clone, PartialEq)]
pub struct LegendItem {
    /// The swatch color.
    pub tone: Tone,
    /// The label.
    pub label: String,
    /// A value after the label ("36 Bound"), in the primary text color.
    pub value: Option<String>,
    /// A hollow swatch (pending, unknown).
    pub hollow: bool,
}

impl LegendItem {
    /// A legend entry without a value.
    pub fn new(tone: Tone, label: impl Into<String>) -> LegendItem {
        LegendItem {
            tone,
            label: label.into(),
            value: None,
            hollow: false,
        }
    }
}

/// `class` plus ` on` when `on`.
fn with_on(class: &str, on: bool) -> String {
    if on {
        format!("{class} on")
    } else {
        class.to_string()
    }
}

/// A tooltip box. `side` is `"r"` (opens on the right of its anchor), `"l"` (on its
/// left) or `"b"` (below); the box itself is placed by the caller's CSS or style.
pub fn tooltip(tip: &Tip, side: &str) -> Element {
    let title_class = if tip.mono { "kc-th mono" } else { "kc-th" };
    let rows: Vec<Element> = tip
        .rows
        .iter()
        .enumerate()
        .map(|(index, row)| {
            let (row_class, mark_class) = match row.tone {
                Some(tone) => ("kc-tr".to_string(), format!("kc-mk {}", tone.class())),
                None => ("kc-tr sep".to_string(), "kc-mk hollow".to_string()),
            };
            rsx! {
                div { key: "{index}", class: "{row_class}",
                    i { class: "{mark_class}" }
                    b { "{row.value}" }
                    span { "{row.label}" }
                }
            }
        })
        .collect();
    rsx! {
        div { class: "kc-tip {side}", "aria-hidden": "true",
            if !tip.title.is_empty() {
                div { class: title_class, "{tip.title}" }
            }
            {rows.into_iter()}
        }
    }
}

/// A legend: a swatch and a label per entry, an optional value.
pub fn legend(items: &[LegendItem]) -> Element {
    let entries: Vec<Element> = items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let mut swatch = format!("kc-sw {}", item.tone.class());
            if item.hollow {
                swatch.push_str(" hollow");
            }
            rsx! {
                span { key: "{index}",
                    i { class: "{swatch}" }
                    if let Some(value) = &item.value {
                        b { "{value}" }
                    }
                    "{item.label}"
                }
            }
        })
        .collect();
    rsx! {
        div { class: "kc-legend", {entries.into_iter()} }
    }
}

/// The head of a chart card: its title, an optional subtitle under it, and an element
/// on the right (a legend, a total, a link).
pub fn card_head(title: &str, subtitle: Option<&str>, aside: Element) -> Element {
    rsx! {
        div { class: "kc-head",
            div { class: "kc-titles",
                h2 { class: "kc-title", "{title}" }
                if let Some(subtitle) = subtitle {
                    p { class: "kc-sub", "{subtitle}" }
                }
            }
            {aside}
        }
    }
}

/// Grid lines and the labels of a value axis.
fn value_grid(plot: &Plot, axis: &Axis, ticks: &dyn Fn(f64) -> String) -> Element {
    let label_x = plot.x0() - 8.0;
    let lines: Vec<Element> = axis
        .ticks()
        .into_iter()
        .enumerate()
        .map(|(index, tick)| {
            let y = plot.y_value(tick, axis);
            let class = if index == 0 { "kc-base" } else { "kc-grid" };
            let label = ticks(tick);
            rsx! {
                g { key: "{index}",
                    line {
                        class: class,
                        x1: "{plot.x0():.2}",
                        x2: "{plot.x1():.2}",
                        y1: "{y:.2}",
                        y2: "{y:.2}",
                    }
                    text {
                        class: "kc-tick",
                        x: "{label_x:.2}",
                        y: "{y + 3.8:.2}",
                        text_anchor: "end",
                        "{label}"
                    }
                }
            }
        })
        .collect();
    rsx! {
        {lines.into_iter()}
    }
}

/// An x label under the plot, inside a hover target whose left edge is `col_left`.
/// Only every `label_every`-th position gets a label; the tooltip title names the others.
fn x_label(text: &str, x: f64, col_left: f64, shown: bool) -> Element {
    if text.is_empty() || !shown {
        return rsx! {};
    }
    let left = x - col_left;
    rsx! {
        span { class: "kc-xl", left: "{left:.2}px", "{text}" }
    }
}

/// Where the tooltip of a target goes: a side class and its horizontal style, relative
/// to the target whose left edge is `col_left`, for a mark at `x` of a chart `width`
/// wide, `gap` pixels away from the mark.
fn tip_place(
    x: f64,
    col_left: f64,
    col_width: f64,
    width: f64,
    gap: f64,
) -> (&'static str, String, String) {
    let relative = x - col_left;
    if tip_on_right(x, width) {
        ("r", format!("{:.2}px", relative + gap), "auto".to_string())
    } else {
        (
            "l",
            "auto".to_string(),
            format!("{:.2}px", col_width - relative + gap),
        )
    }
}

// ---------------------------------------------------------------- sparkline

/// A sparkline (KPI tiles): a smooth 1.5 px line in `tone`, flat (Triage). The line
/// uses the whole height between its own minimum and maximum; a flat series is a flat
/// line in the middle. Decorative: the tile carries the number.
pub fn sparkline(values: &[f64], width: f64, height: f64, tone: Tone) -> Element {
    let plot = Plot {
        width,
        height,
        left: 2.0,
        right: 2.0,
        top: 4.0,
        bottom: 4.0,
    };
    let clean_values: Vec<f64> = values.iter().copied().map(clean).collect();
    let low = clean_values.iter().copied().fold(f64::INFINITY, f64::min);
    let high = max_of(&clean_values);
    let span = high - if low.is_finite() { low } else { 0.0 };
    let count = clean_values.len();
    let points: Vec<(f64, f64)> = clean_values
        .iter()
        .enumerate()
        .map(|(index, value)| {
            let y = if span > 0.0 {
                plot.y_base() - (value - low) / span * plot.inner_height()
            } else {
                plot.y_top() + plot.inner_height() / 2.0
            };
            (plot.x_point(index, count), y)
        })
        .collect();
    let line = geom::smooth_line(&points);
    let class = format!("kc-spark {}", tone.class());
    rsx! {
        svg {
            class: "{class}",
            width: "{width:.2}",
            height: "{height:.2}",
            view_box: "0 0 {width:.2} {height:.2}",
            // Drawn at its own size this changes nothing; a page that stretches the
            // line to its cell (the Issues stats) keeps its height.
            "preserveAspectRatio": "none",
            "aria-hidden": "true",
            path { class: "kc-line", d: "{line}" }
        }
    }
}

// ---------------------------------------------------------------- stacked area

/// One series of a stacked area chart.
#[derive(Debug, Clone, PartialEq)]
pub struct AreaSeries {
    /// Its legend label.
    pub label: String,
    /// Its color.
    pub tone: Tone,
    /// One value per x position.
    pub values: Vec<f64>,
}

/// A stacked area chart (Workloads: Pods out of Running by status over 24 h).
#[derive(Debug, Clone, PartialEq)]
pub struct StackedArea {
    /// Prefix of the SVG ids, unique on the page.
    pub id: String,
    /// Width of the chart, in pixels.
    pub width: f64,
    /// Height of the chart, x labels included.
    pub height: f64,
    /// The series, bottom one first.
    pub series: Vec<AreaSeries>,
    /// One label per x position ("18:00"), localized.
    pub x_labels: Vec<String>,
    /// Every how many positions a label is shown under the axis (the hovered one is
    /// always shown).
    pub label_every: usize,
    /// One tooltip per x position; empty for no hover.
    pub tips: Vec<Tip>,
    /// A position drawn as hovered (keyboard, still pictures).
    pub hover: Option<usize>,
    /// The accessible name of the chart.
    pub label: String,
}

/// The inner plot height under which an area gets two value steps instead of four.
const SHORT_PLOT: f64 = 90.0;

/// Draws a [`StackedArea`]: smooth stacked areas with a flat translucent fill and a
/// 1.5 px line on each layer, four round steps on the value axis, a recessive grid.
/// Hovering a position shows a crosshair, a dot on each layer and its tooltip.
pub fn stacked_area(chart: &StackedArea, ticks: &dyn Fn(f64) -> String) -> Element {
    let plot = Plot {
        width: chart.width,
        height: chart.height,
        left: 34.0,
        right: 6.0,
        top: 8.0,
        bottom: 22.0,
    };
    let values: Vec<Vec<f64>> = chart
        .series
        .iter()
        .map(|series| series.values.clone())
        .collect();
    let tops = geom::stack(&values);
    let count = tops.first().map_or(0, Vec::len);
    // A short plot (a section band) gets two value steps, like the bar charts, so that
    // its tick labels do not crowd.
    let steps = if plot.inner_height() < SHORT_PLOT {
        2
    } else {
        4
    };
    let axis = nice_axis(tops.last().map_or(0.0, |top| max_of(top)), steps);
    let label_xs: Vec<(f64, &str)> = (0..count)
        .map(|index| {
            let text = chart.x_labels.get(index).map_or("", String::as_str);
            (plot.x_point(index, count), text)
        })
        .collect();
    let shown_x = geom::shown_labels(&label_xs, chart.label_every);
    let line_of = |layer: &[f64]| -> Vec<(f64, f64)> {
        layer
            .iter()
            .enumerate()
            .map(|(index, value)| (plot.x_point(index, count), plot.y_value(*value, &axis)))
            .collect()
    };
    let base: Vec<(f64, f64)> = (0..count)
        .map(|index| (plot.x_point(index, count), plot.y_base()))
        .collect();
    let mut lower = base;
    let mut areas = Vec::new();
    let mut lines = Vec::new();
    for (index, (series, top)) in chart.series.iter().zip(&tops).enumerate() {
        let upper = line_of(top);
        let area = geom::smooth_area(&upper, &lower);
        let line = geom::smooth_line(&upper);
        let tone = series.tone.class();
        areas.push(rsx! {
            g { key: "{index}", class: "{tone}",
                path { class: "kc-fill", d: "{area}" }
            }
        });
        lines.push(rsx! {
            g { key: "{index}", class: "{tone}",
                path { class: "kc-line", d: "{line}" }
            }
        });
        lower = upper;
    }
    let columns: Vec<Element> = (0..count)
        .map(|index| {
            let (left, width) = plot.column(index, count);
            let x = plot.x_point(index, count);
            let label = chart.x_labels.get(index).cloned().unwrap_or_default();
            let shown = shown_x.get(index).copied().unwrap_or(false);
            let tip = chart.tips.get(index);
            let dots: Vec<Element> = chart
                .series
                .iter()
                .zip(&tops)
                .enumerate()
                .map(|(layer, (series, top))| {
                    let y = plot.y_value(top.get(index).copied().unwrap_or(0.0), &axis);
                    let class = format!("kc-dot {}", series.tone.class());
                    rsx! {
                        i { key: "{layer}", class: "{class}", left: "{x - left:.2}px", top: "{y:.2}px" }
                    }
                })
                .collect();
            let (side, tip_left, tip_right) = tip_place(x, left, width, chart.width, 14.0);
            let class = with_on(
                if tip.is_some() { "kc-col live" } else { "kc-col" },
                chart.hover == Some(index),
            );
            rsx! {
                div { key: "{index}", class: "{class}", left: "{left:.2}px", width: "{width:.2}px",
                    if tip.is_some() {
                        div {
                            class: "kc-cross",
                            left: "{x - left:.2}px",
                            top: "{plot.y_top():.2}px",
                            height: "{plot.inner_height():.2}px",
                        }
                        {dots.into_iter()}
                    }
                    if let Some(tip) = tip {
                        div {
                            class: "kc-tip-at",
                            left: "{tip_left}",
                            right: "{tip_right}",
                            top: "{plot.y_top() + 4.0:.2}px",
                            {tooltip(tip, side)}
                        }
                    }
                    {x_label(&label, x, left, shown)}
                }
            }
        })
        .collect();
    rsx! {
        div {
            class: "kc kc-area",
            width: "{chart.width:.2}px",
            height: "{chart.height:.2}px",
            svg {
                class: "kc-svg",
                width: "{chart.width:.2}",
                height: "{chart.height:.2}",
                view_box: "0 0 {chart.width:.2} {chart.height:.2}",
                role: "img",
                "aria-label": "{chart.label}",
                {value_grid(&plot, &axis, ticks)}
                {areas.into_iter()}
                {lines.into_iter()}
            }
            div { class: "kc-cols", {columns.into_iter()} }
        }
    }
}

// ---------------------------------------------------------------- bars

/// One bar of a [`BarChart`].
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Bar {
    /// The main value (successful syncs), drawn in the neutral tone.
    pub value: f64,
    /// A part stacked on top in red (failed syncs).
    pub alert: f64,
    /// The band is in the highlighted window (a failure since 18:31): red tint.
    pub flagged: bool,
    /// The band is hatched (no data: the app was closed).
    pub hatched: bool,
    /// Share of the period covered by data, from 0 to 1, drawn as a thin strip under
    /// the bar; `None` draws no strip.
    pub coverage: Option<f64>,
    /// Nothing is drawn (before the data starts); the label stays.
    pub empty: bool,
}

/// A bar chart per period (External Secrets: syncs per hour over 24 h).
#[derive(Debug, Clone, PartialEq)]
pub struct BarChart {
    /// Prefix of the SVG ids, unique on the page.
    pub id: String,
    /// Width of the chart, in pixels.
    pub width: f64,
    /// Height of the chart, x labels included.
    pub height: f64,
    /// The bars, oldest first.
    pub bars: Vec<Bar>,
    /// One label per bar ("18:00"), localized.
    pub x_labels: Vec<String>,
    /// Every how many bars a label is shown (the hovered one is always shown).
    pub label_every: usize,
    /// The label at the start of the highlighted window ("18:31").
    pub window_label: Option<String>,
    /// One tooltip per bar; empty for no hover.
    pub tips: Vec<Tip>,
    /// A bar drawn as hovered.
    pub hover: Option<usize>,
    /// The accessible name of the chart.
    pub label: String,
}

/// The rounded-top rectangle of a bar from `y` down to `base`.
fn bar_path(x: f64, width: f64, y: f64, base: f64, radius: f64) -> String {
    let height = (base - y).max(0.0);
    let radius = radius.min(width / 2.0).min(height);
    format!(
        "M{x:.2},{base:.2} V{:.2} Q{x:.2},{y:.2} {:.2},{y:.2} H{:.2} Q{:.2},{y:.2} {:.2},{:.2} V{base:.2} Z",
        y + radius,
        x + radius,
        x + width - radius,
        x + width,
        x + width,
        y + radius,
    )
}

/// Share of a band taken by its bar.
const BAR_SHARE: f64 = 0.62;

/// Draws a [`BarChart`]: flat neutral bars with rounded tops, red alert parts on top, the
/// flagged window tinted red with a line and its label, hatching for missing data, a
/// coverage strip, two round steps on the value axis. Hovering a bar brightens it,
/// dims the others, and shows its tooltip and label.
pub fn bar_chart(chart: &BarChart, ticks: &dyn Fn(f64) -> String, pick: Option<Pick>) -> Element {
    let has_coverage = chart.bars.iter().any(|bar| bar.coverage.is_some());
    let plot = Plot {
        width: chart.width,
        height: chart.height,
        left: 26.0,
        right: 2.0,
        top: if chart.window_label.is_some() {
            16.0
        } else {
            6.0
        },
        bottom: if has_coverage { 24.0 } else { 18.0 },
    };
    let count = chart.bars.len();
    let max = chart
        .bars
        .iter()
        .map(|bar| clean(bar.value) + clean(bar.alert))
        .fold(0.0, f64::max);
    let axis = nice_axis(max, 2);
    let hatch_id = format!("{}-hatch", chart.id);
    let first_flag = chart.bars.iter().position(|bar| bar.flagged);
    let label_xs: Vec<(f64, &str)> = (0..count)
        .map(|index| {
            let (band_x, band_width) = plot.band(index, count);
            let text = chart.x_labels.get(index).map_or("", String::as_str);
            (band_x + band_width / 2.0, text)
        })
        .collect();
    let shown_x = geom::shown_labels(&label_xs, chart.label_every);
    let mut tints = Vec::new();
    let mut marks = Vec::new();
    let mut columns = Vec::new();
    for (index, bar) in chart.bars.iter().enumerate() {
        let (band_x, band_width) = plot.band(index, count);
        let width = (band_width * BAR_SHARE).max(1.0);
        let x = band_x + (band_width - width) / 2.0;
        let value_y = plot.y_value(bar.value, &axis);
        let top_y = plot.y_value(clean(bar.value) + clean(bar.alert), &axis);
        if bar.flagged && !bar.empty {
            tints.push(rsx! {
                rect {
                    key: "f{index}",
                    class: "kc-flag",
                    x: "{band_x:.2}",
                    y: "{plot.y_top():.2}",
                    width: "{band_width:.2}",
                    height: "{plot.inner_height():.2}",
                }
            });
        }
        if bar.hatched && !bar.empty {
            tints.push(rsx! {
                rect {
                    key: "h{index}",
                    class: "kc-hatch",
                    x: "{band_x:.2}",
                    y: "{plot.y_top():.2}",
                    width: "{band_width:.2}",
                    height: "{plot.inner_height():.2}",
                    fill: "url(#{hatch_id})",
                }
            });
        }
        if !bar.empty {
            let alert_top = clean(bar.alert) > 0.0;
            let main = if clean(bar.value) > 0.0 {
                let radius = if alert_top { 0.0 } else { 3.0 };
                bar_path(x, width, value_y, plot.y_base(), radius)
            } else {
                String::new()
            };
            let alert = if alert_top {
                bar_path(x, width, top_y, value_y, 3.0)
            } else {
                String::new()
            };
            let coverage = bar
                .coverage
                .map(|coverage| (coverage.clamp(0.0, 1.0)) * width);
            let strip_y = plot.y_base() + 3.0;
            marks.push(rsx! {
                g { key: "{index}",
                    if !main.is_empty() {
                        path { class: "kc-bar", d: "{main}" }
                    }
                    if !alert.is_empty() {
                        path { class: "kc-bar-alert", d: "{alert}" }
                    }
                    if let Some(covered) = coverage {
                        rect {
                            class: "kc-cov",
                            x: "{x:.2}",
                            y: "{strip_y:.2}",
                            width: "{width:.2}",
                            height: "2",
                        }
                        if covered > 0.0 {
                            rect {
                                class: "kc-cov-fill",
                                x: "{x:.2}",
                                y: "{strip_y:.2}",
                                width: "{covered:.2}",
                                height: "2",
                            }
                        }
                    }
                }
            });
        }
        let label = chart.x_labels.get(index).cloned().unwrap_or_default();
        let shown = shown_x.get(index).copied().unwrap_or(false);
        let tip = chart.tips.get(index).filter(|_| !bar.empty);
        let center = band_x + band_width / 2.0;
        let (side, tip_left, tip_right) =
            tip_place(center, band_x, band_width, chart.width, width / 2.0 + 8.0);
        let mut class = with_on(
            if tip.is_some() {
                "kc-col live"
            } else {
                "kc-col"
            },
            chart.hover == Some(index),
        );
        if pick.is_some() && !bar.empty {
            class.push_str(" pick");
        }
        let highlight = (!bar.empty && clean(bar.value) + clean(bar.alert) > 0.0).then(|| {
            (
                x - band_x,
                top_y,
                width,
                plot.y_base() - top_y,
                clean(bar.alert) > 0.0,
            )
        });
        let tip_top = (top_y - 8.0).max(plot.y_top());
        let pick = pick.clone();
        columns.push(rsx! {
            div {
                key: "{index}",
                class: "{class}",
                left: "{band_x:.2}px",
                width: "{band_width:.2}px",
                onclick: move |_| {
                    if let Some(pick) = &pick {
                        pick(index);
                    }
                },
                if let Some((left, top, width, height, alert)) = highlight {
                    div {
                        class: if alert { "kc-hl alert" } else { "kc-hl" },
                        left: "{left:.2}px",
                        top: "{top:.2}px",
                        width: "{width:.2}px",
                        height: "{height:.2}px",
                    }
                }
                if let Some(tip) = tip {
                    div {
                        class: "kc-tip-at",
                        left: "{tip_left}",
                        right: "{tip_right}",
                        top: "{tip_top:.2}px",
                        {tooltip(tip, side)}
                    }
                }
                {x_label(&label, center, band_x, shown)}
            }
        });
    }
    let window = first_flag.map(|index| {
        let (x, _) = plot.band(index, count);
        (x, chart.window_label.clone().unwrap_or_default())
    });
    // The window label reads right of its line, or left of it when it would stick out
    // of the chart (a failure that started in the last periods).
    let (window_x, window_anchor) = match &window {
        Some((x, label)) if x + 4.0 + geom::tick_width(label) > chart.width => (x - 4.0, "end"),
        Some((x, _)) => (x + 4.0, "start"),
        None => (0.0, "start"),
    };
    rsx! {
        div {
            class: "kc kc-bars",
            width: "{chart.width:.2}px",
            height: "{chart.height:.2}px",
            svg {
                class: "kc-svg",
                width: "{chart.width:.2}",
                height: "{chart.height:.2}",
                view_box: "0 0 {chart.width:.2} {chart.height:.2}",
                role: "img",
                "aria-label": "{chart.label}",
                defs {
                    pattern {
                        id: "{hatch_id}",
                        pattern_units: "userSpaceOnUse",
                        width: "6",
                        height: "6",
                        pattern_transform: "rotate(45)",
                        line { class: "kc-hatch-line", x1: "0", y1: "0", x2: "0", y2: "6" }
                    }
                }
                {tints.into_iter()}
                {value_grid(&plot, &axis, ticks)}
                if let Some((x, label)) = window {
                    line {
                        class: "kc-flag-line",
                        x1: "{x:.2}",
                        x2: "{x:.2}",
                        y1: "{plot.y_top() - 12.0:.2}",
                        y2: "{plot.y_base():.2}",
                    }
                    if !label.is_empty() {
                        text {
                            class: "kc-tick win",
                            x: "{window_x:.2}",
                            y: "{plot.y_top() - 4.0:.2}",
                            text_anchor: "{window_anchor}",
                            "{label}"
                        }
                    }
                }
                {marks.into_iter()}
            }
            div { class: "kc-cols", {columns.into_iter()} }
        }
    }
}

// ---------------------------------------------------------------- horizontal bars

/// One row of a [`hbar_list`].
#[derive(Debug, Clone, PartialEq)]
pub struct HBar {
    /// The label on the left ("checkout").
    pub label: String,
    /// The value, for the bar length.
    pub value: f64,
    /// The value as shown after the bar ("64").
    pub value_text: String,
    /// The bar color.
    pub tone: Tone,
    /// The tooltip of the row.
    pub tip: Option<Tip>,
}

/// A list of horizontal bars (Deployments: unavailable replicas per namespace): the
/// label, a bar proportional to the largest value, the value. Hovering a row lights its
/// row and bar, dims the other bars, and shows its tooltip; with `pick`, a click on a
/// row calls it with the row index.
pub fn hbar_list(rows: &[HBar], hover: Option<usize>, pick: Option<Pick>) -> Element {
    let max = rows
        .iter()
        .map(|row| row.value)
        .fold(0.0, |a, b| f64::max(a, clean(b)));
    let items: Vec<Element> = rows
        .iter()
        .enumerate()
        .map(|(index, row)| {
            // The bar takes up to 78 % of the track, the value follows it.
            let width = share(row.value, max) * 78.0;
            let mut class = with_on("kc-hrow", hover == Some(index));
            if pick.is_some() {
                class.push_str(" pick");
            }
            let bar = format!("kc-hbar {}", row.tone.class());
            let pick = pick.clone();
            rsx! {
                div {
                    key: "{index}",
                    class: "{class}",
                    role: "listitem",
                    onclick: move |_| {
                        if let Some(pick) = &pick {
                            pick(index);
                        }
                    },
                    span { class: "kc-hname", title: "{row.label}", "{row.label}" }
                    span { class: "kc-htrack",
                        i { class: "{bar}", width: "{width:.2}%" }
                        b { "{row.value_text}" }
                    }
                    if let Some(tip) = &row.tip {
                        div { class: "kc-tip-at below", {tooltip(tip, "b")} }
                    }
                }
            }
        })
        .collect();
    rsx! {
        div { class: "kc-hlist", role: "list", {items.into_iter()} }
    }
}

// ---------------------------------------------------------------- ring gauge

/// One part of a [`ring`].
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    /// The value, for the arc length.
    pub value: f64,
    /// The color.
    pub tone: Tone,
}

/// A ring gauge (Cluster: nodes by state).
#[derive(Debug, Clone, PartialEq)]
pub struct Ring {
    /// Prefix of the SVG ids, unique on the page.
    pub id: String,
    /// Width and height, in pixels.
    pub size: f64,
    /// The whole (500 nodes); the parts may not fill it.
    pub total: f64,
    /// The parts, clockwise from the top, flat in their tone. The first is the whole;
    /// the others are thicker marks.
    pub parts: Vec<Part>,
    /// The value in the middle ("493").
    pub value: String,
    /// The line under it ("sur 500 prêts").
    pub caption: String,
    /// The tooltip of the ring (every part, usually).
    pub tip: Option<Tip>,
    /// Drawn as hovered.
    pub hover: bool,
    /// The accessible name.
    pub label: String,
}

/// Draws a [`Ring`]: a track, the first part as a flat arc, the other parts as thicker
/// marks (at least 3 px long, so that 1 node out of 500 shows), the
/// value and its caption in the middle. Hovering the ring shows its tooltip.
pub fn ring(gauge: &Ring) -> Element {
    let size = gauge.size;
    let center = size / 2.0;
    let radius = (size / 2.0 - 12.0).max(1.0);
    let circumference = 2.0 * std::f64::consts::PI * radius;
    let values: Vec<f64> = gauge.parts.iter().map(|part| part.value).collect();
    let arcs = geom::ring_arcs(gauge.total, &values, circumference, 2.0, 3.0);
    let arc_elements: Vec<Element> = arcs
        .iter()
        .zip(&gauge.parts)
        .enumerate()
        .filter(|(_, (arc, _))| arc.length > 0.0)
        .map(|(index, (arc, part))| {
            let dash = format!("{:.2} {:.2}", arc.length, circumference - arc.length);
            let offset = format!("{:.2}", -arc.start);
            // The first part is the whole (Ready); the others are thicker marks, so that
            // 1 node out of 500 shows.
            let class = if index == 0 {
                format!("kc-ring-part {}", part.tone.class())
            } else {
                format!("kc-ring-part minor {}", part.tone.class())
            };
            rsx! {
                circle {
                    key: "{index}",
                    class: "{class}",
                    cx: "{center:.2}",
                    cy: "{center:.2}",
                    r: "{radius:.2}",
                    stroke_dasharray: "{dash}",
                    stroke_dashoffset: "{offset}",
                }
            }
        })
        .collect();
    let class = with_on("kc kc-ring", gauge.hover);
    rsx! {
        div { class: "{class}", width: "{size:.2}px", height: "{size:.2}px",
            svg {
                class: "kc-svg",
                width: "{size:.2}",
                height: "{size:.2}",
                view_box: "0 0 {size:.2} {size:.2}",
                role: "img",
                "aria-label": "{gauge.label}",
                g { transform: "rotate(-90 {center:.2} {center:.2})",
                    circle { class: "kc-ring-track", cx: "{center:.2}", cy: "{center:.2}", r: "{radius:.2}" }
                    {arc_elements.into_iter()}
                }
                text { class: "kc-ring-v", x: "{center:.2}", y: "{center + 5.0:.2}", text_anchor: "middle", "{gauge.value}" }
                text { class: "kc-ring-l", x: "{center:.2}", y: "{center + 24.0:.2}", text_anchor: "middle", "{gauge.caption}" }
            }
            if let Some(tip) = &gauge.tip {
                div { class: "kc-tip-at ring", {tooltip(tip, "r")} }
            }
        }
    }
}

// ---------------------------------------------------------------- meter

/// A linear meter (Réseau: "Endpoints prêts 97 %"): the label, a flat bar filled
/// to `fill` (0 to 1), the value. Hovering shows `tip`.
pub fn meter(label: &str, fill: f64, value_text: &str, tip: Option<&Tip>) -> Element {
    let width = share(fill, 1.0) * 100.0;
    rsx! {
        div { class: "kc-meter",
            span { class: "kc-meter-l", "{label}" }
            span { class: "kc-meter-track",
                i { width: "{width:.2}%" }
            }
            b { "{value_text}" }
            if let Some(tip) = tip {
                div { class: "kc-tip-at below", {tooltip(tip, "b")} }
            }
        }
    }
}

// ---------------------------------------------------------------- square grid

/// One square of a [`square_grid`].
#[derive(Debug, Clone, PartialEq)]
pub struct Square {
    /// The color.
    pub tone: Tone,
    /// Drawn hollow (pending).
    pub hollow: bool,
    /// Its tooltip (the object name and its state).
    pub tip: Option<Tip>,
}

/// A grid of small squares (Stockage: one per PersistentVolumeClaim): `columns` per
/// line, filled in their tone, hollow when pending. Hovering a square lifts it and
/// shows its tooltip; with `pick`, a click calls it with the square index.
pub fn square_grid(
    squares: &[Square],
    columns: usize,
    hover: Option<usize>,
    pick: Option<Pick>,
    label: &str,
) -> Element {
    let columns = columns.max(1);
    let items: Vec<Element> = squares
        .iter()
        .enumerate()
        .map(|(index, square)| {
            let mut class = with_on(
                &format!("kc-sq {}", square.tone.class()),
                hover == Some(index),
            );
            if square.hollow {
                class.push_str(" hollow");
            }
            if pick.is_some() {
                class.push_str(" pick");
            }
            let side = if tip_on_right((index % columns) as f64, columns as f64) {
                "r"
            } else {
                "l"
            };
            let pick = pick.clone();
            rsx! {
                div {
                    key: "{index}",
                    class: "{class}",
                    onclick: move |_| {
                        if let Some(pick) = &pick {
                            pick(index);
                        }
                    },
                    if let Some(tip) = &square.tip {
                        div { class: "kc-tip-at sq {side}", {tooltip(tip, side)} }
                    }
                }
            }
        })
        .collect();
    let template = format!("repeat({columns}, minmax(0, 1fr))");
    rsx! {
        div {
            class: "kc-squares",
            role: "img",
            "aria-label": "{label}",
            grid_template_columns: "{template}",
            {items.into_iter()}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Renders the element `make` builds inside a Dioxus scope (event handlers need one).
    fn html(make: impl FnOnce() -> Element) -> String {
        let dom = VirtualDom::new(|| rsx! {});
        dioxus_ssr::render_element(dom.in_scope(ScopeId::ROOT, make))
    }

    fn count(value: f64) -> String {
        format!("{value}")
    }

    fn area(points: usize, hover: Option<usize>) -> StackedArea {
        StackedArea {
            id: "t".to_string(),
            width: 532.0,
            height: 156.0,
            series: vec![
                AreaSeries {
                    label: "CrashLoopBackOff".to_string(),
                    tone: Tone::Magenta,
                    values: vec![40.0; points],
                },
                AreaSeries {
                    label: "Pending".to_string(),
                    tone: Tone::DeepCyan,
                    values: vec![410.0; points],
                },
            ],
            x_labels: (0..points).map(|hour| format!("{hour:02}:00")).collect(),
            label_every: 6,
            tips: (0..points)
                .map(|hour| {
                    Tip::new(
                        format!("{hour:02}:00"),
                        vec![TipRow::new(Tone::DeepCyan, "410", "Pending")],
                    )
                })
                .collect(),
            hover,
            label: "Pods".to_string(),
        }
    }

    #[test]
    fn a_stacked_area_has_one_hover_column_per_point() {
        let page = html(|| stacked_area(&area(25, Some(18)), &count));
        assert_eq!(page.matches("class=\"kc-col live").count(), 25);
        assert_eq!(page.matches("kc-col live on").count(), 1);
        assert_eq!(page.matches("class=\"kc-fill\"").count(), 2);
        assert_eq!(page.matches("class=\"kc-dot ").count(), 50);
        // Four round steps: 0, 150, 300, 450, 600 for a top of 450.
        assert!(page.contains(">600<"));
        assert_eq!(page.matches("class=\"kc-xl\"").count(), 5);
    }

    #[test]
    fn empty_and_single_point_charts_render() {
        let empty = html(|| stacked_area(&area(0, None), &count));
        assert!(empty.contains("kc-area"));
        assert!(!empty.contains("class=\"kc-col\"") && !empty.contains("kc-col live"));
        let one = html(|| stacked_area(&area(1, Some(0)), &count));
        assert_eq!(one.matches("class=\"kc-col live on\"").count(), 1);
        let bars = html(|| {
            bar_chart(
                &BarChart {
                    id: "b".to_string(),
                    width: 300.0,
                    height: 120.0,
                    bars: Vec::new(),
                    x_labels: Vec::new(),
                    label_every: 6,
                    window_label: None,
                    tips: Vec::new(),
                    hover: None,
                    label: String::new(),
                },
                &count,
                None,
            )
        });
        assert!(bars.contains("kc-bars"));
        assert!(html(|| sparkline(&[], 112.0, 42.0, Tone::Neutral)).contains("kc-spark"));
        // Flat: one line, no fill, no end dot.
        let spark = html(|| sparkline(&[5.0, 7.0], 112.0, 42.0, Tone::Critical));
        assert_eq!(spark.matches("class=\"kc-line\"").count(), 1);
        assert!(!spark.contains("kc-fill") && !spark.contains("kc-end"));
        assert!(!spark.contains("Gradient"));
    }

    #[test]
    fn bars_mark_the_window_alerts_and_huge_values() {
        let mut bars: Vec<Bar> = (0..24)
            .map(|_| Bar {
                value: 50_000.0,
                ..Bar::default()
            })
            .collect();
        bars[21].flagged = true;
        bars[21].alert = 6.0;
        bars[22].flagged = true;
        bars[0].empty = true;
        let chart = BarChart {
            id: "b".to_string(),
            width: 337.0,
            height: 138.0,
            bars,
            x_labels: (0..24).map(|hour| format!("{hour:02}:00")).collect(),
            label_every: 6,
            window_label: Some("18:31".to_string()),
            tips: (0..24).map(|_| Tip::default()).collect(),
            hover: Some(21),
            label: "Synchros".to_string(),
        };
        let page = html(|| bar_chart(&chart, &count, None));
        assert_eq!(page.matches("class=\"kc-flag\"").count(), 2);
        assert_eq!(page.matches("class=\"kc-bar-alert\"").count(), 1);
        assert_eq!(
            page.matches("class=\"kc-bar\"").count(),
            23,
            "the empty hour has no bar"
        );
        assert!(page.contains(">18:31<"));
        assert!(page.contains(">60000<"), "50 000 fits under a round top");
        assert_eq!(page.matches("kc-col live on").count(), 1);
    }

    #[test]
    fn lists_segments_rings_and_squares_render_their_marks() {
        let rows = vec![
            HBar {
                label: "checkout".to_string(),
                value: 64.0,
                value_text: "64".to_string(),
                tone: Tone::Neutral,
                tip: Some(Tip::mono(
                    "checkout",
                    vec![TipRow::new(Tone::Neutral, "64", "indisponibles")],
                )),
            },
            HBar {
                label: "batch".to_string(),
                value: 0.0,
                value_text: "0".to_string(),
                tone: Tone::Neutral,
                tip: None,
            },
        ];
        let list = html(|| hbar_list(&rows, Some(0), None));
        assert!(list.contains("width:78.00%"));
        assert!(list.contains("width:0.00%"));
        assert!(list.contains("kc-th mono"));
        let gauge = html(|| {
            ring(&Ring {
                id: "r".to_string(),
                size: 140.0,
                total: 500.0,
                parts: vec![
                    Part {
                        value: 493.0,
                        tone: Tone::Neutral,
                    },
                    Part {
                        value: 3.0,
                        tone: Tone::Critical,
                    },
                ],
                value: "493".to_string(),
                caption: "sur 500 prêts".to_string(),
                tip: None,
                hover: false,
                label: "Nœuds".to_string(),
            })
        });
        assert_eq!(gauge.matches("class=\"kc-ring-part t-neutral\"").count(), 1);
        assert_eq!(
            gauge.matches("class=\"kc-ring-part minor t-crit\"").count(),
            1
        );
        assert!(!gauge.contains("Gradient") && !gauge.contains("filter"));
        let squares: Vec<Square> = (0..38)
            .map(|index| Square {
                tone: Tone::Neutral,
                hollow: index >= 36,
                tip: None,
            })
            .collect();
        let grid = html(|| square_grid(&squares, 19, None, None, "PVC"));
        assert_eq!(grid.matches("class=\"kc-sq ").count(), 38);
        assert_eq!(grid.matches("hollow").count(), 2);
        // Flat: no color ramp along the grid.
        assert!(!grid.contains("color-mix") && !grid.contains("background-color"));
        assert!(html(|| meter("Endpoints prêts", 1.7, "97 %", None)).contains("width:100.00%"));
    }
}
