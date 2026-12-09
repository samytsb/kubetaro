//! Contrast checks of both palettes.
//!
//! - Every text color on every surface (Triage: the window behind the sidebar `--win`,
//!   the main panel `--app`, a raised surface `--raised` and a popped one `--pop`)
//!   reaches 4.5:1; `--text-3` included.
//! - Text on the specific backgrounds it is drawn on (buttons, tags, mono boxes, status
//!   washes, status fills) reaches 4.5:1.
//! - The focus ring and the accent reach 3:1 on every surface; the accent reaches 4.5:1
//!   on the main panel.
//! - A chart or status mark color reaches 3:1 on the chart surface, unless it is in
//!   the documented exemption list `LABEL_REQUIRED` (then it must carry a text label);
//!   the list holds exactly the colors under 3:1, so it cannot go stale.

use kd_tokens::{
    ChartColor, MIN_GRAPHIC_CONTRAST, MIN_TEXT_CONTRAST, Rgba, Theme, contrast_ratio,
    needs_text_label,
};

/// Fails with a readable message when `foreground` on `background` is under `minimum`.
fn assert_contrast(theme: Theme, what: &str, foreground: Rgba, background: Rgba, minimum: f64) {
    let ratio = contrast_ratio(foreground, background);
    assert!(
        ratio >= minimum,
        "{theme:?}: {what} is {ratio:.2}:1, needs {minimum}:1 ({} on {})",
        foreground.to_css(),
        background.to_css()
    );
}

#[test]
fn every_text_color_on_every_surface() {
    for theme in Theme::ALL {
        let palette = theme.palette();
        for (surface_name, surface) in palette.surfaces() {
            for (text_name, text) in palette.text_colors() {
                let what = format!("{text_name} on {surface_name}");
                assert_contrast(theme, &what, text, surface, MIN_TEXT_CONTRAST);
            }
        }
    }
}

#[test]
fn text_on_component_backgrounds() {
    for theme in Theme::ALL {
        let p = theme.palette();
        let mut pairs: Vec<(String, Rgba, Rgba)> = vec![
            ("btn-text on btn-bg".into(), p.button_text, p.button_bg),
            ("on-good on good".into(), p.on_good, p.good),
            ("on-warning on warning".into(), p.on_warning, p.warning),
            ("on-critical on critical".into(), p.on_critical, p.critical),
        ];
        // The mono boxes, the tags and the status washes, on every surface they sit
        // on: a raw message in the chain panel (main panel) or a drawer (raised), the
        // "Cause racine" tag, a critical or warning banner, badge or chip.
        for (surface_name, surface) in p.surfaces() {
            let surface_pairs = [
                (
                    "critical-text on well",
                    p.critical_text,
                    p.well.over(surface),
                ),
                ("text-2 on well", p.text_secondary, p.well.over(surface)),
                ("text-3 on well", p.text_tertiary, p.well.over(surface)),
                (
                    "critical-tag-text on critical-tag-bg",
                    p.critical_tag_text,
                    p.critical_tag_bg.over(surface),
                ),
                (
                    "critical-text on critical-wash",
                    p.critical_text,
                    p.critical_wash.over(surface),
                ),
                (
                    "warning-text on warning-wash",
                    p.warning_text,
                    p.warning_wash.over(surface),
                ),
                (
                    "text on selection-wash",
                    p.text_primary,
                    p.selection_wash.over(surface),
                ),
            ];
            for (what, foreground, background) in surface_pairs {
                pairs.push((
                    format!("{what} over {surface_name}"),
                    foreground,
                    background,
                ));
            }
        }
        for (what, foreground, background) in pairs {
            assert_contrast(theme, &what, foreground, background, MIN_TEXT_CONTRAST);
        }
    }
}

/// The environment tags of the contexts (labels only): PROD in `--env-red-text` on
/// `--env-red-bg`, STAGING in `--warning-text` on `--env-amber-bg`, DEV and LOCAL in
/// `--text-2` on `--env-neutral-bg`, on every surface they sit on (the context switcher
/// on `--win`, the picker box on `--raised`, the palette on `--pop`), on the highlighted
/// row of the picker (the selection wash over `--raised`) and on a hovered one.
#[test]
fn environment_tags_on_their_washes() {
    for theme in Theme::ALL {
        let p = theme.palette();
        let tags = [
            ("env-red-text on env-red-bg", p.env_red_text, p.env_red_bg),
            (
                "warning-text on env-amber-bg",
                p.warning_text,
                p.env_amber_bg,
            ),
            (
                "text-2 on env-neutral-bg",
                p.text_secondary,
                p.env_neutral_bg,
            ),
        ];
        let mut grounds: Vec<(String, Rgba)> = p
            .surfaces()
            .iter()
            .map(|(name, surface)| (name.to_string(), *surface))
            .collect();
        for (tint_name, tint) in [
            ("selection-wash", p.selection_wash),
            ("hover-wash", p.hover_wash),
        ] {
            grounds.push((format!("{tint_name} over raised"), tint.over(p.raised)));
        }
        for (what, text, tag) in tags {
            for (ground_name, ground) in &grounds {
                let background = tag.over(*ground);
                let what = format!("{what} over {ground_name}");
                assert_contrast(theme, &what, text, background, MIN_TEXT_CONTRAST);
            }
        }
        // The look-alike chip and the boxed codes of a name: warning text with no fill,
        // on every surface and on the selection and hover washes over each (a picker
        // or palette row highlighted, the context switcher hovered).
        for (surface_name, surface) in p.surfaces() {
            let washes = [
                (surface_name.to_string(), surface),
                (
                    format!("selection-wash over {surface_name}"),
                    p.selection_wash.over(surface),
                ),
                (
                    format!("hover-wash over {surface_name}"),
                    p.hover_wash.over(surface),
                ),
            ];
            for (ground_name, ground) in washes {
                let what = format!("warning-text (look-alike) on {ground_name}");
                assert_contrast(theme, &what, p.warning_text, ground, MIN_TEXT_CONTRAST);
            }
        }
    }
    // The PROD tag of the brief: #FFB4B6 on red 16 %, over the picker box and the
    // window behind the sidebar.
    let p = Theme::Dark.palette();
    for (surface, minimum) in [(p.raised, 7.0), (p.win, 7.0)] {
        let ratio = contrast_ratio(p.env_red_text, p.env_red_bg.over(surface));
        assert!(ratio >= minimum, "PROD tag: {ratio:.2}:1");
    }
}

/// The figures of the Triage brief: `--text-3` on the four surfaces, the accent on the
/// main panel.
#[test]
fn triage_figures() {
    let p = Theme::Dark.palette();
    let figures = [
        ("text-3 on win", p.text_tertiary, p.win, 5.30),
        ("text-3 on app", p.text_tertiary, p.app, 5.07),
        ("text-3 on raised", p.text_tertiary, p.raised, 4.80),
        ("text-3 on pop", p.text_tertiary, p.pop, 4.60),
        ("accent on app", p.accent, p.app, 5.22),
    ];
    for (what, foreground, background, expected) in figures {
        let ratio = contrast_ratio(foreground, background);
        assert!((ratio - expected).abs() < 0.01, "{what}: {ratio:.2}:1");
    }
    assert_contrast(
        Theme::Dark,
        "accent on app",
        p.accent,
        p.app,
        MIN_TEXT_CONTRAST,
    );
}

/// Tinted rows (selected, hovered, failing, warning) carry primary, secondary and
/// status text only: tertiary text is not used on them (DESIGN.md, "Text on tinted
/// rows"). Rows are tinted on every surface, the raised one included (the keyboard
/// row of the context picker is a hover wash over `raised`).
#[test]
fn text_on_tinted_rows() {
    for theme in Theme::ALL {
        let p = theme.palette();
        let tints = [
            ("selection-wash", p.selection_wash),
            ("hover-wash", p.hover_wash),
            ("critical-wash", p.critical_wash),
            ("warning-wash", p.warning_wash),
        ];
        for (tint_name, tint) in tints {
            for (surface_name, surface) in p.surfaces() {
                let row = tint.over(surface);
                for (text_name, text) in p.text_colors() {
                    if text_name == "text-3" {
                        continue;
                    }
                    let what = format!("{text_name} on {tint_name} over {surface_name}");
                    assert_contrast(theme, &what, text, row, MIN_TEXT_CONTRAST);
                }
            }
        }
    }
}

#[test]
fn focus_ring_on_every_surface() {
    for theme in Theme::ALL {
        let p = theme.palette();
        for (surface_name, surface) in p.surfaces() {
            let what = format!("focus-ring on {surface_name}");
            assert_contrast(theme, &what, p.focus_ring, surface, MIN_GRAPHIC_CONTRAST);
        }
    }
}

#[test]
fn accent_marks_on_every_surface() {
    for theme in Theme::ALL {
        let p = theme.palette();
        for (surface_name, surface) in p.surfaces() {
            let what = format!("accent on {surface_name}");
            assert_contrast(theme, &what, p.accent, surface, MIN_GRAPHIC_CONTRAST);
        }
    }
}

#[test]
fn chart_colors_on_chart_surface_or_labelled() {
    for theme in Theme::ALL {
        for color in ChartColor::ALL {
            let ratio = color.contrast_on_chart_surface(theme);
            let below = ratio < MIN_GRAPHIC_CONTRAST;
            assert_eq!(
                below,
                needs_text_label(theme, color),
                "{theme:?} {color:?} is {ratio:.2}:1 on the chart surface: it must be in \
                 LABEL_REQUIRED exactly when it is under 3:1"
            );
        }
    }
}

#[test]
fn exemption_list_matches_the_plan() {
    // In the light theme, the teal series and the warning are under 3:1.
    assert!(needs_text_label(Theme::Light, ChartColor::Series3));
    assert!(needs_text_label(Theme::Light, ChartColor::Warning));
    assert_eq!(kd_tokens::LABEL_REQUIRED.len(), 2);
}
