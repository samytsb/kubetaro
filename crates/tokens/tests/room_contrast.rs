//! Contrast checks of the two modes, light and dark.
//!
//! - Every ink of the air on every ground of the air it is written on, and every ink of the
//!   slab on the slab, on what floats over it and on their washes, reaches 4.5:1.
//! - A mark of a chart, a focus ring and the dot of a row reach 3:1, unless they are in
//!   [`UNDER_ON_PURPOSE`] with what says the same thing beside them. The list holds exactly
//!   the marks under 3:1, so it cannot go stale.
//! - A component written with the short names reads on both families.

use kd_tokens::room::{COLORS, Light, css_room};
use kd_tokens::{MIN_GRAPHIC_CONTRAST, MIN_TEXT_CONTRAST, Rgba, contrast_ratio};

/// A colour of the list by its name, in a mode.
fn color(name: &str, light: Light) -> Rgba {
    let color = COLORS
        .iter()
        .find(|color| color.name == name)
        .unwrap_or_else(|| panic!("{name} is not a colour of the list"));
    light.of(color)
}

/// The grounds of the slab family: the panel, and what floats over it.
fn grounds(light: Light) -> [(&'static str, Rgba); 2] {
    [("slab", light.slab()), ("raised", light.raised())]
}

/// Fails with a readable message when `foreground` on `background` is under `minimum`.
fn assert_contrast(light: Light, what: &str, foreground: Rgba, background: Rgba, minimum: f64) {
    let ratio = contrast_ratio(foreground, background);
    assert!(
        ratio >= minimum,
        "{light:?}: {what} is {ratio:.2}:1, needs {minimum}:1 ({} on {})",
        foreground.to_css(),
        background.to_css()
    );
}

/// The words of the air: names, entries, counts, "failing", "to watch", "connected".
const AIR_INKS: [&str; 6] = ["ink", "ink-2", "ink-3", "alarm", "watch", "good"];

/// The words of the slab.
const SLAB_INKS: [&str; 7] = [
    "slab-ink",
    "slab-ink-2",
    "slab-ink-3",
    "hot",
    "amber",
    "code-key",
    "good",
];

#[test]
fn every_ink_of_the_air_reads_on_the_air() {
    for light in Light::ALL {
        let air = light.air();
        for ink in AIR_INKS {
            let value = color(ink, light);
            assert_contrast(
                light,
                &format!("{ink} on air"),
                value,
                air,
                MIN_TEXT_CONTRAST,
            );
            // The entry under the pointer.
            let washed = color("wash", light).over(air);
            let what = format!("{ink} on wash");
            assert_contrast(light, &what, value, washed, MIN_TEXT_CONTRAST);
        }
        // The sun, or the moon, of the light button is a mark.
        let sun = color("sun", light);
        assert_contrast(light, "sun on air", sun, air, MIN_GRAPHIC_CONTRAST);
    }
}

#[test]
fn every_control_of_the_air_reads() {
    for light in Light::ALL {
        let air = light.air();
        for (ink, ground) in [
            ("on-solid", "solid"),
            ("on-solid", "solid-hover"),
            ("ink", "quiet"),
            ("ink", "quiet-hover"),
            ("on-alarm", "alarm"),
        ] {
            let under = color(ground, light).over(air);
            let what = format!("{ink} on {ground}");
            assert_contrast(light, &what, color(ink, light), under, MIN_TEXT_CONTRAST);
        }
    }
}

#[test]
fn every_ink_of_the_slab_reads_on_its_grounds_and_their_washes() {
    // What each tint may carry: the third one, only the first ink.
    let washes: [(&str, &[&str]); 10] = [
        ("slab-wash", &SLAB_INKS),
        ("row-cursor", &SLAB_INKS),
        ("row-checked", &SLAB_INKS),
        ("row-checked-2", &SLAB_INKS),
        ("well", &SLAB_INKS),
        (
            "hot-wash",
            &["slab-ink", "slab-ink-2", "slab-ink-3", "hot", "amber"],
        ),
        (
            "amber-wash",
            &["slab-ink", "slab-ink-2", "slab-ink-3", "hot", "amber"],
        ),
        ("slab-wash-2", &["slab-ink", "slab-ink-2", "hot", "amber"]),
        ("slab-wash-3", &["slab-ink"]),
        (
            "chart-tip",
            &["slab-ink", "slab-ink-2", "slab-ink-3", "hot"],
        ),
    ];
    for light in Light::ALL {
        for (place, ground) in grounds(light) {
            for ink in SLAB_INKS {
                let what = format!("{ink} on {place}");
                assert_contrast(light, &what, color(ink, light), ground, MIN_TEXT_CONTRAST);
            }
            for (wash, inks) in washes {
                let under = color(wash, light).over(ground);
                for ink in inks {
                    let what = format!("{ink} on {wash} of {place}");
                    assert_contrast(light, &what, color(ink, light), under, MIN_TEXT_CONTRAST);
                }
            }
        }
        for ground in ["cause", "danger", "danger-hover"] {
            let what = format!("wire on {ground}");
            let (ink, ground) = (color("wire", light), color(ground, light));
            assert_contrast(light, &what, ink, ground, MIN_TEXT_CONTRAST);
        }
        // The name of a Node, written in its cell.
        for step in 1..=4 {
            let cell = format!("chart-cell-{step}");
            let (ink, ground) = (color("slab-ink", light), color(&cell, light));
            assert_contrast(light, &cell, ink, ground, MIN_TEXT_CONTRAST);
        }
    }
}

/// Marks under 3:1 on their ground in one mode at least, each with what carries its meaning
/// instead (`DESIGN.md`, "Under 3:1 on purpose").
const UNDER_ON_PURPOSE: [(&str, &str); 12] = [
    (
        "slab-line",
        "the text and the keycap of the field it goes round",
    ),
    ("row-cursor-ring", "the wash of the row it goes round"),
    ("chart-heat-1", "the chart-lit edge of the cell"),
    ("chart-heat-2", "the chart-lit edge of the cell"),
    ("chart-cell-1", "the name written in the cell"),
    ("chart-cell-2", "the name written in the cell"),
    ("chart-cell-3", "the name written in the cell"),
    ("chart-cell-4", "the name written in the cell"),
    ("chart-body", "the marks laid on it"),
    ("chart-grid", "the figures of the scale"),
    ("chart-axis", "the hours under it"),
    ("chart-hatch", "the words \"app closed\""),
];

/// What a mark is drawn on: a cell of the cabinets chart stands on the front of a cabinet,
/// the ring of the cursor on its own row, everything else on the slab.
fn ground_of(mark: &str, light: Light) -> Rgba {
    let slab = light.slab();
    if mark.starts_with("chart-heat") || mark.starts_with("chart-cell") || mark == "chart-lit" {
        color("chart-body", light)
    } else if mark == "row-cursor-ring" {
        color("row-cursor", light).over(slab)
    } else {
        slab
    }
}

#[test]
fn every_mark_shows_on_its_ground_or_says_why_not() {
    // `chart-tip` is a ground, for the words of a tooltip.
    let charts = COLORS
        .iter()
        .map(|color| color.name)
        .filter(|name| name.starts_with("chart-") && *name != "chart-tip");
    let others = [
        "slab-line",
        "row-cursor-ring",
        "row-ember",
        "mark-good",
        "focus",
    ];
    let mut under = Vec::new();
    for mark in others.into_iter().chain(charts) {
        let shows = |light: Light| {
            contrast_ratio(color(mark, light), ground_of(mark, light)) >= MIN_GRAPHIC_CONTRAST
        };
        if !Light::ALL.into_iter().all(shows) {
            under.push(mark);
        }
    }
    let mut on_purpose: Vec<&str> = UNDER_ON_PURPOSE.iter().map(|(name, _)| *name).collect();
    under.sort_unstable();
    on_purpose.sort_unstable();
    assert_eq!(under, on_purpose);
}

/// The more Pods of a Node fail, the further its cell is from the front of the cabinet:
/// darker in the light mode, lighter in the dark one.
#[test]
fn the_steps_of_the_heat_go_one_way() {
    for light in Light::ALL {
        let away = |step: u8| {
            let step = color(&format!("chart-heat-{step}"), light);
            contrast_ratio(step, color("chart-body", light))
        };
        assert!(away(1) < away(2) && away(2) < away(3) && away(3) < away(4));
    }
}

/// What a short name gives in a family of surface, in a mode: read back from the CSS.
fn mapped(css: &str, class: &str, old: &str, light: Light) -> Rgba {
    let (_, rest) = css
        .split_once(&format!("{class} {{\n  --win"))
        .expect("the family is written");
    let (block, _) = rest.split_once("\n}").expect("the family is closed");
    let block = format!("  --win{block}");
    let new = block
        .lines()
        .find_map(|line| line.strip_prefix(&format!("  --{old}: var(--r-")))
        .and_then(|value| value.strip_suffix(");"))
        .unwrap_or_else(|| panic!("--{old} has no colour in {class}"));
    match new {
        "air" => light.air(),
        "slab" => light.slab(),
        "raised" => light.raised(),
        name => color(name, light),
    }
}

#[test]
fn a_component_reads_on_both_families() {
    let css = css_room();
    let words = [
        "text",
        "link",
        "text-2",
        "text-3",
        "good-text",
        "warning-text",
        "critical-text",
    ];
    let on_grounds = words
        .iter()
        .flat_map(|word| ["win", "app", "raised", "pop"].map(|ground| (*word, ground)));
    let on_fills = [
        ("btn-text", "btn-bg"),
        ("critical-tag-text", "critical-tag-bg"),
    ];
    for light in Light::ALL {
        for class in ["on-slab", "on-air"] {
            for (word, ground) in on_grounds.clone().chain(on_fills) {
                let base = mapped(&css, class, "win", light);
                let under = mapped(&css, class, ground, light).over(base);
                let what = format!("--{word} on --{ground} in .{class}");
                let ink = mapped(&css, class, word, light);
                assert_contrast(light, &what, ink, under, MIN_TEXT_CONTRAST);
            }
        }
        let on_critical = |class: &str| {
            let ground = mapped(&css, class, "critical", light);
            contrast_ratio(mapped(&css, class, "on-critical", light), ground)
        };
        assert!(on_critical("on-air") >= MIN_TEXT_CONTRAST, "{light:?}");
        // The one pair of the map that no text may use: `--critical` is a mark on slab
        // (`chart-crash`), and white on it is 4.04:1 in the dark mode. A button that destroys
        // takes `--r-danger` there, as the design says, and never `--critical`.
        assert!(on_critical("on-slab") >= MIN_GRAPHIC_CONTRAST, "{light:?}");
    }
}
