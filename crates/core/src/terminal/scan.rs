//! What is read in the bytes of a program before the screen gets them.
//!
//! Three things the `vt100` crate does not do, or does not tell:
//!
//! - **Boxes.** `ESC ( 0` changes the lower-case letters into lines and corners: `top`,
//!   `htop`, `mc` and `dialog` draw that way in a container without a UTF-8 locale. The
//!   letters become the characters they stand for.
//! - **The past.** `ESC [ 3 J` (the end of `clear`) and `ESC c` (`reset`) ask the terminal
//!   to forget the lines above the screen: those are ours ([`super::Terminal`]).
//! - **Repeats.** `ESC [ n b` writes the last character `n` times, 65 535 at most, from a
//!   few bytes: more than a screen shows nothing more, and would only take time.

use kd_api::pod_shell::TerminalSize;

/// The most bytes of a control sequence kept until its end. A longer one goes through as it
/// comes.
const MAX_SEQUENCE: usize = 256;

/// A part of what the program wrote.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Scanned {
    /// Bytes for the screen.
    Draw(Vec<u8>),
    /// The lines above the screen go.
    ForgetPast,
}

/// Where the scanner is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum State {
    /// In plain text.
    #[default]
    Text,
    /// After `ESC`.
    Escape,
    /// After `ESC (` or `ESC )`: the next byte names an alphabet.
    Alphabet(usize),
    /// After `ESC` and another intermediate byte.
    Intermediate,
    /// In `ESC [ …`, until its final byte.
    Control,
    /// In a string (`ESC ]`, `ESC P`, `ESC X`, `ESC ^`, `ESC _`), until `BEL` or `ESC \`.
    String,
}

/// Reads the bytes one by one; a sequence may come in several parts.
#[derive(Debug, Default)]
pub(super) struct Scanner {
    state: State,
    /// The control sequence in progress, not given to the screen yet.
    sequence: Vec<u8>,
    /// Whether each of the two alphabets is the one of the lines.
    lines: [bool; 2],
    /// The alphabet in use (`SI` and `SO`).
    active: usize,
}

impl Scanner {
    /// The parts of `bytes`, in order.
    pub(super) fn scan(&mut self, bytes: &[u8], size: TerminalSize) -> Vec<Scanned> {
        let mut parts = Vec::new();
        let mut out = Vec::with_capacity(bytes.len());
        for &byte in bytes {
            if self.byte(byte, size, &mut out) {
                if !out.is_empty() {
                    parts.push(Scanned::Draw(std::mem::take(&mut out)));
                }
                parts.push(Scanned::ForgetPast);
            }
        }
        if !out.is_empty() {
            parts.push(Scanned::Draw(out));
        }
        parts
    }

    /// Reads one byte; returns whether the past goes, once `out` is drawn.
    fn byte(&mut self, byte: u8, size: TerminalSize, out: &mut Vec<u8>) -> bool {
        // Wherever it comes, ESC starts a new sequence and CAN and SUB drop the current one.
        match byte {
            0x1b => {
                out.append(&mut self.sequence);
                self.state = State::Escape;
                return false;
            }
            0x18 | 0x1a => {
                self.sequence.clear();
                self.state = State::Text;
                out.push(byte);
                return false;
            }
            _ => {}
        }
        match self.state {
            State::Text => self.text(byte, out),
            State::Escape => return self.escape(byte, out),
            State::Alphabet(which) => {
                self.lines[which] = byte == b'0';
                self.state = State::Text;
            }
            State::Intermediate => {
                out.push(byte);
                if byte >= 0x30 {
                    self.state = State::Text;
                }
            }
            State::Control => return self.control(byte, size, out),
            State::String => {
                out.push(byte);
                if byte == 0x07 {
                    self.state = State::Text;
                }
            }
        }
        false
    }

    /// A byte of plain text.
    fn text(&mut self, byte: u8, out: &mut Vec<u8>) {
        match byte {
            0x0e => self.active = 1,
            0x0f => self.active = 0,
            _ => match self.lines[self.active]
                .then(|| line_character(byte))
                .flatten()
            {
                Some(character) => {
                    out.extend_from_slice(character.encode_utf8(&mut [0; 4]).as_bytes());
                }
                None => out.push(byte),
            },
        }
    }

    /// The byte after `ESC`.
    fn escape(&mut self, byte: u8, out: &mut Vec<u8>) -> bool {
        self.state = match byte {
            b'(' => State::Alphabet(0),
            b')' => State::Alphabet(1),
            b'[' => {
                self.sequence.extend_from_slice(b"\x1b[");
                State::Control
            }
            b']' | b'P' | b'X' | b'^' | b'_' => {
                out.extend_from_slice(&[0x1b, byte]);
                State::String
            }
            0x20..=0x2f => {
                out.extend_from_slice(&[0x1b, byte]);
                State::Intermediate
            }
            _ => {
                out.extend_from_slice(&[0x1b, byte]);
                State::Text
            }
        };
        if byte == b'c' {
            self.lines = [false; 2];
            self.active = 0;
            return true;
        }
        false
    }

    /// A byte of `ESC [ …`.
    fn control(&mut self, byte: u8, size: TerminalSize, out: &mut Vec<u8>) -> bool {
        self.sequence.push(byte);
        if !(0x40..=0x7e).contains(&byte) {
            if self.sequence.len() >= MAX_SEQUENCE {
                out.append(&mut self.sequence);
            }
            return false;
        }
        self.state = State::Text;
        let forgets = self.sequence == b"\x1b[3J";
        if byte == b'b' {
            let most = u32::from(size.cols) * u32::from(size.rows);
            // Without its start, the sequence was too long and went through already.
            let count = self.sequence.strip_prefix(b"\x1b[");
            let asked = count
                .and_then(|count| count.strip_suffix(b"b"))
                .and_then(|count| std::str::from_utf8(count).ok())
                .and_then(|count| count.parse::<u32>().ok());
            if asked.is_some_and(|asked| asked > most) {
                self.sequence.clear();
                out.extend_from_slice(format!("\x1b[{most}b").as_bytes());
            }
        }
        out.append(&mut self.sequence);
        forgets
    }
}

/// What a letter of the line-drawing alphabet of the VT100 stands for.
fn line_character(byte: u8) -> Option<char> {
    Some(match byte {
        b'`' => '◆',
        b'a' => '▒',
        b'f' => '°',
        b'g' => '±',
        b'j' => '┘',
        b'k' => '┐',
        b'l' => '┌',
        b'm' => '└',
        b'n' => '┼',
        b'o' => '⎺',
        b'p' => '⎻',
        b'q' => '─',
        b'r' => '⎼',
        b's' => '⎽',
        b't' => '├',
        b'u' => '┤',
        b'v' => '┴',
        b'w' => '┬',
        b'x' => '│',
        b'y' => '≤',
        b'z' => '≥',
        b'{' => 'π',
        b'|' => '≠',
        b'}' => '£',
        b'~' => '·',
        _ => return None,
    })
}
