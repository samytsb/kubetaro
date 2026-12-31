//! The shells the app opens in a container, in its own panel: what each one is, how it
//! goes, how it ended, and the screen its program draws.
//!
//! What is typed and what is shown never leaves the memory of the app. The types that
//! hold it ([`TerminalView`], [`TerminalLine`], [`TerminalRun`]) cannot be serialized,
//! and their `Debug` gives sizes, never the text: they cannot end in a log, a file, the
//! diagnostic report or the assistant by accident.

use std::fmt;
use std::sync::Arc;

use crate::debug_shell::{DebugEnd, DebugShell, DebugStep};
use crate::key::ObjectKey;

/// The number of one shell, unique for the whole life of the app: a shell closed never
/// gives its number to another.
pub type ShellId = u64;

/// One shell of the panel: its tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellSummary {
    /// Its number.
    pub id: ShellId,
    /// The Pod.
    pub pod: ObjectKey,
    /// The container.
    pub container: String,
    /// The program asked for (`sh`, `bash`).
    pub program: String,
    /// What it is beside, when the app opened it in a debug container.
    pub debug: Option<DebugShell>,
    /// Where it stands.
    pub state: ShellState,
}

impl ShellSummary {
    /// Whether the program may still run in the container: closing it ends something.
    pub fn runs(&self) -> bool {
        !matches!(self.state, ShellState::Ended(_))
    }
}

/// Where a shell stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellState {
    /// Its debug container is not there yet.
    Starting(DebugStep),
    /// The connection is being made.
    Connecting,
    /// The program runs.
    Open,
    /// It ended; its last screen stays until its tab is closed.
    Ended(ShellEnd),
}

/// Why a shell ended, or never started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellEnd {
    /// The program ended by itself (`exit`, ⌃D).
    Exited {
        /// Its exit code.
        code: i32,
    },
    /// The program was killed (code 137) while the shell ran: its container stopped, its Pod
    /// was deleted, or it had no memory left. The cluster does not say which.
    Killed,
    /// The connection was cut while the shell ran.
    ConnectionLost,
    /// The image does not hold the program (a distroless image).
    NoProgram,
    /// The cluster refuses it to this identity (403).
    Forbidden {
        /// What the API server said, cleaned for display.
        message: String,
    },
    /// The Pod or the container no longer exists, or does not run now.
    NotRunning,
    /// The API server could not be reached.
    Unreachable,
    /// Its debug container could not be added, or never ran.
    Debug(DebugEnd),
    /// The cluster does not know this identity (401), or a rule of the cluster refuses it (403).
    Refused {
        /// What it said, cleaned for display (empty: nothing).
        message: String,
    },
    /// Anything else the cluster, or what stands before it, answered; or nothing was sent.
    Failed {
        /// The HTTP status of the answer, when there is one.
        status: Option<u16>,
        /// What it said, cleaned for display (empty: nothing).
        message: String,
    },
}

/// The size of a terminal, in cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalSize {
    /// The columns.
    pub cols: u16,
    /// The rows.
    pub rows: u16,
}

impl TerminalSize {
    /// The smallest terminal: under it the programs draw nothing readable.
    pub const MIN: TerminalSize = TerminalSize { cols: 20, rows: 2 };
    /// The largest one.
    pub const MAX: TerminalSize = TerminalSize {
        cols: 500,
        rows: 200,
    };

    /// `cols` by `rows`, kept between [`TerminalSize::MIN`] and [`TerminalSize::MAX`].
    pub fn new(cols: u16, rows: u16) -> TerminalSize {
        TerminalSize {
            cols: cols.clamp(Self::MIN.cols, Self::MAX.cols),
            rows: rows.clamp(Self::MIN.rows, Self::MAX.rows),
        }
    }
}

impl Default for TerminalSize {
    /// 80 by 24, before the panel was measured.
    fn default() -> Self {
        TerminalSize { cols: 80, rows: 24 }
    }
}

/// A colour a program asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TerminalColor {
    /// The one of the panel.
    #[default]
    Default,
    /// One of the 16 named colours (0 to 15), which the app draws with its own.
    Named(u8),
    /// An exact colour (the 256 of the palette above 15, and the direct ones).
    Rgb(u8, u8, u8),
}

/// How a run of text is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TerminalStyle {
    /// The text.
    pub text: TerminalColor,
    /// What is behind it.
    pub back: TerminalColor,
    /// Bold.
    pub bold: bool,
    /// Dim.
    pub dim: bool,
    /// Italic.
    pub italic: bool,
    /// Underlined.
    pub underline: bool,
    /// The two colours swapped.
    pub inverse: bool,
}

/// Text drawn in one style.
#[derive(Clone, PartialEq, Eq)]
pub struct TerminalRun {
    /// The text.
    pub text: String,
    /// The cells it covers. A run of one character per cell, unless [`Self::placed`].
    pub cells: u16,
    /// One character the font may draw wider or narrower than its cells (an ideogram,
    /// an emoji, a symbol): it needs a box of [`Self::cells`] cells.
    pub placed: bool,
    /// Its style.
    pub style: TerminalStyle,
}

impl fmt::Debug for TerminalRun {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "TerminalRun({} cells)", self.cells)
    }
}

/// One line of a terminal, without the blank cells of its end.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct TerminalLine {
    /// Its text, by style.
    pub runs: Vec<TerminalRun>,
    /// The text goes on with the next line: the terminal was too narrow.
    pub wrapped: bool,
}

impl TerminalLine {
    /// The cells it covers.
    pub fn cells(&self) -> u16 {
        self.runs
            .iter()
            .fold(0, |cells, run| cells.saturating_add(run.cells))
    }

    /// Its text.
    pub fn text(&self) -> String {
        self.runs.iter().map(|run| run.text.as_str()).collect()
    }
}

impl fmt::Debug for TerminalLine {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "TerminalLine({} cells)", self.cells())
    }
}

/// A place in a terminal: a line, counted from the first one the program ever wrote,
/// and a cell of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct TerminalPoint {
    /// The line.
    pub line: u64,
    /// The cell.
    pub cell: u16,
}

/// What the keys and the wheel depend on: what the program asked its terminal for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TerminalModes {
    /// The arrows are sent as `ESC O A` and not `ESC [ A` (`vi`, `less`).
    pub application_cursor: bool,
    /// A paste is announced, so that the program does not run it line by line.
    pub bracketed_paste: bool,
    /// The program draws on the second screen (`vi`, `top`): there is nothing above.
    pub full_screen: bool,
}

/// The part of a terminal on screen.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TerminalView {
    /// The number of the first line of [`Self::lines`].
    pub first: u64,
    /// The lines on screen, as many as the terminal has rows.
    pub lines: Vec<Arc<TerminalLine>>,
    /// The oldest line kept.
    pub oldest: u64,
    /// The first line of the last screen: a view that starts there shows what the program
    /// draws now.
    pub newest: u64,
    /// Where the cursor is; `None` when the program hides it or it is not on screen.
    pub cursor: Option<TerminalPoint>,
    /// What the program asked for.
    pub modes: TerminalModes,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_of_a_terminal_never_shows_in_a_debug_output() {
        let line = TerminalLine {
            runs: vec![TerminalRun {
                text: String::from("DB_PASSWORD=hunter2"),
                cells: 19,
                placed: false,
                style: TerminalStyle::default(),
            }],
            wrapped: false,
        };
        let view = TerminalView {
            lines: vec![Arc::new(line)],
            ..TerminalView::default()
        };
        let printed = format!("{view:?}");
        assert!(!printed.contains("hunter2"), "{printed}");
        assert!(printed.contains("19 cells"));
    }

    #[test]
    fn a_size_stays_within_what_a_program_can_draw() {
        assert_eq!(TerminalSize::new(0, 0), TerminalSize::MIN);
        assert_eq!(TerminalSize::new(120, 30).cols, 120);
        assert_eq!(TerminalSize::new(u16::MAX, u16::MAX), TerminalSize::MAX);
    }
}
