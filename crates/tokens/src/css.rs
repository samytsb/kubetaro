//! CSS custom properties for the UI, generated from the token constants, so that the
//! stylesheet and the Rust code have one source.
//!
//! Names are short kebab-case words (`--app`, `--text-2`, `--s1`, ...). Sizes are in
//! `px`, durations in `ms`.

use std::fmt::Write as _;
use std::time::Duration;

use crate::fonts::{FontPlan, font_plan};
use crate::layout;
use crate::motion::{self, Easing, Movement};
use crate::typography::{self, FontRole};

/// The `:root { ... }` block, with the fonts found by [`crate::fonts::font_plan`], followed by
/// the reduce-motion rule. It has no colour: they follow the mode, on `.app`
/// ([`crate::room::css_room`]).
pub fn css_root() -> String {
    css_root_with_fonts(&font_plan())
}

/// Same as [`css_root`] with an explicit font plan (used by tests and by a UI that
/// already computed its plan).
pub fn css_root_with_fonts(fonts: &FontPlan) -> String {
    let mut css = String::from(":root {\n");
    push_var(&mut css, "ui", &fonts.css_family(FontRole::Ui));
    push_var(&mut css, "mono", &fonts.css_family(FontRole::Mono));
    push_type_scale(&mut css);
    push_spacing(&mut css);
    push_sizes(&mut css);
    push_motion(&mut css);
    css.push_str("}\n");
    css.push_str(&reduced_motion_rule());
    css
}

/// Font sizes, weights and the line height ratio.
fn push_type_scale(css: &mut String) {
    let sizes = [
        ("fs-xs", typography::FONT_SIZE_XS),
        ("fs-sm", typography::FONT_SIZE_SM),
        ("fs-md", typography::FONT_SIZE_MD),
        ("fs-lg", typography::FONT_SIZE_LG),
        ("fs-title", typography::FONT_SIZE_TITLE),
        ("fs-xl", typography::FONT_SIZE_XL),
    ];
    for (name, size) in sizes {
        push_var(css, name, &px(size));
    }
    push_var(css, "lh", &typography::LINE_HEIGHT_RATIO.to_string());
    push_var(
        css,
        "lh-heading",
        &typography::HEADING_LINE_HEIGHT_RATIO.to_string(),
    );
    push_var(css, "fw-regular", &typography::WEIGHT_REGULAR.to_string());
    push_var(css, "fw-medium", &typography::WEIGHT_MEDIUM.to_string());
    push_var(css, "fw-semibold", &typography::WEIGHT_SEMIBOLD.to_string());
}

/// The 4 px spacing steps and the radii.
fn push_spacing(css: &mut String) {
    for steps in [1, 2, 3, 4, 5, 6, 8] {
        push_var(css, &format!("space-{steps}"), &px(layout::space(steps)));
    }
    let radii = [
        ("radius-xs", layout::RADIUS_XS),
        ("radius-sm", layout::RADIUS_SM),
        ("radius-md", layout::RADIUS_MD),
        ("radius-lg", layout::RADIUS_LG),
        ("radius-panel", layout::RADIUS_PANEL),
        ("radius-xl", layout::RADIUS_XL),
        ("radius-pill", layout::RADIUS_PILL),
    ];
    for (name, radius) in radii {
        push_var(css, name, &px(radius));
    }
}

/// Fixed sizes of the layout.
fn push_sizes(css: &mut String) {
    let sizes = [
        ("border", layout::BORDER_WIDTH),
        ("focus-ring-width", layout::FOCUS_RING_WIDTH),
        ("focus-ring-offset", layout::FOCUS_RING_OFFSET),
        ("focus-halo-width", layout::FOCUS_HALO_WIDTH),
        ("row-h", layout::TABLE_ROW_HEIGHT),
        ("header-row-h", layout::TABLE_HEADER_HEIGHT),
        ("cell-px", layout::TABLE_CELL_PADDING_X),
        ("control-h", layout::CONTROL_HEIGHT),
        ("button-h", layout::BUTTON_HEIGHT),
        ("icon-button", layout::ICON_BUTTON_SIZE),
        ("keycap", layout::KEYCAP_SIZE),
        ("sidebar-w", layout::SIDEBAR_WIDTH),
        ("main-inset", layout::MAIN_INSET),
        ("mainbar-h", layout::MAIN_BAR_HEIGHT),
        ("content-pad", layout::CONTENT_PADDING),
        ("section-gap", layout::SECTION_GAP),
        ("fbar-h", layout::FILTER_BAR_HEIGHT),
        ("drawer-w", layout::DRAWER_WIDTH),
        ("drawer-min-w", layout::DRAWER_MIN_WIDTH),
        ("drawer-max-w", layout::DRAWER_MAX_WIDTH),
        ("issue-pane-w", layout::ISSUE_PANE_WIDTH),
        ("issue-row-h", layout::ISSUE_ROW_HEIGHT),
        ("group-h", layout::GROUP_HEADER_HEIGHT),
        ("picker-w", layout::CONTEXT_PICKER_WIDTH),
        ("picker-top", layout::CONTEXT_PICKER_TOP),
        ("picker-row-h", layout::CONTEXT_PICKER_ROW_HEIGHT),
        ("detail-side-w", layout::DETAIL_SIDE_WIDTH),
        ("log-line-h", layout::LOG_LINE_HEIGHT),
    ];
    for (name, size) in sizes {
        push_var(css, name, &px(size));
    }
}

/// Durations and easing curves of the movements.
fn push_motion(css: &mut String) {
    for movement in Movement::ALL {
        push_var(css, duration_var(movement), &ms(movement.nominal()));
    }
    push_var(css, "ease-out", Easing::EaseOut.css());
    push_var(css, "ease-linear", Easing::Linear.css());
}

/// The rule that zeroes every duration when the OS asks for reduced motion.
fn reduced_motion_rule() -> String {
    let mut css = String::from("@media (prefers-reduced-motion: reduce) {\n  :root {\n");
    for movement in Movement::ALL {
        let zero = ms(motion::duration(movement, true));
        let _ = writeln!(css, "    --{}: {zero};", duration_var(movement));
    }
    css.push_str("  }\n}\n");
    css
}

/// CSS custom property name (without `--`) of a movement's duration.
fn duration_var(movement: Movement) -> &'static str {
    match movement {
        Movement::ChainStagger => "dur-chain-stagger",
        Movement::ChainReveal => "dur-chain-reveal",
        Movement::PanelOpen => "dur-panel",
        Movement::StatusWash => "dur-status-wash",
        Movement::ChartEntry => "dur-chart-entry",
        Movement::Hover => "dur-hover",
    }
}

/// Appends `  --name: value;`.
fn push_var(css: &mut String, name: &str, value: &str) {
    let _ = writeln!(css, "  --{name}: {value};");
}

/// `12` to `12px`.
fn px(value: f32) -> String {
    format!("{value}px")
}

/// A duration in whole milliseconds, `160ms`.
fn ms(value: Duration) -> String {
    format!("{}ms", value.as_millis())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fonts::font_plan_in;
    use std::path::Path;

    fn system_fonts() -> FontPlan {
        font_plan_in(Path::new("/nonexistent/kd-tokens/fonts"))
    }

    #[test]
    fn the_root_has_the_source_values() {
        let css = css_root_with_fonts(&system_fonts());
        assert!(css.starts_with(":root {\n  --ui: "));
        assert!(css.contains("  --row-h: 34px;\n"));
        assert!(css.contains("  --header-row-h: 27px;\n"));
        assert!(css.contains("  --fbar-h: 44px;\n"));
        assert!(css.contains("  --drawer-w: 560px;\n"));
        assert!(css.contains("  --drawer-min-w: 440px;\n"));
        assert!(css.contains("  --detail-side-w: 330px;\n"));
        assert!(css.contains("  --log-line-h: 22px;\n"));
        assert!(css.contains("  --fs-md: 13px;\n"));
        assert!(css.contains("  --fs-title: 17px;\n"));
        assert!(css.contains("  --fw-semibold: 590;\n"));
        assert!(css.contains("  --radius-panel: 10px;\n"));
        assert!(css.contains("  --radius-xl: 12px;\n"));
        assert!(css.contains("  --sidebar-w: 216px;\n"));
        assert!(css.contains("  --mainbar-h: 48px;\n"));
        assert!(css.contains("  --keycap: 18px;\n"));
        assert!(css.contains("  --dur-chain-stagger: 60ms;\n"));
        assert!(css.contains("  --dur-status-wash: 600ms;\n"));
        assert!(css.contains("  --dur-hover: 140ms;\n"));
        assert!(css.contains("  --ui: -apple-system"));
    }

    #[test]
    fn the_root_has_no_colour() {
        let css = css_root_with_fonts(&system_fonts());
        assert!(!css.contains('#') && !css.contains("rgba("), "{css}");
    }

    #[test]
    fn table_grids_come_from_the_layout_fractions() {
        let css = css_root_with_fonts(&system_fonts());
        assert!(css.contains("  --cell-px: 8px;\n"));
    }

    #[test]
    fn reduced_motion_zeroes_durations() {
        let css = css_root_with_fonts(&system_fonts());
        let (_, reduced) = css
            .split_once("@media (prefers-reduced-motion: reduce)")
            .expect("reduce-motion rule");
        for name in [
            "dur-chain-stagger",
            "dur-chain-reveal",
            "dur-panel",
            "dur-status-wash",
            "dur-chart-entry",
            "dur-hover",
        ] {
            assert!(reduced.contains(&format!("--{name}: 0ms;")), "{name}");
        }
    }

    #[test]
    fn no_removed_token_in_css() {
        let css = css_root_with_fonts(&system_fonts());
        for word in [
            "--prod",
            "--env-",
            "--h1-",
            "glow",
            "--shadow",
            "--aurora",
            "--glass",
            "--tile",
            "--chrome",
            "--fs-display",
            "--titlebar",
            "--statusbar",
            "--hints-h",
            "--kpi-h",
            "--history-h",
            "--chain-w",
            "--pods-grid",
            "--es-grid",
        ] {
            assert!(!css.contains(word), "{word} found");
        }
    }
}
