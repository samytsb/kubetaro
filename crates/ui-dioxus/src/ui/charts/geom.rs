//! Geometry of the chart kit: round axes, plot frames, stacking, smooth paths, shares,
//! ring arcs. Pure functions over plain numbers, tested without a webview.
//!
//! Every function accepts empty data, a single point, zero, NaN and very large values
//! (50 000 Pods) without panicking: a missing or invalid value counts as 0.

use std::fmt::Write as _;

/// A value made safe for drawing: NaN, infinities and negatives become 0.
pub fn clean(value: f64) -> f64 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        0.0
    }
}

/// A round value axis from 0 to `top`, in `steps` equal steps of `step`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Axis {
    /// The top of the axis (the largest tick).
    pub top: f64,
    /// The distance between two ticks.
    pub step: f64,
    /// Number of steps (ticks minus one).
    pub steps: u32,
}

impl Axis {
    /// The tick values, 0 first.
    pub fn ticks(&self) -> Vec<f64> {
        (0..=self.steps)
            .map(|index| self.step * f64::from(index))
            .collect()
    }
}

/// The round factors of a step, times a power of ten.
const STEP_FACTORS: [f64; 10] = [1.0, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0];

/// The round axis that holds `max` in `steps` steps (at least one). Steps are whole
/// numbers (the charts count objects): 690 in 4 steps gives 0, 200, 400, 600, 800;
/// 50 000 gives 0 to 60 000 by 15 000. An empty chart gets the axis 0 to `steps`.
pub fn nice_axis(max: f64, steps: u32) -> Axis {
    let steps = steps.max(1);
    let max = clean(max);
    if max == 0.0 {
        return Axis {
            top: f64::from(steps),
            step: 1.0,
            steps,
        };
    }
    let raw = max / f64::from(steps);
    let power = 10f64.powf(raw.log10().floor());
    let step = STEP_FACTORS
        .iter()
        .map(|factor| factor * power)
        .find(|step| *step >= raw * (1.0 - 1e-9))
        .unwrap_or(10.0 * power)
        .max(1.0)
        .round();
    Axis {
        top: step * f64::from(steps),
        step,
        steps,
    }
}

/// The drawing area of an SVG chart, in pixels: the whole SVG and the margins kept for
/// the axis labels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plot {
    /// Width of the SVG.
    pub width: f64,
    /// Height of the SVG.
    pub height: f64,
    /// Room on the left (y labels).
    pub left: f64,
    /// Room on the right (end dots).
    pub right: f64,
    /// Room on top (the top tick label).
    pub top: f64,
    /// Room at the bottom (x labels).
    pub bottom: f64,
}

impl Plot {
    /// Left edge of the plot.
    pub fn x0(&self) -> f64 {
        self.left
    }

    /// Right edge of the plot (never left of [`Plot::x0`]).
    pub fn x1(&self) -> f64 {
        (self.width - self.right).max(self.left)
    }

    /// Top edge of the plot.
    pub fn y_top(&self) -> f64 {
        self.top
    }

    /// The base line (value 0), never above [`Plot::y_top`].
    pub fn y_base(&self) -> f64 {
        (self.height - self.bottom).max(self.top)
    }

    /// Width of the plot.
    pub fn inner_width(&self) -> f64 {
        self.x1() - self.x0()
    }

    /// Height of the plot.
    pub fn inner_height(&self) -> f64 {
        self.y_base() - self.y_top()
    }

    /// The x of point `index` of `count` points spread from edge to edge; a single
    /// point sits in the middle.
    pub fn x_point(&self, index: usize, count: usize) -> f64 {
        if count <= 1 {
            return self.x0() + self.inner_width() / 2.0;
        }
        self.x0() + self.inner_width() * index as f64 / (count - 1) as f64
    }

    /// The y of `value` on `axis`, clamped to the plot.
    pub fn y_value(&self, value: f64, axis: &Axis) -> f64 {
        let share = share(value, axis.top);
        self.y_base() - share * self.inner_height()
    }

    /// The band of bar `index` of `count` bars: its left edge and width.
    pub fn band(&self, index: usize, count: usize) -> (f64, f64) {
        if count == 0 {
            return (self.x0(), 0.0);
        }
        let width = self.inner_width() / count as f64;
        (self.x0() + width * index as f64, width)
    }

    /// The hover column of point `index` of `count`: from half way to the previous
    /// point to half way to the next one, the plot edges for the first and last.
    pub fn column(&self, index: usize, count: usize) -> (f64, f64) {
        if count <= 1 {
            return (self.x0(), self.inner_width());
        }
        let x = self.x_point(index, count);
        let half = self.inner_width() / (count - 1) as f64 / 2.0;
        let from = (x - half).max(self.x0());
        let to = (x + half).min(self.x1());
        (from, to - from)
    }
}

/// `value / max`, between 0 and 1; 0 when `max` is not positive.
pub fn share(value: f64, max: f64) -> f64 {
    let max = clean(max);
    if max == 0.0 {
        return 0.0;
    }
    (clean(value) / max).clamp(0.0, 1.0)
}

/// The largest value of a list (0 for an empty list).
pub fn max_of(values: &[f64]) -> f64 {
    values.iter().copied().map(clean).fold(0.0, f64::max)
}

/// The cumulative tops of stacked series, bottom series first: `tops[s][i]` is the sum
/// of series `0..=s` at point `i`. Every series is padded with zeros to the longest one.
pub fn stack(series: &[Vec<f64>]) -> Vec<Vec<f64>> {
    let count = series.iter().map(Vec::len).max().unwrap_or(0);
    let mut running = vec![0.0; count];
    series
        .iter()
        .map(|values| {
            for (index, total) in running.iter_mut().enumerate() {
                *total += clean(values.get(index).copied().unwrap_or(0.0));
            }
            running.clone()
        })
        .collect()
}

/// The tangents of a monotone cubic interpolation (Fritsch and Carlson): the curve
/// never overshoots between two points, so an area never dips under its base line.
fn monotone_tangents(points: &[(f64, f64)]) -> Vec<f64> {
    let count = points.len();
    if count < 2 {
        return vec![0.0; count];
    }
    let slopes: Vec<f64> = points
        .windows(2)
        .map(|pair| {
            let width = pair[1].0 - pair[0].0;
            if width.abs() < f64::EPSILON {
                0.0
            } else {
                (pair[1].1 - pair[0].1) / width
            }
        })
        .collect();
    let mut tangents = vec![0.0; count];
    tangents[0] = slopes[0];
    tangents[count - 1] = slopes[count - 2];
    for index in 1..count - 1 {
        let (before, after) = (slopes[index - 1], slopes[index]);
        tangents[index] = if before * after <= 0.0 {
            0.0
        } else {
            (before + after) / 2.0
        };
    }
    for (index, slope) in slopes.iter().enumerate() {
        if slope.abs() < f64::EPSILON {
            tangents[index] = 0.0;
            tangents[index + 1] = 0.0;
            continue;
        }
        let a = tangents[index] / slope;
        let b = tangents[index + 1] / slope;
        let length = a * a + b * b;
        if length > 9.0 {
            let scale = 3.0 / length.sqrt();
            tangents[index] = scale * a * slope;
            tangents[index + 1] = scale * b * slope;
        }
    }
    tangents
}

/// Appends the cubic segments that go through `points` (already at the first point).
fn push_segments(path: &mut String, points: &[(f64, f64)], tangents: &[f64], reverse: bool) {
    let segment = |from: usize, to: usize| {
        let (x0, y0) = points[from];
        let (x1, y1) = points[to];
        let third = (x1 - x0) / 3.0;
        (
            (x0 + third, y0 + tangents[from] * third),
            (x1 - third, y1 - tangents[to] * third),
            (x1, y1),
        )
    };
    let count = points.len();
    let pairs: Vec<(usize, usize)> = if reverse {
        (1..count).rev().map(|index| (index, index - 1)).collect()
    } else {
        (1..count).map(|index| (index - 1, index)).collect()
    };
    for (from, to) in pairs {
        let ((ax, ay), (bx, by), (x, y)) = segment(from, to);
        let _ = write!(path, " C{ax:.2},{ay:.2} {bx:.2},{by:.2} {x:.2},{y:.2}");
    }
}

/// A smooth line through `points` ("M x,y C ..."); empty without points, a lone move
/// for a single point.
pub fn smooth_line(points: &[(f64, f64)]) -> String {
    let Some(&(x, y)) = points.first() else {
        return String::new();
    };
    let mut path = format!("M{x:.2},{y:.2}");
    if points.len() > 1 {
        push_segments(&mut path, points, &monotone_tangents(points), false);
    }
    path
}

/// A closed smooth area between an upper and a lower line of the same points (left to
/// right): along the upper line, then back along the lower one. Empty under two points.
pub fn smooth_area(upper: &[(f64, f64)], lower: &[(f64, f64)]) -> String {
    if upper.len() < 2 || lower.len() != upper.len() {
        return String::new();
    }
    let mut path = smooth_line(upper);
    let Some(&(x, y)) = lower.last() else {
        return String::new();
    };
    let _ = write!(path, " L{x:.2},{y:.2}");
    push_segments(&mut path, lower, &monotone_tangents(lower), true);
    path.push_str(" Z");
    path
}

/// One arc of a ring gauge, as the dash of a circle's stroke: its length along the
/// circle and where it starts (both in pixels along the circumference).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArcDash {
    /// Length of the arc.
    pub length: f64,
    /// Distance from the start of the circle (the top) to the start of the arc.
    pub start: f64,
}

/// The arcs of a ring gauge: one per part, in order, clockwise from the top, each
/// `part / total` of the circle minus a `gap`. A part above zero gets at least
/// `min_length` so that 1 NotReady node out of 500 stays visible; the first part (the
/// main one) gives up that room. Zero parts get a zero length.
pub fn ring_arcs(
    total: f64,
    parts: &[f64],
    circumference: f64,
    gap: f64,
    min_length: f64,
) -> Vec<ArcDash> {
    let total = clean(total).max(parts.iter().copied().map(clean).sum());
    let mut lengths: Vec<f64> = parts
        .iter()
        .map(|part| {
            let value = clean(*part);
            if value == 0.0 || total == 0.0 {
                return 0.0;
            }
            (value / total * circumference - gap).max(min_length)
        })
        .collect();
    let used: f64 = lengths.iter().sum::<f64>()
        + gap * lengths.iter().filter(|length| **length > 0.0).count() as f64;
    if used > circumference
        && let Some(first) = lengths.first_mut()
    {
        *first = (*first - (used - circumference)).max(0.0);
    }
    let mut start = 0.0;
    lengths
        .into_iter()
        .map(|length| {
            let arc = ArcDash { length, start };
            if length > 0.0 {
                start += length + gap;
            }
            arc
        })
        .collect()
}

/// The estimated width of an 11 px axis label (tabular figures), in pixels.
pub fn tick_width(text: &str) -> f64 {
    const CHAR_WIDTH: f64 = 6.4;
    text.chars().count() as f64 * CHAR_WIDTH
}

/// Which x labels are drawn: every `every`-th non-empty label, minus any label that
/// would overlap the last one kept (labels are centred on their x, with `GAP` pixels
/// between two of them). A narrow chart thus shows every other label instead of a
/// run of overlapping text.
pub fn shown_labels(labels: &[(f64, &str)], every: usize) -> Vec<bool> {
    const GAP: f64 = 10.0;
    let mut kept_right = f64::NEG_INFINITY;
    labels
        .iter()
        .enumerate()
        .map(|(index, (x, text))| {
            if text.is_empty() || every == 0 || index % every != 0 {
                return false;
            }
            let half = tick_width(text) / 2.0;
            if x - half < kept_right + GAP {
                return false;
            }
            kept_right = x + half;
            true
        })
        .collect()
}

/// Where a tooltip opens next to a mark at `x` in a chart `width` wide: on its right in
/// the left part of the chart, on its left otherwise, so that it stays inside the card.
pub fn tip_on_right(x: f64, width: f64) -> bool {
    x < width * 0.55
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLOT: Plot = Plot {
        width: 532.0,
        height: 156.0,
        left: 34.0,
        right: 6.0,
        top: 8.0,
        bottom: 20.0,
    };

    #[test]
    fn axes_are_round_and_hold_the_maximum() {
        let axis = nice_axis(690.0, 4);
        assert_eq!(axis.ticks(), vec![0.0, 200.0, 400.0, 600.0, 800.0]);
        assert_eq!(nice_axis(70.0, 2).ticks(), vec![0.0, 40.0, 80.0]);
        let huge = nice_axis(50_000.0, 4);
        assert_eq!(huge.top, 60_000.0);
        assert!(huge.top >= 50_000.0);
        assert_eq!(nice_axis(49_310.0, 4).step, 15_000.0);
        for max in [1.0, 3.0, 7.0, 99.0, 101.0, 1_234.0, 987_654.0] {
            let axis = nice_axis(max, 4);
            assert!(axis.top >= max, "{max} fits in {axis:?}");
            assert!(
                axis.top < max * 2.5 + 4.0,
                "{max} gives a tight axis {axis:?}"
            );
            assert_eq!(axis.step.fract(), 0.0, "whole steps");
        }
    }

    #[test]
    fn an_empty_or_invalid_maximum_gives_a_small_axis() {
        for max in [0.0, -3.0, f64::NAN, f64::INFINITY] {
            let axis = nice_axis(max, 2);
            assert_eq!(axis.ticks(), vec![0.0, 1.0, 2.0], "{max}");
        }
        assert_eq!(nice_axis(5.0, 0).steps, 1);
    }

    #[test]
    fn points_spread_from_edge_to_edge() {
        assert_eq!(PLOT.x_point(0, 25), 34.0);
        assert_eq!(PLOT.x_point(24, 25), 526.0);
        assert_eq!(PLOT.x_point(0, 1), 34.0 + 492.0 / 2.0);
        let axis = nice_axis(800.0, 4);
        assert_eq!(PLOT.y_value(0.0, &axis), 136.0);
        assert_eq!(PLOT.y_value(800.0, &axis), 8.0);
        assert_eq!(PLOT.y_value(1e9, &axis), 8.0, "clamped to the top");
        assert_eq!(PLOT.y_value(f64::NAN, &axis), 136.0);
    }

    #[test]
    fn columns_tile_the_plot() {
        let count = 24;
        let mut right = PLOT.x0();
        for index in 0..count {
            let (from, width) = PLOT.column(index, count);
            assert!((from - right).abs() < 1e-9, "no gap before column {index}");
            right = from + width;
        }
        assert!((right - PLOT.x1()).abs() < 1e-9);
        assert_eq!(PLOT.column(0, 1), (34.0, 492.0));
        let (x, width) = PLOT.band(23, 24);
        assert!((x + width - PLOT.x1()).abs() < 1e-9);
        assert_eq!(PLOT.band(0, 0).1, 0.0);
    }

    #[test]
    fn a_tiny_plot_never_inverts() {
        let tiny = Plot {
            width: 10.0,
            height: 10.0,
            ..PLOT
        };
        assert!(tiny.x1() >= tiny.x0());
        assert!(tiny.y_base() >= tiny.y_top());
        assert_eq!(tiny.inner_width(), 0.0);
    }

    #[test]
    fn stacking_adds_series_bottom_first() {
        let tops = stack(&[vec![214.0, 10.0], vec![66.0, 5.0], vec![410.0, 1.0, 7.0]]);
        assert_eq!(tops[0], vec![214.0, 10.0, 0.0]);
        assert_eq!(tops[1], vec![280.0, 15.0, 0.0]);
        assert_eq!(tops[2], vec![690.0, 16.0, 7.0]);
        assert!(stack(&[]).is_empty());
        assert_eq!(stack(&[vec![f64::NAN, -2.0]]), vec![vec![0.0, 0.0]]);
        let huge = stack(&[vec![49_310.0], vec![690.0]]);
        assert_eq!(huge[1], vec![50_000.0]);
    }

    #[test]
    fn smooth_paths_handle_every_size() {
        assert_eq!(smooth_line(&[]), "");
        assert_eq!(smooth_line(&[(1.0, 2.0)]), "M1.00,2.00");
        let line = smooth_line(&[(0.0, 10.0), (10.0, 0.0), (20.0, 5.0)]);
        assert!(line.starts_with("M0.00,10.00 C"));
        assert_eq!(line.matches(" C").count(), 2);
        assert!(line.ends_with("20.00,5.00"));
        assert_eq!(smooth_area(&[(0.0, 1.0)], &[(0.0, 2.0)]), "");
        let area = smooth_area(&[(0.0, 1.0), (10.0, 1.0)], &[(0.0, 5.0), (10.0, 5.0)]);
        assert!(area.starts_with("M0.00,1.00"));
        assert!(area.contains(" L10.00,5.00"));
        assert!(area.ends_with("0.00,5.00 Z"));
    }

    #[test]
    fn a_monotone_curve_never_overshoots() {
        // A flat run then a jump: the control points stay inside the range of y.
        let points = [
            (0.0, 100.0),
            (10.0, 100.0),
            (20.0, 100.0),
            (30.0, 0.0),
            (40.0, 0.0),
        ];
        let tangents = monotone_tangents(&points);
        for (index, pair) in points.windows(2).enumerate() {
            let third = (pair[1].0 - pair[0].0) / 3.0;
            let a = pair[0].1 + tangents[index] * third;
            let b = pair[1].1 - tangents[index + 1] * third;
            for control in [a, b] {
                assert!((0.0..=100.0).contains(&control), "{control} overshoots");
            }
        }
    }

    #[test]
    fn shares_are_clamped() {
        assert_eq!(share(64.0, 64.0), 1.0);
        assert_eq!(share(32.0, 64.0), 0.5);
        assert_eq!(share(5.0, 0.0), 0.0);
        assert_eq!(share(-1.0, 10.0), 0.0);
        assert_eq!(share(1e12, 50_000.0), 1.0);
        assert_eq!(max_of(&[]), 0.0);
        assert_eq!(max_of(&[3.0, f64::NAN, 9.0]), 9.0);
    }

    #[test]
    fn ring_arcs_keep_small_parts_visible() {
        let circumference = 2.0 * std::f64::consts::PI * 58.0;
        let arcs = ring_arcs(500.0, &[493.0, 5.0, 2.0], circumference, 2.0, 3.0);
        assert_eq!(arcs.len(), 3);
        assert_eq!(arcs[0].start, 0.0);
        assert!(arcs[1].length >= 3.0 && arcs[2].length >= 3.0);
        let end = arcs[2].start + arcs[2].length;
        assert!(end <= circumference + 1e-9, "the arcs fit: {end}");
        assert!(arcs[1].start > arcs[0].length);
        // Nothing to draw.
        let empty = ring_arcs(0.0, &[0.0, 0.0], circumference, 2.0, 3.0);
        assert!(empty.iter().all(|arc| arc.length == 0.0));
        // One part takes the whole circle but its gap.
        let full = ring_arcs(10.0, &[10.0], circumference, 2.0, 3.0);
        assert!((full[0].length - (circumference - 2.0)).abs() < 1e-9);
        // Huge counts.
        let huge = ring_arcs(50_000.0, &[49_999.0, 1.0], circumference, 2.0, 3.0);
        assert!(huge[1].length >= 3.0);
        assert!(huge[1].start + huge[1].length <= circumference + 1e-9);
    }

    #[test]
    fn tips_open_inside_the_chart() {
        assert!(tip_on_right(10.0, 300.0));
        assert!(!tip_on_right(290.0, 300.0));
    }

    #[test]
    fn crowded_x_labels_are_thinned() {
        // Four hour labels 120 px apart all fit.
        let wide: Vec<(f64, &str)> = [0.0, 120.0, 240.0, 360.0]
            .iter()
            .map(|x| (*x, "18:00"))
            .collect();
        assert_eq!(shown_labels(&wide, 1), vec![true; 4]);
        // 34 px apart, every other one is dropped.
        let narrow: Vec<(f64, &str)> = [0.0, 34.0, 68.0, 102.0]
            .iter()
            .map(|x| (*x, "18:00"))
            .collect();
        assert_eq!(shown_labels(&narrow, 1), vec![true, false, true, false]);
        // Empty labels and the `every` step are kept as before.
        let sparse = [(0.0, "a"), (50.0, ""), (100.0, "b"), (150.0, "c")];
        assert_eq!(shown_labels(&sparse, 2), vec![true, false, true, false]);
        assert_eq!(shown_labels(&sparse, 0), vec![false; 4]);
    }
}
