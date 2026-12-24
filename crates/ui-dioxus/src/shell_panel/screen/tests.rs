use std::sync::Arc;

use kd_api::pod_shell::{TerminalModes, TerminalRun};

use super::*;

/// A view of lines of plain text, from the line `first` of a terminal whose last screen
/// starts at `newest`.
fn view(first: u64, newest: u64, lines: &[&str]) -> TerminalView {
    let style = TerminalStyle::default();
    TerminalView {
        first,
        lines: lines
            .iter()
            .map(|text| {
                Arc::new(TerminalLine {
                    runs: vec![TerminalRun {
                        text: (*text).to_string(),
                        cells: text.chars().count() as u16,
                        placed: false,
                        style,
                    }],
                    wrapped: false,
                })
            })
            .collect(),
        oldest: 0,
        newest,
        cursor: None,
        modes: TerminalModes::default(),
    }
}

fn at(line: u64, cell: u16) -> TerminalPoint {
    TerminalPoint { line, cell }
}

#[test]
fn the_size_is_what_fits_whole() {
    let size = fits(800.0, 340.0, 7.8).expect("measured");
    assert_eq!((size.cols, size.rows), (102, 20));
    assert_eq!(
        fits(800.0, 340.0, 0.0),
        None,
        "the cell is not measured yet"
    );
    assert_eq!(fits(0.0, 0.0, 7.8), None, "nothing on screen");
}

#[test]
fn the_scroll_stops_at_both_ends_and_follows_the_last_one() {
    let end = view(100, 100, &["a", "b", "c", "d"]);
    assert_eq!(scrolled(&end, Scroll::Lines(-3)), Some(97));
    assert_eq!(scrolled(&end, Scroll::Lines(3)), None);
    assert_eq!(scrolled(&end, Scroll::Start), Some(0));
    assert_eq!(scrolled(&end, Scroll::End), None);

    let up = view(98, 100, &["a", "b", "c", "d"]);
    assert_eq!(scrolled(&up, Scroll::Lines(1)), Some(99));
    assert_eq!(
        scrolled(&up, Scroll::Lines(2)),
        None,
        "back at the end: it follows"
    );
    assert_eq!(
        scrolled(&view(1, 100, &["a"; 4]), Scroll::Lines(-9)),
        Some(0)
    );
}

#[test]
fn a_slow_wheel_adds_up_to_whole_lines() {
    let mut rest = 0.0;
    assert_eq!(wheel_lines(&mut rest, 10.0), 0);
    assert_eq!(wheel_lines(&mut rest, 10.0), 1);
    assert_eq!(
        wheel_lines(&mut rest, -20.0),
        -1,
        "the other way starts afresh"
    );
    assert_eq!(wheel_lines(&mut 0.0, notch_pixels(1.0)), 3);
}

#[test]
fn a_point_outside_is_the_nearest_place() {
    let view = view(40, 40, &["abc", "def"]);
    let size = TerminalSize::new(20, 2);
    assert_eq!(point_at(&view, size, 8.0, 17.0, 18.0), at(41, 2));
    assert_eq!(point_at(&view, size, 8.0, -50.0, -50.0), at(40, 0));
    assert_eq!(point_at(&view, size, 8.0, 9000.0, 9000.0), at(41, 19));
}

#[test]
fn a_selection_covers_whole_lines_between_its_ends() {
    // Dragged upwards: the same text.
    let selection = Selection {
        anchor: at(12, 4),
        head: at(10, 7),
    };
    assert_eq!(selection.ends(), (at(10, 7), at(12, 4)));
    assert_eq!(selection.span(9, 80), None);
    assert_eq!(selection.span(10, 80), Some((7, 73)));
    assert_eq!(selection.span(11, 80), Some((0, 80)));
    assert_eq!(selection.span(12, 80), Some((0, 5)));
    assert_eq!(selection.span(13, 80), None);
}

#[test]
fn a_double_click_takes_the_word() {
    let view = view(5, 5, &["ls \"/var/log/app-1.log\" done"]);
    let word = Selection::word(&view, at(5, 9)).expect("a path");
    assert_eq!(word.ends(), (at(5, 4), at(5, 21)));
    let last = Selection::word(&view, at(5, 27)).expect("the last word");
    assert_eq!(last.ends(), (at(5, 24), at(5, 27)));
    assert_eq!(Selection::word(&view, at(5, 2)), None, "a space");
    assert_eq!(Selection::word(&view, at(5, 60)), None, "after the text");
}

#[test]
fn an_exact_colour_always_reads_on_the_ground() {
    for light in [Light::Day, Light::Night] {
        for (r, g, b) in [
            (0, 0, 0),
            (255, 255, 255),
            (128, 128, 128),
            (0, 0, 255),
            (255, 255, 0),
        ] {
            let look = look(
                TerminalStyle {
                    text: TerminalColor::Rgb(r, g, b),
                    ..TerminalStyle::default()
                },
                light,
            );
            assert!(look.text.is_some());
            let read = readable(rgb(r, g, b), light.slab());
            assert!(
                contrast_ratio(read, light.slab()) >= MIN_TEXT_CONTRAST,
                "{light:?} {r} {g} {b}"
            );
        }
    }
}

#[test]
fn a_named_colour_is_a_class_and_a_swap_is_solid() {
    let named = TerminalStyle {
        text: TerminalColor::Named(9),
        bold: true,
        ..TerminalStyle::default()
    };
    assert_eq!(look(named, Light::Day).class, "f9 bo");
    let swapped = TerminalStyle {
        inverse: true,
        ..TerminalStyle::default()
    };
    assert_eq!(look(swapped, Light::Night).class, "inv");
    assert_eq!(look(TerminalStyle::default(), Light::Day), Look::default());
}
