//! The two color palettes.
//!
//! The dark palette is "Triage" (`docs/design/triage/direction-a-triage.html`), which
//! replaces "Aurore" (`docs/design/aurore/`, kept as the record): a near-black window
//! behind the sidebar ([`Palette::win`]), the content in an inset panel one step lighter
//! ([`Palette::app`]), raised surfaces for menus and drawers ([`Palette::raised`]) and
//! for dialogs, popovers and tooltips ([`Palette::pop`]), white hairlines at 6.5, 10
//! and 16 %, white washes for hover and selection, one indigo accent and the three
//! status colours with their text and wash variants. No gradient, no glass, no glow.
//!
//! Rules that still hold:
//! - every text color reaches 4.5:1 on every surface it is drawn on, marks 3:1 and the
//!   focus ring 3:1 (`tests/contrast.rs`; every surface is opaque, see
//!   [`Palette::surfaces`]);
//! - no `prod-*` token: every context is treated as production (the environment tags
//!   of the contexts are labels, named by their colour: `env-red-*`, `env-amber-bg`,
//!   `env-neutral-bg`);
//! - the `on-*` text colors for counts drawn on status fills.
//!
//! The light palette (v0.2) is kept with its previous values where a token kept its
//! meaning, so that its contrast stays tested; the Triage-only tokens get plain light
//! equivalents.

use crate::color::Rgba;

/// A color theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Theme {
    /// The dark theme, the one the app renders ([`APP_THEME`]).
    Dark,
    /// The light theme (v0.2).
    Light,
}

/// The theme the app renders: dark (the light palette is kept, its contrast tested, for v0.2).
pub const APP_THEME: Theme = Theme::Dark;

impl Theme {
    /// Both themes, dark first.
    pub const ALL: [Theme; 2] = [Theme::Dark, Theme::Light];

    /// The palette of this theme.
    pub fn palette(self) -> &'static Palette {
        match self {
            Theme::Dark => &DARK,
            Theme::Light => &LIGHT,
        }
    }

    /// The CSS `color-scheme` value: `dark` or `light`.
    pub fn css_color_scheme(self) -> &'static str {
        match self {
            Theme::Dark => "dark",
            Theme::Light => "light",
        }
    }
}

/// Every color token of one theme. Field docs say where each token is used; the CSS
/// custom property name of each field is given by [`Palette::tokens`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    /// The window behind the sidebar: the sidebar, its foot, the margin around the
    /// main panel.
    pub win: Rgba,
    /// The inset main panel (8 px from the window edges, radius 10, a 1 px `line`
    /// ring): the main bar, the pages, the docked chain panel, the chart cards.
    pub app: Rgba,
    /// Raised surfaces: drawers, menus (language, "⋯"), selects.
    pub raised: Rgba,
    /// Popped surfaces: dialogs, the context picker, tooltips.
    pub pop: Rgba,
    /// Default 1 px separators, table rows and card borders.
    pub line: Rgba,
    /// Control rings: buttons, chips, fields, popover borders.
    pub line_strong: Rgba,
    /// The strongest hairline: the chain rail, a mark on a dark track.
    pub line_3: Rgba,
    /// Primary text: names, values, titles.
    pub text_primary: Rgba,
    /// Secondary text: table cells, labels, legends, the Running status.
    pub text_secondary: Rgba,
    /// Tertiary text: column headers, hints, timestamps, the neutral chart series.
    /// Never on a tinted row.
    pub text_tertiary: Rgba,
    /// Chart grid lines.
    pub grid: Rgba,
    /// Chart axes.
    pub axis: Rgba,
    /// Hover background of rows, nav items and controls.
    pub hover_wash: Rgba,
    /// Background of the selected row or nav item (with a 2 px `accent` bar).
    pub selection_wash: Rgba,
    /// Accent: the selection bar, the search caret, the active tab mark. Marks only.
    pub accent: Rgba,
    /// Focus ring, 2 px ([`crate::layout::FOCUS_RING_WIDTH`]), the accent.
    pub focus_ring: Rgba,
    /// Halo around a focused field: the accent wash.
    pub focus_halo: Rgba,
    /// Links and text actions ("Tout voir", "Pourquoi ?"), linkified names.
    pub link: Rgba,
    /// Chart series 1.
    pub series_1: Rgba,
    /// Chart series 2.
    pub series_2: Rgba,
    /// Chart series 3.
    pub series_3: Rgba,
    /// Chart series 4 (e.g. Pending).
    pub series_4: Rgba,
    /// Chart series 5 (e.g. CrashLoopBackOff).
    pub series_5: Rgba,
    /// Status color "good": the dot of a healthy row. Marks only, not text.
    pub good: Rgba,
    /// Status color "warning" (late, stale). Marks only, not text.
    pub warning: Rgba,
    /// Status color "critical" (failing). Marks only, not text.
    pub critical: Rgba,
    /// Text in the "good" status color ("Copié").
    pub good_text: Rgba,
    /// Text in the "warning" status color (`#B54708` in the light theme).
    pub warning_text: Rgba,
    /// Text in the "critical" status color, and the raw message of a cause.
    pub critical_text: Rgba,
    /// Background tint of a failing row or banner, the failure window of a chart, and
    /// the status-change wash towards a failure.
    pub critical_wash: Rgba,
    /// Background tint of a warning badge or row ("piste probable", "TLS non
    /// vérifié", the stale watches chip), and the status-change wash towards a warning.
    pub warning_wash: Rgba,
    /// Empty cell of a status strip.
    pub cell_none: Rgba,
    /// Track of a gauge.
    pub meter_track: Rgba,
    /// Primary button background (a deeper accent: white text reaches 4.5:1 on it).
    pub button_bg: Rgba,
    /// Primary button text.
    pub button_text: Rgba,
    /// Background of a mono box: a raw condition or kubelet message, the YAML, the log
    /// lines, the diagnostic report.
    pub well: Rgba,
    /// Background of the "Cause racine" tag.
    pub critical_tag_bg: Rgba,
    /// Text of that tag.
    pub critical_tag_text: Rgba,
    /// 1 px outer ring of a popover or dialog, drawn outside its border.
    pub popover_ring: Rgba,
    /// Dims the window under an open popover (context picker), dialog or drawer.
    pub scrim: Rgba,
    /// Drop shadow of a popover ([`crate::layout::POPOVER_SHADOW_OFFSET_Y`],
    /// [`crate::layout::POPOVER_SHADOW_BLUR`]). Elevation, not a decorative glow.
    pub popover_shadow: Rgba,
    /// Text drawn on a `good` fill (count inside a segment of a state bar).
    pub on_good: Rgba,
    /// Text drawn on a `warning` fill.
    pub on_warning: Rgba,
    /// Text drawn on a `critical` fill.
    pub on_critical: Rgba,
    /// Text of the red environment tag (the PROD label of a context: the context
    /// switcher, the picker, the palette). A label only: nothing depends on it.
    pub env_red_text: Rgba,
    /// Background of the red environment tag.
    pub env_red_bg: Rgba,
    /// Background of the amber environment tag (STAGING; its text is `warning_text`).
    pub env_amber_bg: Rgba,
    /// Background of the neutral environment tags (DEV, LOCAL; their text is
    /// `text_secondary`).
    pub env_neutral_bg: Rgba,
}

/// One color token: its CSS custom property name (without `--`) and its value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorToken {
    /// CSS name without the leading `--` (`text-2`, `s1`, ...).
    pub css_name: &'static str,
    /// The color.
    pub value: Rgba,
}

/// Status color "good" of the dark palette.
pub const GOOD: Rgba = Rgba::hex(0x3FB27F);
/// Status color "warning" of the dark palette.
pub const WARNING: Rgba = Rgba::hex(0xF0B232);
/// Status color "critical" of the dark palette.
pub const CRITICAL: Rgba = Rgba::hex(0xF2555A);
/// The accent of the dark palette (indigo).
pub const ACCENT: Rgba = Rgba::hex(0x6F7BF7);

/// The inset main panel of the dark palette.
const APP: Rgba = Rgba::hex(0x111215);

/// The dark palette: Triage.
pub const DARK: Palette = Palette {
    win: Rgba::hex(0x0B0C0E),
    app: APP,
    raised: Rgba::hex(0x17181C),
    pop: Rgba::hex(0x1B1C21),
    line: Rgba::hex_alpha(0xFFFFFF, 0.065),
    line_strong: Rgba::hex_alpha(0xFFFFFF, 0.10),
    line_3: Rgba::hex_alpha(0xFFFFFF, 0.16),
    text_primary: Rgba::hex(0xE4E5E9),
    text_secondary: Rgba::hex(0xA2A5AE),
    text_tertiary: Rgba::hex(0x81858F),
    grid: Rgba::hex_alpha(0xFFFFFF, 0.05),
    axis: Rgba::hex_alpha(0xFFFFFF, 0.12),
    hover_wash: Rgba::hex_alpha(0xFFFFFF, 0.035),
    selection_wash: Rgba::hex_alpha(0xFFFFFF, 0.06),
    accent: ACCENT,
    focus_ring: ACCENT,
    focus_halo: Rgba::hex_alpha(0x6F7BF7, 0.16),
    link: Rgba::hex(0xA9B0FF),
    series_1: Rgba::hex(0x4EA7FC),
    series_2: Rgba::hex(0x8B93F8),
    series_3: Rgba::hex(0xE07BB4),
    series_4: Rgba::hex(0x3A8FD9),
    series_5: Rgba::hex(0xD2559A),
    good: GOOD,
    warning: WARNING,
    critical: CRITICAL,
    good_text: Rgba::hex(0x5CC895),
    warning_text: Rgba::hex(0xF5C661),
    critical_text: Rgba::hex(0xFF8589),
    critical_wash: Rgba::hex_alpha(0xF2555A, 0.10),
    warning_wash: Rgba::hex_alpha(0xF0B232, 0.10),
    cell_none: Rgba::hex_alpha(0xFFFFFF, 0.07),
    meter_track: Rgba::hex_alpha(0xFFFFFF, 0.07),
    button_bg: Rgba::hex(0x5965E8),
    button_text: Rgba::hex(0xFFFFFF),
    well: Rgba::hex_alpha(0x000000, 0.25),
    critical_tag_bg: Rgba::hex_alpha(0xF2555A, 0.16),
    critical_tag_text: Rgba::hex(0xFFB4B6),
    popover_ring: Rgba::hex_alpha(0x000000, 0.40),
    scrim: Rgba::hex_alpha(0x050507, 0.62),
    popover_shadow: Rgba::hex_alpha(0x000000, 0.60),
    on_good: APP,
    on_warning: APP,
    on_critical: APP,
    env_red_text: Rgba::hex(0xFFB4B6),
    env_red_bg: Rgba::hex_alpha(0xF2555A, 0.16),
    env_amber_bg: Rgba::hex_alpha(0xF0B232, 0.10),
    env_neutral_bg: Rgba::hex_alpha(0xFFFFFF, 0.07),
};

/// The light palette (v0.2).
pub const LIGHT: Palette = Palette {
    win: Rgba::hex(0xF7F8FA),
    app: Rgba::hex(0xFFFFFF),
    raised: Rgba::hex(0xF7F8FA),
    pop: Rgba::hex(0xFFFFFF),
    line: Rgba::hex(0xE8EAEE),
    line_strong: Rgba::hex(0xDCDFE5),
    line_3: Rgba::hex(0xC9CDD5),
    text_primary: Rgba::hex(0x0F1115),
    text_secondary: Rgba::hex(0x4A5160),
    text_tertiary: Rgba::hex(0x6C727E),
    grid: Rgba::hex(0xEFF1F4),
    axis: Rgba::hex(0xD5D9E0),
    hover_wash: Rgba::hex_alpha(0x0F1115, 0.04),
    selection_wash: Rgba::hex_alpha(0x635BFF, 0.08),
    accent: Rgba::hex(0x635BFF),
    focus_ring: Rgba::hex(0x635BFF),
    focus_halo: Rgba::hex_alpha(0x635BFF, 0.30),
    link: Rgba::hex(0x5146D9),
    series_1: Rgba::hex(0x2A78D6),
    series_2: Rgba::hex(0xEB6834),
    series_3: Rgba::hex(0x1BAF7A),
    series_4: Rgba::hex(0x0B7FB0),
    series_5: Rgba::hex(0xD63384),
    good: Rgba::hex(0x0CA30C),
    warning: Rgba::hex(0xFAB219),
    critical: Rgba::hex(0xD03B3B),
    good_text: Rgba::hex(0x067647),
    warning_text: Rgba::hex(0xB54708),
    critical_text: Rgba::hex(0xB42318),
    critical_wash: Rgba::hex_alpha(0xD03B3B, 0.06),
    warning_wash: Rgba::hex_alpha(0xFAB219, 0.12),
    cell_none: Rgba::hex(0xECEEF2),
    meter_track: Rgba::hex(0xEEF0F4),
    button_bg: Rgba::hex(0x0F1115),
    button_text: Rgba::hex(0xFFFFFF),
    well: Rgba::hex(0xFFFFFF),
    critical_tag_bg: Rgba::hex(0xFEF3F2),
    critical_tag_text: Rgba::hex(0xB42318),
    popover_ring: Rgba::hex_alpha(0x0F1115, 0.04),
    scrim: Rgba::hex_alpha(0x0F1115, 0.16),
    popover_shadow: Rgba::hex_alpha(0x0F1115, 0.14),
    on_good: Rgba::hex(0x0A0A0B),
    on_warning: Rgba::hex(0x0A0A0B),
    on_critical: Rgba::hex(0xFFFFFF),
    env_red_text: Rgba::hex(0xB42318),
    env_red_bg: Rgba::hex(0xFEF3F2),
    env_amber_bg: Rgba::hex(0xFFFAEB),
    env_neutral_bg: Rgba::hex(0xEEF0F3),
};

impl Palette {
    /// Every token with its CSS name, in a stable order. This table is the single
    /// mapping between the Rust field names and the CSS custom properties.
    pub fn tokens(&self) -> [ColorToken; 48] {
        let token = |css_name, value| ColorToken { css_name, value };
        [
            token("win", self.win),
            token("app", self.app),
            token("raised", self.raised),
            token("pop", self.pop),
            token("line", self.line),
            token("line-strong", self.line_strong),
            token("line-3", self.line_3),
            token("text", self.text_primary),
            token("text-2", self.text_secondary),
            token("text-3", self.text_tertiary),
            token("grid", self.grid),
            token("axis", self.axis),
            token("hover-wash", self.hover_wash),
            token("selection-wash", self.selection_wash),
            token("accent", self.accent),
            token("focus-ring", self.focus_ring),
            token("focus-halo", self.focus_halo),
            token("link", self.link),
            token("s1", self.series_1),
            token("s2", self.series_2),
            token("s3", self.series_3),
            token("s4", self.series_4),
            token("s5", self.series_5),
            token("good", self.good),
            token("warning", self.warning),
            token("critical", self.critical),
            token("good-text", self.good_text),
            token("warning-text", self.warning_text),
            token("critical-text", self.critical_text),
            token("critical-wash", self.critical_wash),
            token("warning-wash", self.warning_wash),
            token("cell-none", self.cell_none),
            token("meter-track", self.meter_track),
            token("btn-bg", self.button_bg),
            token("btn-text", self.button_text),
            token("well", self.well),
            token("critical-tag-bg", self.critical_tag_bg),
            token("critical-tag-text", self.critical_tag_text),
            token("popover-ring", self.popover_ring),
            token("scrim", self.scrim),
            token("popover-shadow-color", self.popover_shadow),
            token("on-good", self.on_good),
            token("on-warning", self.on_warning),
            token("on-critical", self.on_critical),
            token("env-red-text", self.env_red_text),
            token("env-red-bg", self.env_red_bg),
            token("env-amber-bg", self.env_amber_bg),
            token("env-neutral-bg", self.env_neutral_bg),
        ]
    }

    /// The surfaces text is drawn on, all opaque: the window behind the sidebar, the
    /// inset main panel, a raised surface (menus, drawers) and a popped one (dialogs,
    /// popovers, tooltips).
    pub fn surfaces(&self) -> [(&'static str, Rgba); 4] {
        [
            ("win", self.win),
            ("app", self.app),
            ("raised", self.raised),
            ("pop", self.pop),
        ]
    }

    /// The text colors that may sit directly on any surface of [`Palette::surfaces`].
    pub fn text_colors(&self) -> [(&'static str, Rgba); 7] {
        [
            ("text", self.text_primary),
            ("text-2", self.text_secondary),
            ("text-3", self.text_tertiary),
            ("good-text", self.good_text),
            ("warning-text", self.warning_text),
            ("critical-text", self.critical_text),
            ("link", self.link),
        ]
    }

    /// The surface charts are drawn on: the main panel (cards are flat on it).
    pub fn chart_surface(&self) -> Rgba {
        self.app
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn css_names_are_unique() {
        for theme in Theme::ALL {
            let tokens = theme.palette().tokens();
            for (index, token) in tokens.iter().enumerate() {
                let duplicates = tokens[index + 1..]
                    .iter()
                    .filter(|other| other.css_name == token.css_name)
                    .count();
                assert_eq!(duplicates, 0, "duplicate token {}", token.css_name);
            }
        }
    }

    #[test]
    fn light_keeps_the_plan_corrections() {
        assert_eq!(LIGHT.text_tertiary, Rgba::hex(0x6C727E));
        assert_eq!(LIGHT.raised, Rgba::hex(0xF7F8FA));
        assert_eq!(LIGHT.warning_text, Rgba::hex(0xB54708));
    }

    #[test]
    fn dark_is_triage() {
        assert_eq!(DARK.win, Rgba::hex(0x0B0C0E));
        assert_eq!(DARK.app, Rgba::hex(0x111215));
        assert_eq!(DARK.raised, Rgba::hex(0x17181C));
        assert_eq!(DARK.pop, Rgba::hex(0x1B1C21));
        assert_eq!(
            [DARK.line, DARK.line_strong, DARK.line_3],
            [
                Rgba::hex_alpha(0xFFFFFF, 0.065),
                Rgba::hex_alpha(0xFFFFFF, 0.10),
                Rgba::hex_alpha(0xFFFFFF, 0.16)
            ]
        );
        assert_eq!(DARK.hover_wash, Rgba::hex_alpha(0xFFFFFF, 0.035));
        assert_eq!(DARK.selection_wash, Rgba::hex_alpha(0xFFFFFF, 0.06));
        assert_eq!(
            [DARK.text_primary, DARK.text_secondary, DARK.text_tertiary],
            [
                Rgba::hex(0xE4E5E9),
                Rgba::hex(0xA2A5AE),
                Rgba::hex(0x81858F)
            ]
        );
        assert_eq!(DARK.accent, Rgba::hex(0x6F7BF7));
        assert_eq!(DARK.link, Rgba::hex(0xA9B0FF));
        assert_eq!(DARK.critical, Rgba::hex(0xF2555A));
        assert_eq!(DARK.critical_text, Rgba::hex(0xFF8589));
        assert_eq!(DARK.critical_wash, Rgba::hex_alpha(0xF2555A, 0.10));
        assert_eq!(DARK.warning, Rgba::hex(0xF0B232));
        assert_eq!(DARK.warning_text, Rgba::hex(0xF5C661));
        assert_eq!(DARK.warning_wash, Rgba::hex_alpha(0xF0B232, 0.10));
        assert_eq!(DARK.good, Rgba::hex(0x3FB27F));
    }

    #[test]
    fn removed_tokens_stay_removed() {
        // No prod-* token (every context is treated as production); no gradient, glass
        // or aurora token, no glow, and no window shadow (macOS draws it).
        let forbidden = [
            "prod",
            "h1-",
            "glow",
            "aurora",
            "glass",
            "tile",
            "chrome",
            "sidebar",
            "statusbar",
        ];
        for theme in Theme::ALL {
            for token in theme.palette().tokens() {
                assert_ne!(token.css_name, "shadow");
                for word in forbidden {
                    assert!(
                        !token.css_name.contains(word),
                        "{} must not exist",
                        token.css_name
                    );
                }
            }
        }
    }

    #[test]
    fn surfaces_are_opaque() {
        for theme in Theme::ALL {
            for (name, surface) in theme.palette().surfaces() {
                assert!(surface.is_opaque(), "{theme:?} {name}");
            }
        }
    }

    #[test]
    fn the_app_renders_the_dark_theme() {
        assert_eq!(APP_THEME, Theme::Dark);
        assert_eq!(APP_THEME.palette().app, Rgba::hex(0x111215));
    }
}
