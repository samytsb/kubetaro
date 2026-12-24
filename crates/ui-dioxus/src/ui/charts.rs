//! The small line of a stat of the Issues screen: plain Rust that turns plain numbers into
//! SVG, styled by `assets/app.css` (`.kc-*` rules). No script and no chart library. The
//! charts of the Overview are not from here ([`super::overview`]).
//!
//! Missing, negative or NaN values count as 0; without values the frame is empty.

use std::fmt::Write as _;

use dioxus::prelude::*;

/// The color of a line. Each tone is a CSS class that sets `--tone` from the tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tone {
    /// The neutral series (`--text-3`): what is fine. Only problems get a color.
    Neutral,
    /// Status "critical".
    Critical,
}

impl Tone {
    /// The CSS class of the tone.
    fn class(self) -> &'static str {
        match self {
            Tone::Neutral => "t-neutral",
            Tone::Critical => "t-crit",
        }
    }
}

/// The room around the line, for its stroke and its round ends: on the sides, then above
/// and under it.
const MARGIN: (f64, f64) = (2.0, 4.0);

/// A sparkline: a smooth 1.5 px line in `tone`, flat. The line uses the whole height
/// between its own minimum and maximum; a flat series is a flat line in the middle.
/// Decorative: the stat carries the number.
pub fn sparkline(values: &[f64], width: f64, height: f64, tone: Tone) -> Element {
    let points = points(values, width, height);
    let line = smooth_line(&points);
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

/// Where the values stand in a frame of this size, from edge to edge.
fn points(values: &[f64], width: f64, height: f64) -> Vec<(f64, f64)> {
    let values: Vec<f64> = values.iter().copied().map(clean).collect();
    let low = values.iter().copied().fold(f64::INFINITY, f64::min);
    let span = values.iter().copied().fold(0.0, f64::max) - low;
    let (inner_width, inner_height) = (width - 2.0 * MARGIN.0, height - 2.0 * MARGIN.1);
    let last = values.len().saturating_sub(1);
    values
        .iter()
        .enumerate()
        .map(|(index, value)| {
            // A single point sits in the middle.
            let along = if last == 0 {
                0.5
            } else {
                index as f64 / last as f64
            };
            let up = if span > 0.0 {
                (value - low) / span
            } else {
                0.5
            };
            (
                MARGIN.0 + inner_width * along,
                height - MARGIN.1 - inner_height * up,
            )
        })
        .collect()
}

/// A value made safe for drawing: NaN, infinities and negatives become 0.
fn clean(value: f64) -> f64 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        0.0
    }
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

/// A smooth line through `points` ("M x,y C ..."); empty without points, a lone move
/// for a single point.
fn smooth_line(points: &[(f64, f64)]) -> String {
    let Some(&(x, y)) = points.first() else {
        return String::new();
    };
    let mut path = format!("M{x:.2},{y:.2}");
    let tangents = monotone_tangents(points);
    for (index, pair) in points.windows(2).enumerate() {
        let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
        let third = (x1 - x0) / 3.0;
        let (ax, ay) = (x0 + third, y0 + tangents[index] * third);
        let (bx, by) = (x1 - third, y1 - tangents[index + 1] * third);
        let _ = write!(path, " C{ax:.2},{ay:.2} {bx:.2},{by:.2} {x1:.2},{y1:.2}");
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_uses_the_whole_height_and_a_flat_one_the_middle() {
        assert_eq!(
            points(&[5.0, 7.0], 112.0, 42.0),
            vec![(2.0, 38.0), (110.0, 4.0)]
        );
        assert_eq!(points(&[5.0], 112.0, 42.0), vec![(56.0, 21.0)]);
        assert_eq!(points(&[f64::NAN, -2.0], 112.0, 42.0)[1], (110.0, 21.0));
        assert!(points(&[], 112.0, 42.0).is_empty());
    }

    #[test]
    fn smooth_paths_handle_every_size() {
        assert_eq!(smooth_line(&[]), "");
        assert_eq!(smooth_line(&[(1.0, 2.0)]), "M1.00,2.00");
        let line = smooth_line(&[(0.0, 10.0), (10.0, 0.0), (20.0, 5.0)]);
        assert!(line.starts_with("M0.00,10.00 C"));
        assert_eq!(line.matches(" C").count(), 2);
        assert!(line.ends_with("20.00,5.00"));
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
    fn a_sparkline_is_one_flat_line() {
        let spark =
            |values: &[f64], tone| dioxus_ssr::render_element(sparkline(values, 112.0, 42.0, tone));
        assert!(spark(&[], Tone::Neutral).contains("kc-spark t-neutral"));
        let line = spark(&[5.0, 7.0], Tone::Critical);
        assert!(line.contains("kc-spark t-crit"));
        assert_eq!(line.matches("class=\"kc-line\"").count(), 1);
        assert!(!line.contains("Gradient"));
    }
}
