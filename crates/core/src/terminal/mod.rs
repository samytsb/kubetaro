//! The screen of a shell the app opened in a container: the bytes of the program in, lines
//! of styled text out.
//!
//! - The `vt100` crate holds the screen (the cells, the cursor, the colours, the second
//!   screen of `vi` and `top`). [`scan`] stands before it: it draws the boxes programs ask
//!   for with the old line-drawing alphabet, and sees when the program clears the past.
//! - The lines that leave the top go to a history of [`HISTORY_LINES`] at most: the oldest
//!   one goes first. A line keeps the number it was written with, so a selection and a
//!   place in the history stay true while the program writes.
//! - A program may ask its terminal where the cursor is and what it is (`Replies`): the
//!   answers have a fixed form, and hold nothing but a position. What a program asks beyond
//!   that is ignored: the title of a window, the size of the window, and **the clipboard
//!   (OSC 52), which a container must neither write nor read**.
//! - A line cut because the terminal was too narrow is not laid out again when the width
//!   changes; the program draws its own again if it wants to (a shell its prompt, `top`
//!   everything).
//!
//! Everything stays in memory, and is wiped by nobody but the end of the shell: nothing here
//! logs, writes a file or keeps a copy.

mod scan;

use std::collections::VecDeque;
use std::num::NonZeroU16;
use std::sync::Arc;

use kd_api::pod_shell::{
    TerminalColor, TerminalLine, TerminalModes, TerminalPoint, TerminalRun, TerminalSize,
    TerminalStyle, TerminalView,
};

use self::scan::{Scanned, Scanner};

/// The most lines kept above the screen, for one shell.
pub const HISTORY_LINES: usize = 5_000;

/// The most bytes given to the screen before the lines that left it are taken: a line needs
/// one byte at least, so none is lost.
const CHUNK: usize = 1_024;

/// The terminal of one shell.
pub struct Terminal {
    parser: vt100::Parser<Replies>,
    scanner: Scanner,
    history: VecDeque<Arc<TerminalLine>>,
    /// The number of the first line of the history (of the screen, when it is empty).
    oldest: u64,
    limit: usize,
}

impl Terminal {
    /// An empty terminal.
    pub fn new(size: TerminalSize) -> Terminal {
        Terminal::with_history(size, HISTORY_LINES)
    }

    /// An empty terminal that keeps `limit` lines above its screen.
    fn with_history(size: TerminalSize, limit: usize) -> Terminal {
        let (rows, cols) = cells(size);
        Terminal {
            // Its own history holds a chunk only: ours is compact, and counts its lines.
            parser: vt100::Parser::new_with_callbacks(rows, cols, CHUNK, Replies::default()),
            scanner: Scanner::default(),
            history: VecDeque::new(),
            oldest: 0,
            limit,
        }
    }

    /// Draws what the program wrote, and returns what the terminal answers it (empty most
    /// of the time).
    pub fn write(&mut self, bytes: &[u8]) -> Vec<u8> {
        let size = self.size();
        for part in bytes.chunks(CHUNK) {
            for scanned in self.scanner.scan(part, size) {
                match scanned {
                    Scanned::Draw(bytes) => {
                        for bytes in bytes.chunks(CHUNK) {
                            self.parser.process(bytes);
                            self.take_history();
                        }
                    }
                    Scanned::ForgetPast => {
                        self.oldest += count(self.history.len());
                        self.history.clear();
                    }
                }
            }
        }
        std::mem::take(&mut self.parser.callbacks_mut().bytes)
    }

    /// Its size.
    pub fn size(&self) -> TerminalSize {
        let (rows, cols) = self.parser.screen().size();
        TerminalSize {
            cols: cols.get(),
            rows: rows.get(),
        }
    }

    /// Gives it another size. Returns whether it changed.
    pub fn resize(&mut self, size: TerminalSize) -> bool {
        if size == self.size() {
            return false;
        }
        let (rows, cols) = cells(size);
        self.parser.set_size(rows, cols);
        self.take_history();
        true
    }

    /// What the program asked for.
    pub fn modes(&self) -> TerminalModes {
        let screen = self.parser.screen();
        TerminalModes {
            application_cursor: screen.application_cursor(),
            bracketed_paste: screen.bracketed_paste(),
            full_screen: screen.alternate_screen(),
        }
    }

    /// The lines on screen: from `top` on, or those the program draws now (`None`, and
    /// always while it draws on the second screen).
    pub fn view(&self, top: Option<u64>) -> TerminalView {
        let modes = self.modes();
        let newest = self.oldest + count(self.history.len());
        let first = match top {
            Some(line) if !modes.full_screen => line.clamp(self.oldest, newest),
            _ => newest,
        };
        let rows = self.size().rows;
        let lines = (0..u64::from(rows))
            .filter_map(|row| self.line(first + row))
            .collect();
        let screen = self.parser.screen();
        let (row, cell) = screen.cursor_position();
        let cursor = TerminalPoint {
            line: newest + u64::from(row),
            // After the last cell of a full line, the cursor stands on it.
            cell: cell.min(self.size().cols.saturating_sub(1)),
        };
        let seen = !screen.hide_cursor() && cursor.line < first + u64::from(rows);
        TerminalView {
            first,
            lines,
            oldest: if modes.full_screen {
                newest
            } else {
                self.oldest
            },
            newest,
            cursor: seen.then_some(cursor),
            modes,
        }
    }

    /// The text between two places, the cell of `to` included. A line the terminal cut
    /// because it was too narrow comes back in one piece.
    pub fn text(&self, from: TerminalPoint, to: TerminalPoint) -> String {
        let (from, to) = if from <= to { (from, to) } else { (to, from) };
        let last = self.oldest + count(self.history.len()) + u64::from(self.size().rows) - 1;
        let mut text = String::new();
        for number in from.line.max(self.oldest)..=to.line.min(last) {
            let Some(line) = self.line(number) else {
                continue;
            };
            let start = if number == from.line { from.cell } else { 0 };
            let end = if number == to.line {
                to.cell.saturating_add(1)
            } else {
                u16::MAX
            };
            text.push_str(&between(&line, start, end));
            if number != to.line && !line.wrapped {
                text.push('\n');
            }
        }
        text
    }

    /// The line `number`, of the history or of the screen.
    fn line(&self, number: u64) -> Option<Arc<TerminalLine>> {
        let index = usize::try_from(number.checked_sub(self.oldest)?).ok()?;
        if let Some(line) = self.history.get(index) {
            return Some(Arc::clone(line));
        }
        let row = u16::try_from(index - self.history.len()).ok()?;
        (row < self.size().rows).then(|| Arc::new(read_row(self.parser.screen(), row)))
    }

    /// Takes the lines that left the top of the screen.
    fn take_history(&mut self) {
        let screen = self.parser.screen_mut();
        let left = screen.scrollback_len();
        // The first screen waits behind the second one: its lines are taken when it is back.
        if left == 0 {
            return;
        }
        for back in (1..=left).rev() {
            screen.set_scrollback(back);
            self.history.push_back(Arc::new(read_row(screen, 0)));
        }
        screen.clear_scrollback();
        while self.history.len() > self.limit {
            self.history.pop_front();
            self.oldest += 1;
        }
    }
}

impl std::fmt::Debug for Terminal {
    /// Its size, never what it shows.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Terminal")
            .field("size", &self.size())
            .field("history", &self.history.len())
            .finish_non_exhaustive()
    }
}

/// What the terminal answers to the questions of a program.
#[derive(Default)]
struct Replies {
    bytes: Vec<u8>,
}

impl vt100::Callbacks for Replies {
    fn unhandled_csi(
        &mut self,
        screen: &mut vt100::Screen,
        mark: Option<u8>,
        _: Option<u8>,
        params: &[&[u16]],
        end: char,
    ) {
        let first = params.first().and_then(|param| param.first()).copied();
        match (mark, end, first.unwrap_or(0)) {
            // "Are you well?"
            (None, 'n', 5) => self.bytes.extend_from_slice(b"\x1b[0n"),
            // "Where is the cursor?" (the `sh` of busybox asks at each prompt).
            (None | Some(b'?'), 'n', 6) => {
                let (row, cell) = screen.cursor_position();
                let (_, cols) = screen.size();
                let cell = cell.min(cols.get() - 1);
                let mark = if mark.is_some() { "?" } else { "" };
                self.bytes
                    .extend_from_slice(format!("\x1b[{mark}{};{}R", row + 1, cell + 1).as_bytes());
            }
            // "What are you?": a VT100 with its colours, as xterm says.
            (None, 'c', 0) => self.bytes.extend_from_slice(b"\x1b[?1;2c"),
            (Some(b'>'), 'c', 0) => self.bytes.extend_from_slice(b"\x1b[>0;276;0c"),
            _ => {}
        }
    }
}

/// A size as vt100 takes it: rows, then columns.
fn cells(size: TerminalSize) -> (NonZeroU16, NonZeroU16) {
    let size = TerminalSize::new(size.cols, size.rows);
    (
        NonZeroU16::new(size.rows).unwrap_or(NonZeroU16::MIN),
        NonZeroU16::new(size.cols).unwrap_or(NonZeroU16::MIN),
    )
}

/// A number of lines.
fn count(lines: usize) -> u64 {
    u64::try_from(lines).unwrap_or(u64::MAX)
}

/// Whether the mono fonts of the app draw `character` as wide as its cell. Another one
/// comes from a font of the system, and needs a box to stay in its place.
fn in_the_font(character: char) -> bool {
    matches!(character,
        '\u{20}'..='\u{17f}'
        | '\u{391}'..='\u{3c9}'
        | '\u{410}'..='\u{44f}'
        | '\u{2013}' | '\u{2014}' | '\u{2018}'..='\u{201a}' | '\u{201c}'..='\u{201e}'
        | '\u{2020}'..='\u{2022}' | '\u{2026}'
        | '\u{2190}'..='\u{2199}'
        | '\u{2500}'..='\u{25a1}')
}

/// One row of the screen (or of the past it shows), without its blank end.
fn read_row(screen: &vt100::Screen, row: u16) -> TerminalLine {
    let (_, cols) = screen.size();
    let mut line = TerminalLine {
        runs: Vec::new(),
        wrapped: screen.row_wrapped(row),
    };
    // The blank cells met since the last one that shows something.
    let mut blank: Vec<(TerminalStyle, u16)> = Vec::new();
    let mut col = 0;
    while col < cols.get() {
        let Some(cell) = screen.cell(row, col) else {
            break;
        };
        let style = style_of(cell);
        // A narrower panel may have cut a wide character in two: half of it is left.
        let width = if cell.is_wide() { 2 } else { 1 }.min(cols.get() - col);
        col += width;
        if !cell.has_contents() || cell.contents() == " " {
            match blank.last_mut() {
                Some((last, cells)) if *last == style => *cells += 1,
                _ => blank.push((style, 1)),
            }
            continue;
        }
        for (style, cells) in blank.drain(..) {
            push(
                &mut line,
                &" ".repeat(usize::from(cells)),
                cells,
                false,
                style,
            );
        }
        let text = cell.contents();
        let mut characters = text.chars();
        let placed = width != 1
            || !characters.next().is_some_and(in_the_font)
            || characters.next().is_some();
        push(&mut line, text, width, placed, style);
    }
    // A blank end shows only where the program gave it a colour or a line.
    while blank
        .last()
        .is_some_and(|(style, _)| !shows_when_blank(*style))
    {
        blank.pop();
    }
    for (style, cells) in blank {
        push(
            &mut line,
            &" ".repeat(usize::from(cells)),
            cells,
            false,
            style,
        );
    }
    line
}

/// Adds text to a line: to its last run when the style is the same.
fn push(line: &mut TerminalLine, text: &str, cells: u16, placed: bool, style: TerminalStyle) {
    if !placed
        && let Some(last) = line.runs.last_mut()
        && !last.placed
        && last.style == style
    {
        last.text.push_str(text);
        last.cells += cells;
        return;
    }
    line.runs.push(TerminalRun {
        text: text.to_string(),
        cells,
        placed,
        style,
    });
}

/// Whether a cell without a character still shows something.
fn shows_when_blank(style: TerminalStyle) -> bool {
    style.back != TerminalColor::Default || style.inverse || style.underline
}

/// The style of a cell.
fn style_of(cell: &vt100::Cell) -> TerminalStyle {
    TerminalStyle {
        text: color_of(cell.fgcolor()),
        back: color_of(cell.bgcolor()),
        bold: cell.bold(),
        dim: cell.dim(),
        italic: cell.italic(),
        underline: cell.underline(),
        inverse: cell.inverse(),
    }
}

/// A colour of vt100: the numbers above 15 are the fixed ones of xterm (a cube of 6 x 6 x 6,
/// then 24 greys).
fn color_of(color: vt100::Color) -> TerminalColor {
    match color {
        vt100::Color::Default => TerminalColor::Default,
        vt100::Color::Rgb(red, green, blue) => TerminalColor::Rgb(red, green, blue),
        vt100::Color::Idx(number @ 0..=15) => TerminalColor::Named(number),
        vt100::Color::Idx(number @ 16..=231) => {
            let step = |value: u8| if value == 0 { 0 } else { 55 + 40 * value };
            let number = number - 16;
            TerminalColor::Rgb(step(number / 36), step(number / 6 % 6), step(number % 6))
        }
        vt100::Color::Idx(number) => {
            let grey = 8 + 10 * (number - 232);
            TerminalColor::Rgb(grey, grey, grey)
        }
    }
}

/// The text of `line` from the cell `start` to the cell `end`, `end` left out.
fn between(line: &TerminalLine, start: u16, end: u16) -> String {
    let mut text = String::new();
    let mut at = 0u16;
    for run in &line.runs {
        if run.placed {
            // Half of a wide character is the whole character.
            if at < end && at.saturating_add(run.cells) > start {
                text.push_str(&run.text);
            }
            at = at.saturating_add(run.cells);
            continue;
        }
        for character in run.text.chars() {
            if (start..end).contains(&at) {
                text.push(character);
            }
            at = at.saturating_add(1);
        }
    }
    if end > at {
        text.truncate(text.trim_end_matches(' ').len());
    }
    text
}

#[cfg(test)]
mod tests;
