//! The geometry of the Overview: how high the header is, and where each chart of the slab
//! under it starts and ends. One pure function of the window ([`Deck::of`]), read by the
//! headline and the charts, so that they can never disagree.
//!
//! The slab has two rows on three columns: the lead chart over the first two columns with
//! the problems at its right, then the cabinets, the namespaces and the free room, and a last
//! line. No part is left out in a small window: the header is lower there, the type smaller
//! and the rows tighter (O1 of `docs/behaviour.md`).
//!
//! Every length is in CSS pixels, from the top left corner of the slab. Two windows have
//! their own numbers; between them nothing is interpolated, so a drag of the edge of the
//! window moves the columns and never the size of a text.

use kd_tokens::room::size;

use crate::state::WindowSize;

/// A window under one of these sizes is small (width, height).
const SMALL_BELOW: (f64, f64) = (1240.0, 780.0);
/// Where the first column starts.
const LEFT: f32 = 24.0;
/// What is free at the right of the last one.
const RIGHT: f32 = 26.0;
/// The share of the width that the first and the second column take; the third has the rest.
const COLUMNS: (f32, f32) = (0.39, 0.283);

/// The size of the window, for what changes with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WindowClass {
    /// Under 1 240 px wide or 780 px high.
    Small,
    /// Every other one.
    #[default]
    Usual,
}

impl WindowClass {
    /// The class of a window.
    pub fn of(window: WindowSize) -> WindowClass {
        if window.height < SMALL_BELOW.1 || window.width < SMALL_BELOW.0 {
            WindowClass::Small
        } else {
            WindowClass::Usual
        }
    }

    /// The class on `.app`: `sm` or none.
    pub fn code(self) -> Option<&'static str> {
        match self {
            WindowClass::Small => Some("sm"),
            WindowClass::Usual => None,
        }
    }

    /// One of two values, for this size.
    pub fn pick<T>(self, small: T, usual: T) -> T {
        match self {
            WindowClass::Small => small,
            WindowClass::Usual => usual,
        }
    }
}

/// The place of a part on the slab.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    /// Its left edge.
    pub x: f32,
    /// Its top.
    pub y: f32,
    /// Its width.
    pub w: f32,
    /// Its height.
    pub h: f32,
}

/// The second row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Row2 {
    /// Its top.
    pub y: f32,
    /// Its height.
    pub h: f32,
    /// The height of the title of each part, with the space under it.
    pub head: f32,
}

/// The Overview in one window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Deck {
    /// The size of the window.
    pub size: WindowClass,
    /// The width of the slab.
    pub width: f32,
    /// The height of the header over it, with the top bar.
    pub band: f32,
    /// The height of the slab.
    pub height: f32,
    /// The three columns: left edge and width.
    pub columns: [(f32, f32); 3],
    /// The lead chart, with its lanes and its axis.
    pub lead: Rect,
    /// The list of the problems.
    pub problems: Rect,
    /// The row of the cabinets, the namespaces and the free room.
    pub row: Row2,
    /// The height left under it for the last line.
    pub foot: f32,
}

impl Deck {
    /// The geometry of `window` beside a sidebar `sidebar` pixels wide.
    pub fn of(window: WindowSize, sidebar: f32) -> Deck {
        let size = WindowClass::of(window);
        let width = (window.width as f32 - sidebar).max(0.0);
        let band = size.pick(size::BAND_SMALL, size::BAND);
        let height = (window.height as f32 - band).max(0.0);

        let gap = size.pick(28.0, 36.0);
        let free = (width - LEFT - RIGHT - 2.0 * gap).max(0.0);
        let first = (COLUMNS.0 * free).round();
        let second = (COLUMNS.1 * free).round();
        let third = free - first - second;
        let columns = [
            (LEFT, first),
            (LEFT + first + gap, second),
            (LEFT + first + second + 2.0 * gap, third),
        ];

        let top = size.pick(18.0, 24.0);
        let foot = size.pick(38.0, 48.0);
        let row = (0.25 * height)
            .clamp(size.pick(142.0, 160.0), 230.0)
            .round();
        let y = (height - foot - row).max(0.0);
        let chart = (y - top - size.pick(16.0, 26.0)).max(0.0);
        Deck {
            size,
            width,
            band,
            height,
            columns,
            lead: Rect {
                x: LEFT,
                y: top,
                w: first + gap + second,
                h: chart,
            },
            problems: Rect {
                x: columns[2].0,
                y: top - size.pick(2.0, 4.0),
                w: third,
                h: chart + 2.0,
            },
            row: Row2 {
                y,
                h: row,
                head: size.pick(24.0, 32.0),
            },
            foot,
        }
    }

    /// The height of what is on the slab, when a part of the second row needs `extra_row`
    /// more than its share and the last line `extra_foot`. The lead chart gives nothing up:
    /// what no longer fits scrolls under the header.
    pub fn content(&self, extra_row: f32, extra_foot: f32) -> f32 {
        self.height + extra_row.max(0.0) + extra_foot.max(0.0)
    }

    /// The height of the second row under its titles.
    pub fn body(&self) -> f32 {
        self.row.h - self.row.head
    }

    /// The height of a row of the namespaces: there are six.
    pub fn line(&self) -> f32 {
        (self.body() / NAMES as f32).floor()
    }

    /// The space over the second and the third meter of the free room.
    pub fn meter_gap(&self) -> f32 {
        // Its name, its bar, and the space between them.
        let meter = self.size.pick(27.0, 33.0);
        let share = ((self.body() - 3.0 * meter) / 2.0).floor();
        (share - self.size.pick(0.0, 2.0)).max(4.0)
    }
}

/// How many rows the namespaces have, in every window.
pub const NAMES: usize = 6;

#[cfg(test)]
mod tests {
    use super::*;

    fn at(width: f64, height: f64, sidebar: f32) -> Deck {
        Deck::of(WindowSize { width, height }, sidebar)
    }

    /// The table of the design: five windows, with the sidebar open and folded.
    #[test]
    fn each_window_of_the_design_has_its_numbers() {
        type Case = (
            (f64, f64, f32),
            (f32, f32, f32),
            (f32, f32),
            (f32, f32),
            (f32, f32),
            (f32, f32),
        );
        // window and sidebar; a, b, c; xb, xc; lead; r2 and y2; namespace row, meter gap.
        let cases: [Case; 10] = [
            (
                (1100.0, 700.0, 56.0),
                (366.0, 265.0, 307.0),
                (418.0, 711.0),
                (659.0, 298.0),
                (142.0, 332.0),
                (19.0, 18.0),
            ),
            (
                (1100.0, 700.0, 216.0),
                (303.0, 220.0, 255.0),
                (355.0, 603.0),
                (551.0, 298.0),
                (142.0, 332.0),
                (19.0, 18.0),
            ),
            (
                (1280.0, 800.0, 56.0),
                (430.0, 312.0, 360.0),
                (490.0, 838.0),
                (778.0, 312.0),
                (160.0, 362.0),
                (21.0, 12.0),
            ),
            (
                (1280.0, 800.0, 216.0),
                (367.0, 267.0, 308.0),
                (427.0, 730.0),
                (670.0, 312.0),
                (160.0, 362.0),
                (21.0, 12.0),
            ),
            (
                (1440.0, 900.0, 216.0),
                (430.0, 312.0, 360.0),
                (490.0, 838.0),
                (778.0, 404.0),
                (168.0, 454.0),
                (22.0, 16.0),
            ),
            (
                (1440.0, 900.0, 56.0),
                (492.0, 357.0, 413.0),
                (552.0, 945.0),
                (885.0, 404.0),
                (168.0, 454.0),
                (22.0, 16.0),
            ),
            (
                (1920.0, 1080.0, 216.0),
                (617.0, 448.0, 517.0),
                (677.0, 1161.0),
                (1101.0, 539.0),
                (213.0, 589.0),
                (30.0, 39.0),
            ),
            (
                (1920.0, 1080.0, 56.0),
                (679.0, 493.0, 570.0),
                (739.0, 1268.0),
                (1208.0, 539.0),
                (213.0, 589.0),
                (30.0, 39.0),
            ),
            (
                (2560.0, 1440.0, 216.0),
                (867.0, 629.0, 726.0),
                (927.0, 1592.0),
                (1532.0, 882.0),
                (230.0, 932.0),
                (33.0, 47.0),
            ),
            (
                (2560.0, 1440.0, 56.0),
                (929.0, 674.0, 779.0),
                (989.0, 1699.0),
                (1639.0, 882.0),
                (230.0, 932.0),
                (33.0, 47.0),
            ),
        ];
        for ((width, height, sidebar), widths, lefts, lead, row, inside) in cases {
            let deck = at(width, height, sidebar);
            let name = format!("{width}×{height}, {sidebar}");
            let [(first, a), (xb, b), (xc, c)] = deck.columns;
            assert_eq!(
                (first, a, b, c),
                (LEFT, widths.0, widths.1, widths.2),
                "{name}"
            );
            assert_eq!((xb, xc), lefts, "{name}");
            assert_eq!((deck.lead.w, deck.lead.h), lead, "{name}");
            assert_eq!((deck.row.h, deck.row.y), row, "{name}");
            assert_eq!((deck.line(), deck.meter_gap()), inside, "{name}");
            assert_eq!(deck.band + deck.height, height as f32, "{name}");
        }
    }

    #[test]
    fn no_part_passes_its_neighbour_or_the_window() {
        for (width, height) in [
            (1100.0, 700.0),
            (1239.0, 780.0),
            (1280.0, 800.0),
            (1440.0, 900.0),
            (1920.0, 1080.0),
            (2560.0, 1440.0),
        ] {
            for sidebar in [56.0, 216.0] {
                let deck = at(width, height, sidebar);
                let [(_, a), (xb, b), (xc, c)] = deck.columns;
                assert!(LEFT + a < xb && xb + b < xc, "{deck:?}");
                assert_eq!(xc + c, deck.width - RIGHT, "{deck:?}");
                assert_eq!(deck.lead.x + deck.lead.w, xb + b, "{deck:?}");
                assert_eq!(deck.problems.x, xc, "{deck:?}");
                assert!(deck.lead.y + deck.lead.h < deck.row.y, "{deck:?}");
                assert!(deck.problems.y + deck.problems.h < deck.row.y, "{deck:?}");
                assert_eq!(deck.row.y + deck.row.h + deck.foot, deck.height, "{deck:?}");
                // Six namespaces and three meters stay in their row.
                assert!(deck.line() * NAMES as f32 <= deck.body(), "{deck:?}");
                let meter = deck.size.pick(26.0, 32.0);
                let meters = 3.0 * meter + 2.0 * deck.meter_gap();
                assert!(meters <= deck.body(), "{deck:?}");
            }
        }
        // A window that is not measured yet has no length under zero.
        let none = at(0.0, 0.0, 216.0);
        for length in [
            none.width,
            none.height,
            none.columns[2].1,
            none.lead.h,
            none.row.y,
        ] {
            assert_eq!(length, 0.0);
        }
    }

    #[test]
    fn what_needs_more_height_makes_the_content_taller_than_the_slab() {
        let deck = at(1440.0, 900.0, 216.0);
        assert_eq!(deck.content(0.0, 0.0), deck.height);
        assert_eq!(deck.content(-8.0, 0.0), deck.height);
        assert_eq!(deck.content(12.0, 20.0), deck.height + 32.0);
    }

    #[test]
    fn one_side_too_short_makes_a_small_window() {
        let class = |width, height| WindowClass::of(WindowSize { width, height }).code();
        assert_eq!(class(1239.0, 900.0), Some("sm"));
        assert_eq!(class(1440.0, 779.0), Some("sm"));
        assert_eq!(class(1240.0, 780.0), None);
        assert_eq!(class(2560.0, 1440.0), None);
    }
}
