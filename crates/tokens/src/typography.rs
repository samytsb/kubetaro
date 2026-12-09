//! Type scale, weights and line heights (Triage,
//! `docs/design/triage/direction-a-triage.html`): six sizes, 11, 12, 13, 15, 17 and
//! 20 px. The UI font is the system font (SF Pro Text on macOS) at 13 px, the mono font
//! SF Mono at 12 px ([`crate::fonts`]).
//!
//! Sizes are logical pixels (points on macOS). In-between sizes are mapped onto the
//! scale: 11.5 px to 11, 12.5 px to 12, 13.5 px to 13.

/// 11 px: keycaps, tags, small captions.
pub const FONT_SIZE_XS: f32 = 11.0;
/// 12 px: secondary text, dense table cells, legends, mono names and messages.
pub const FONT_SIZE_SM: f32 = 12.0;
/// 13 px: body text, buttons, the main bar title (semibold).
pub const FONT_SIZE_MD: f32 = 13.0;
/// 15 px: panel titles, the object name of a peek (mono), dialog titles.
pub const FONT_SIZE_LG: f32 = 15.0;
/// 17 px: a title sentence (an issue title, semibold).
pub const FONT_SIZE_TITLE: f32 = 17.0;
/// 20 px: the object name of a detail (mono), KPI values.
pub const FONT_SIZE_XL: f32 = 20.0;

/// The whole scale, smallest first. No other size is allowed.
pub const TYPE_SCALE: [f32; 6] = [
    FONT_SIZE_XS,
    FONT_SIZE_SM,
    FONT_SIZE_MD,
    FONT_SIZE_LG,
    FONT_SIZE_TITLE,
    FONT_SIZE_XL,
];

/// Line height as a multiple of the font size.
pub const LINE_HEIGHT_RATIO: f32 = 1.45;

/// Line height of headings (titles, KPI values).
pub const HEADING_LINE_HEIGHT_RATIO: f32 = 1.25;

/// Regular weight.
pub const WEIGHT_REGULAR: u16 = 400;
/// Medium weight (buttons, nav items, tags, column headers).
pub const WEIGHT_MEDIUM: u16 = 500;
/// Semibold weight (the main bar title, the context name, titles, counts): 590, the
/// semibold of SF Pro (a variable font reads it as is; Inter Tight too).
pub const WEIGHT_SEMIBOLD: u16 = 590;

/// Which family a text uses: the UI font or the monospace font.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FontRole {
    /// Proportional UI font (the system font, else Inter Tight).
    Ui,
    /// Monospace font (SF Mono, else JetBrains Mono, else Menlo).
    Mono,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_is_exactly_the_plan() {
        assert_eq!(TYPE_SCALE, [11.0, 12.0, 13.0, 15.0, 17.0, 20.0]);
    }
}
