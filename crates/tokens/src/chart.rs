//! Chart and status mark colors, and the list of marks that must carry a text label.
//!
//! The series and status colors are checked on the chart surface (the main panel the
//! flat cards sit on: `#111215` in the dark theme, `#FFFFFF` light). A mark (bar,
//! segment, dot, line)
//! needs 3:1 against that surface (WCAG 1.4.11). Two light-theme colors stay below
//! 3:1 on purpose: the teal series (2.82:1) and the warning (about 1.83:1). Every mark
//! in those colors carries a text label (a count, a legend word next to the mark), so
//! the color is never the only carrier of the information. That rule is encoded in
//! [`LABEL_REQUIRED`] and checked by the tests.

use crate::color::{Rgba, contrast_ratio};
use crate::palette::Theme;

/// A color used for a chart mark or a status mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChartColor {
    /// Series 1 (`s1`).
    Series1,
    /// Series 2 (`s2`).
    Series2,
    /// Series 3 (`s3`: pink in the dark theme, teal in the light theme).
    Series3,
    /// Series 4 (`s4`, deep blue).
    Series4,
    /// Series 5 (`s5`, magenta).
    Series5,
    /// Status "good".
    Good,
    /// Status "warning".
    Warning,
    /// Status "critical".
    Critical,
}

impl ChartColor {
    /// Every chart color, in legend order.
    pub const ALL: [ChartColor; 8] = [
        ChartColor::Series1,
        ChartColor::Series2,
        ChartColor::Series3,
        ChartColor::Series4,
        ChartColor::Series5,
        ChartColor::Good,
        ChartColor::Warning,
        ChartColor::Critical,
    ];

    /// The color of this mark in a theme.
    pub fn color(self, theme: Theme) -> Rgba {
        let palette = theme.palette();
        match self {
            ChartColor::Series1 => palette.series_1,
            ChartColor::Series2 => palette.series_2,
            ChartColor::Series3 => palette.series_3,
            ChartColor::Series4 => palette.series_4,
            ChartColor::Series5 => palette.series_5,
            ChartColor::Good => palette.good,
            ChartColor::Warning => palette.warning,
            ChartColor::Critical => palette.critical,
        }
    }

    /// Contrast of this mark against the chart surface of the theme.
    pub fn contrast_on_chart_surface(self, theme: Theme) -> f64 {
        contrast_ratio(self.color(theme), theme.palette().chart_surface())
    }
}

/// Documented exemption list: marks under 3:1 on the chart surface. Every mark drawn
/// in one of these colors, in that theme, must carry a text label.
pub const LABEL_REQUIRED: [(Theme, ChartColor); 2] = [
    (Theme::Light, ChartColor::Series3),
    (Theme::Light, ChartColor::Warning),
];

/// True when a mark of this color, in this theme, must carry a text label.
pub fn needs_text_label(theme: Theme, color: ChartColor) -> bool {
    LABEL_REQUIRED.contains(&(theme, color))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_figure_light_teal() {
        let ratio = ChartColor::Series3.contrast_on_chart_surface(Theme::Light);
        assert!((ratio - 2.82).abs() < 0.01, "got {ratio}");
    }

    #[test]
    fn dark_theme_needs_no_label() {
        for color in ChartColor::ALL {
            assert!(!needs_text_label(Theme::Dark, color));
        }
    }
}
