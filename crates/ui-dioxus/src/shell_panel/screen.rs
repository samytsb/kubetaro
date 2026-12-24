//! The part of a terminal on screen: how far it is scrolled, what is selected, and how a
//! run of text looks in the colours of the app.
//!
//! A program asks for one of 16 named colours, or for an exact one. The named ones are
//! drawn with the inks of the app (`assets/shell.css`), which are readable in both modes.
//! An exact one was chosen for a black window: it is moved towards the ink until it reads
//! on the ground of the panel.

use kd_api::pod_shell::{
    TerminalColor, TerminalLine, TerminalPoint, TerminalSize, TerminalStyle, TerminalView,
};
use kd_tokens::color::{MIN_TEXT_CONTRAST, Rgba, contrast_ratio};
use kd_tokens::room::{COLORS, Light};

/// The height of a line, in pixels: `--sh-row` of `assets/shell.css`. The characters that
/// draw boxes are 17 px high at 13 px, so that they join.
pub const ROW_PX: f64 = 17.0;

/// The characters of the probe that measures a cell.
pub const PROBE_CELLS: usize = 100;

/// The lines one notch of a wheel moves.
const NOTCH_LINES: f64 = 3.0;

/// The size of a terminal that fills `width` by `height` pixels with cells `cell` pixels
/// wide; `None` before both are measured.
pub fn fits(width: f64, height: f64, cell: f64) -> Option<TerminalSize> {
    if !(cell > 1.0 && width >= cell && height >= ROW_PX) {
        return None;
    }
    let count = |space: f64, each: f64| {
        // A tenth of a pixel is a rounding of the layout, not a missing cell.
        let count = ((space + 0.1) / each).floor();
        count.clamp(0.0, f64::from(u16::MAX)) as u16
    };
    Some(TerminalSize::new(count(width, cell), count(height, ROW_PX)))
}

/// A movement of the scroll.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scroll {
    /// Lines, down when positive.
    Lines(i64),
    /// Screens.
    Pages(i64),
    /// The oldest line kept.
    Start,
    /// What the program draws now.
    End,
}

/// The first line on screen after `scroll`; `None`: the view follows its end again.
pub fn scrolled(view: &TerminalView, scroll: Scroll) -> Option<u64> {
    let page = i64::try_from(view.lines.len()).unwrap_or(1);
    let moved = |lines: i64| view.first.saturating_add_signed(lines);
    let top = match scroll {
        Scroll::Lines(lines) => moved(lines),
        // One line of the page that is left stays, to read on.
        Scroll::Pages(pages) => moved(pages.saturating_mul((page - 1).max(1))),
        Scroll::Start => view.oldest,
        Scroll::End => return None,
    };
    let top = top.max(view.oldest);
    (top < view.newest).then_some(top)
}

/// Whole lines out of the movement of a wheel, `delta` in pixels: what is left over waits
/// in `rest`.
pub fn wheel_lines(rest: &mut f64, delta: f64) -> i64 {
    if rest.signum() != delta.signum() {
        *rest = 0.0;
    }
    *rest += delta;
    let lines = (*rest / ROW_PX).trunc();
    *rest -= lines * ROW_PX;
    lines as i64
}

/// The pixels of `notches` of a wheel that counts in lines.
pub fn notch_pixels(notches: f64) -> f64 {
    notches * NOTCH_LINES * ROW_PX
}

/// The place under the point `x`, `y` of the view, in pixels from its corner.
pub fn point_at(
    view: &TerminalView,
    size: TerminalSize,
    cell: f64,
    x: f64,
    y: f64,
) -> TerminalPoint {
    let index = |at: f64, each: f64, count: u16| {
        let index = (at / each.max(1.0)).floor();
        index.clamp(0.0, f64::from(count.saturating_sub(1))) as u16
    };
    TerminalPoint {
        line: view.first + u64::from(index(y, ROW_PX, size.rows)),
        cell: index(x, cell, size.cols),
    }
}

/// What is selected: from a place to another, both included.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    /// Where it started.
    pub anchor: TerminalPoint,
    /// Where it goes to.
    pub head: TerminalPoint,
}

impl Selection {
    /// Its two ends, in the order of the text.
    pub fn ends(&self) -> (TerminalPoint, TerminalPoint) {
        if self.anchor <= self.head {
            (self.anchor, self.head)
        } else {
            (self.head, self.anchor)
        }
    }

    /// The cells of `line` it covers, on a terminal of `cols` cells: the first one, and how
    /// many.
    pub fn span(&self, line: u64, cols: u16) -> Option<(u16, u16)> {
        let (from, to) = self.ends();
        if line < from.line || line > to.line {
            return None;
        }
        let start = if line == from.line { from.cell } else { 0 };
        let end = if line == to.line {
            to.cell.saturating_add(1).min(cols)
        } else {
            cols
        };
        (start < end).then(|| (start, end - start))
    }

    /// Everything the terminal holds.
    pub fn all(view: &TerminalView) -> Selection {
        Selection {
            anchor: TerminalPoint {
                line: view.oldest,
                cell: 0,
            },
            head: TerminalPoint {
                line: view.newest + view.lines.len().saturating_sub(1) as u64,
                cell: u16::MAX,
            },
        }
    }

    /// The word at `at` (a double click): what stands between two spaces, quotes or
    /// brackets. `None` on one of those.
    pub fn word(view: &TerminalView, at: TerminalPoint) -> Option<Selection> {
        let line = line_of(view, at.line)?;
        let mut cells: Vec<char> = Vec::new();
        for run in &line.runs {
            if run.placed {
                let first = run.text.chars().next().unwrap_or(' ');
                cells.extend(std::iter::repeat_n(first, usize::from(run.cells)));
            } else {
                cells.extend(run.text.chars());
            }
        }
        let part = |cell: &char| !cell.is_whitespace() && !"\"'`()[]{}<>|,;".contains(*cell);
        let index = usize::from(at.cell);
        if !cells.get(index).is_some_and(part) {
            return None;
        }
        let start = cells[..index]
            .iter()
            .rposition(|cell| !part(cell))
            .map_or(0, |before| before + 1);
        let end = cells[index..]
            .iter()
            .position(|cell| !part(cell))
            .map_or(cells.len(), |after| index + after);
        let place = |cell: usize| TerminalPoint {
            line: at.line,
            cell: u16::try_from(cell).unwrap_or(u16::MAX),
        };
        Some(Selection {
            anchor: place(start),
            head: place(end - 1),
        })
    }
}

/// The line `number` of the view.
fn line_of(view: &TerminalView, number: u64) -> Option<&TerminalLine> {
    let index = usize::try_from(number.checked_sub(view.first)?).ok()?;
    view.lines.get(index).map(|line| line.as_ref())
}

/// How a run of text looks.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Look {
    /// Its classes in `assets/shell.css`.
    pub class: String,
    /// An exact colour of the text.
    pub text: Option<String>,
    /// An exact colour behind it.
    pub back: Option<String>,
}

/// The look of `cells` in the mode `light`.
pub fn look(cells: TerminalStyle, light: Light) -> Look {
    let (text, back) = if cells.inverse {
        (cells.back, cells.text)
    } else {
        (cells.text, cells.back)
    };
    let mut classes: Vec<String> = Vec::new();
    let mut exact = (None, None);
    let ground = light.slab();
    let ink = slab_ink(light);
    match back {
        // Swapped, the ink of the panel is behind the text.
        TerminalColor::Default if cells.inverse => classes.push(String::from("inv")),
        TerminalColor::Default => {}
        TerminalColor::Named(index) => classes.push(format!("b{}", index & 15)),
        TerminalColor::Rgb(r, g, b) => exact.1 = Some(rgb(r, g, b)),
    }
    let behind = exact.1.unwrap_or(ground);
    match text {
        // On a colour, the ink; on the ink of a swap, what `inv` says.
        TerminalColor::Default => {
            if exact.1.is_some() {
                exact.0 = Some(readable(ink, behind));
            }
        }
        // The three greys, on a colour, are not told apart from it: the ink is.
        TerminalColor::Named(0 | 7 | 8 | 15) if back != TerminalColor::Default => {
            if exact.1.is_some() {
                exact.0 = Some(readable(ink, behind));
            }
        }
        TerminalColor::Named(_) if cells.inverse && back == TerminalColor::Default => {}
        TerminalColor::Named(index) => classes.push(format!("f{}", index & 15)),
        TerminalColor::Rgb(r, g, b) => exact.0 = Some(readable(rgb(r, g, b), behind)),
    }
    for (on, class) in [
        (cells.bold, "bo"),
        (cells.dim, "di"),
        (cells.italic, "it"),
        (cells.underline, "un"),
    ] {
        if on {
            classes.push(class.to_string());
        }
    }
    Look {
        class: classes.join(" "),
        text: exact.0.map(Rgba::to_css),
        back: exact.1.map(Rgba::to_css),
    }
}

fn rgb(r: u8, g: u8, b: u8) -> Rgba {
    Rgba { r, g, b, a: 1.0 }
}

/// The ink of the panel.
fn slab_ink(light: Light) -> Rgba {
    COLORS
        .iter()
        .find(|color| color.name == "slab-ink")
        .map_or(Rgba::hex(0x808080), |color| light.of(color))
}

/// `color`, or the nearest one that reads on `ground`: moved by steps towards black or
/// white, whichever is further from the ground.
pub fn readable(color: Rgba, ground: Rgba) -> Rgba {
    /// How many steps there are to the end.
    const STEPS: u8 = 10;
    let (black, white) = (Rgba::hex(0x000000), Rgba::hex(0xFFFFFF));
    let end = if contrast_ratio(white, ground) > contrast_ratio(black, ground) {
        white
    } else {
        black
    };
    (0..=STEPS)
        .map(|step| {
            Rgba {
                a: f32::from(step) / f32::from(STEPS),
                ..end
            }
            .over(color)
        })
        .find(|mixed| contrast_ratio(*mixed, ground) >= MIN_TEXT_CONTRAST)
        .unwrap_or(end)
}

#[cfg(test)]
mod tests;
