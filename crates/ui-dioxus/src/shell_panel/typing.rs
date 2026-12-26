//! From the keyboard to a program: what each key sends, and the text of the field that
//! takes the characters.
//!
//! The keys that write nothing (Enter, the arrows, Ctrl and a letter) are turned into the
//! bytes a terminal sends for them ([`press`]). The characters are left to a text field
//! nobody sees ([`Field`]): the system composes them there (`^` then `e`, the accents of a
//! held key, an input method, the emoji panel), and what it changes in the field goes to
//! the program.
//!
//! What is typed is never printed: [`Field`] has no text in its `Debug`.

use dioxus::prelude::{Key, Modifiers};
use kd_api::pod_shell::TerminalModes;

use super::screen::Scroll;

/// One key press in a terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalKey {
    /// The key.
    pub key: Key,
    /// The physical digit key, whatever the layout writes with it.
    pub digit: Option<u8>,
    /// Shift is held.
    pub shift: bool,
    /// Ctrl is held.
    pub ctrl: bool,
    /// Alt (Option) is held.
    pub alt: bool,
    /// Cmd on macOS, the Windows key elsewhere.
    pub meta: bool,
    /// The key is held down: this press repeats it.
    pub repeat: bool,
    /// The system composes a character with it.
    pub composing: bool,
}

impl TerminalKey {
    /// `key` with `modifiers`.
    pub fn new(key: Key, modifiers: Modifiers) -> TerminalKey {
        TerminalKey {
            key,
            digit: None,
            shift: modifiers.contains(Modifiers::SHIFT),
            ctrl: modifiers.contains(Modifiers::CONTROL),
            alt: modifiers.contains(Modifiers::ALT),
            meta: modifiers.contains(Modifiers::META),
            repeat: false,
            composing: false,
        }
    }

    /// The number xterm gives to the modifiers held with a key; 1: none.
    fn modifier_code(&self) -> u8 {
        1 + u8::from(self.shift) + 2 * u8::from(self.alt) + 4 * u8::from(self.ctrl)
    }

    fn is_letter(&self, letter: &str) -> bool {
        matches!(&self.key, Key::Character(text) if text.eq_ignore_ascii_case(letter))
    }
}

/// What a key does in a terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Press {
    /// These bytes go to the program.
    Send(Vec<u8>),
    /// The field takes it: what it writes comes back as text.
    Field,
    /// The system has it (⌘Q, ⌘V): the terminal and the window do nothing.
    System,
    /// Nothing, neither here nor in the system.
    Nothing,
    /// The terminal moves, not the program.
    Scroll(Scroll),
    /// The selected text goes to the clipboard.
    Copy,
    /// Everything is selected.
    SelectAll,
    /// The keyboard goes back to the app (⇧Esc).
    Leave,
    /// The next shell (⌘5).
    Next,
    /// The tab of a shell that ended closes (Enter).
    Close,
}

/// Whether the shortcuts are those of macOS.
const MAC: bool = cfg!(target_os = "macos");

/// What `key` does while the program runs (`runs`), or on the last screen of one that ended.
/// `mac`: ⌘ is the key of the shortcuts, and Option writes characters.
pub fn press(key: &TerminalKey, modes: TerminalModes, runs: bool) -> Press {
    press_on(key, modes, runs, MAC)
}

fn press_on(key: &TerminalKey, modes: TerminalModes, runs: bool, mac: bool) -> Press {
    if key.composing {
        return Press::Field;
    }
    if let Some(own) = own_key(key, mac) {
        return own;
    }
    if !runs {
        return match key.key {
            Key::Enter => Press::Close,
            Key::Escape => Press::Leave,
            _ if key.meta => Press::System,
            _ => Press::Nothing,
        };
    }
    if key.meta {
        // The field is never seen: moving in it, or undoing, would change what is typed.
        return match &key.key {
            Key::Character(text) if !["z", "x"].contains(&text.to_lowercase().as_str()) => {
                Press::System
            }
            _ => Press::Nothing,
        };
    }
    match bytes_of(key, modes, mac) {
        Some(bytes) => Press::Send(bytes),
        None => match &key.key {
            Key::Character(_) | Key::Dead | Key::Unidentified | Key::Process => Press::Field,
            _ => Press::System,
        },
    }
}

/// The keys the terminal keeps for itself.
fn own_key(key: &TerminalKey, mac: bool) -> Option<Press> {
    let command = if mac {
        key.meta && !key.ctrl
    } else {
        key.ctrl && !key.meta
    } && !key.alt;
    if key.digit == Some(super::DIGIT) && command && !key.shift {
        return Some(Press::Next);
    }
    if key.shift && !key.ctrl && !key.alt && !key.meta {
        let scroll = match key.key {
            Key::Escape => return Some(Press::Leave),
            Key::PageUp => Scroll::Pages(-1),
            Key::PageDown => Scroll::Pages(1),
            Key::Home => Scroll::Start,
            Key::End => Scroll::End,
            _ => return None,
        };
        return Some(Press::Scroll(scroll));
    }
    // Outside macOS, Ctrl and a letter are for the program: Shift makes them ours.
    if command && key.shift != mac {
        if key.is_letter("c") {
            return Some(Press::Copy);
        }
        if key.is_letter("a") {
            return Some(Press::SelectAll);
        }
        if key.is_letter("v") && !mac {
            return Some(Press::System);
        }
    }
    None
}

/// The bytes a terminal sends for `key`; `None` for a character the field writes.
fn bytes_of(key: &TerminalKey, modes: TerminalModes, mac: bool) -> Option<Vec<u8>> {
    let escaped = |bytes: &[u8]| [b"\x1b", bytes].concat();
    let code = key.modifier_code();
    // An arrow, Home or End: its letter; with a modifier, the number of the modifier too.
    let letter = |letter: char| {
        if code > 1 {
            format!("\x1b[1;{code}{letter}")
        } else if modes.application_cursor {
            format!("\x1bO{letter}")
        } else {
            format!("\x1b[{letter}")
        }
        .into_bytes()
    };
    // The other keys of the block: a number.
    let number = |number: u8| {
        if code > 1 {
            format!("\x1b[{number};{code}~")
        } else {
            format!("\x1b[{number}~")
        }
        .into_bytes()
    };
    let first_four = |letter: char| {
        if code > 1 {
            format!("\x1b[1;{code}{letter}")
        } else {
            format!("\x1bO{letter}")
        }
        .into_bytes()
    };
    Some(match &key.key {
        Key::Enter if key.alt => escaped(b"\r"),
        Key::Enter => b"\r".to_vec(),
        Key::Tab if key.shift => b"\x1b[Z".to_vec(),
        Key::Tab => b"\t".to_vec(),
        Key::Escape => b"\x1b".to_vec(),
        Key::Backspace if key.alt => escaped(b"\x7f"),
        Key::Backspace if key.ctrl => vec![0x08],
        Key::Backspace => vec![0x7f],
        // A word back and a word forward, as every shell reads them.
        Key::ArrowLeft if key.alt && !key.ctrl && !key.shift => escaped(b"b"),
        Key::ArrowRight if key.alt && !key.ctrl && !key.shift => escaped(b"f"),
        Key::ArrowUp => letter('A'),
        Key::ArrowDown => letter('B'),
        Key::ArrowRight => letter('C'),
        Key::ArrowLeft => letter('D'),
        Key::Home => letter('H'),
        Key::End => letter('F'),
        Key::Insert => number(2),
        Key::Delete => number(3),
        Key::PageUp => number(5),
        Key::PageDown => number(6),
        Key::F1 => first_four('P'),
        Key::F2 => first_four('Q'),
        Key::F3 => first_four('R'),
        Key::F4 => first_four('S'),
        Key::F5 => number(15),
        Key::F6 => number(17),
        Key::F7 => number(18),
        Key::F8 => number(19),
        Key::F9 => number(20),
        Key::F10 => number(21),
        Key::F11 => number(23),
        Key::F12 => number(24),
        Key::Character(text) => {
            // Ctrl and Alt together are AltGr on some keyboards: it writes a character.
            if key.ctrl && !key.alt {
                control(text)?
            } else if key.alt && !key.ctrl && !mac {
                escaped(text.as_bytes())
            } else if key.repeat && !key.alt {
                // A key held down repeats, instead of offering its accents.
                text.as_bytes().to_vec()
            } else {
                return None;
            }
        }
        _ => return None,
    })
}

/// The control character of Ctrl and `text`.
fn control(text: &str) -> Option<Vec<u8>> {
    let mut chars = text.chars();
    let (first, None) = (chars.next()?, chars.next()) else {
        return None;
    };
    let byte = match first.to_ascii_lowercase() {
        letter @ 'a'..='z' => letter as u8 - b'a' + 1,
        ' ' | '@' | '2' => 0x00,
        '[' | '3' => 0x1b,
        '\\' | '4' => 0x1c,
        ']' => 0x1d,
        '^' | '6' => 0x1e,
        '_' | '/' | '-' | '7' => 0x1f,
        '?' | '8' => 0x7f,
        already if (already as u32) < 0x20 => already as u8,
        _ => return None,
    };
    Some(vec![byte])
}

/// The length from which the field is emptied, in characters: long enough for the system to
/// read the words before the cursor, short enough to compare at each key.
const FIELD_CHARS: usize = 64;

/// The text field nobody sees. It keeps what it wrote already, so that only what changed
/// goes to the program.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Field {
    /// The text of the field the program has.
    known: String,
    /// The text of the field when it was last emptied: a key pressed before the page is
    /// drawn again still finds it there.
    before: String,
    /// The last text of the field, while the system composes a character.
    pending: Option<String>,
    composing: bool,
    /// The next change is a paste.
    pasted: bool,
    /// Which of its two empty values the field has.
    turn: bool,
}

impl std::fmt::Debug for Field {
    /// Never what was typed.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Field")
            .field("chars", &self.known.chars().count())
            .field("composing", &self.composing)
            .finish()
    }
}

impl Field {
    /// The text the page draws in the field: the one it has, a character being composed
    /// included, until it is emptied. It is written at each drawing, so any other would take the
    /// place of what was just typed.
    pub fn value(&self) -> &str {
        self.pending.as_deref().unwrap_or(&self.known)
    }

    /// The system starts to compose a character.
    pub fn compose(&mut self) {
        self.composing = true;
    }

    /// The character is composed: the bytes to send.
    pub fn composed(&mut self, modes: TerminalModes) -> Vec<u8> {
        self.composing = false;
        match self.pending.take() {
            Some(value) => self.changed(&value, modes),
            None => Vec::new(),
        }
    }

    /// A key is pressed: what the field gets from it is typed. A paste that wrote nothing (a
    /// picture in the clipboard) is over.
    pub fn key(&mut self) {
        self.pasted = false;
    }

    /// The next change of the field is a paste.
    pub fn paste(&mut self) {
        self.pasted = true;
    }

    /// The field has the text `value`: the bytes to send.
    pub fn changed(&mut self, value: &str, modes: TerminalModes) -> Vec<u8> {
        if self.composing {
            self.pending = Some(value.to_string());
            return Vec::new();
        }
        // A key pressed before the field was emptied on the page: half of the old text is
        // too much to have been typed since.
        let held = common_prefix(&self.before, value);
        let old = !self.before.is_empty() && held * 2 >= self.before.chars().count();
        let from = if old { &self.before } else { &self.known };
        let same = common_prefix(from, value);
        let removed = from.chars().count() - same;
        let added: String = value.chars().skip(same).collect();
        let bytes = if std::mem::take(&mut self.pasted) {
            paste_bytes(&added, modes)
        } else {
            let mut bytes = vec![0x7f; removed];
            bytes.extend(added.replace("\r\n", "\r").replace('\n', "\r").into_bytes());
            bytes
        };
        if old {
            self.before = value.to_string();
        } else {
            self.before.clear();
            self.known = value.to_string();
            if self.known.chars().count() >= FIELD_CHARS {
                self.empty();
            }
        }
        bytes
    }

    /// Empties the field at the next drawing: nothing in it, or one space, in turn. The same
    /// text pasted again then differs from the one before.
    fn empty(&mut self) {
        self.turn = !self.turn;
        let empty = String::from(if self.turn { " " } else { "" });
        self.before = std::mem::replace(&mut self.known, empty);
    }
}

/// How many characters `a` and `b` start with in common.
fn common_prefix(a: &str, b: &str) -> usize {
    a.chars()
        .zip(b.chars())
        .take_while(|(one, other)| one == other)
        .count()
}

/// The bytes of a paste: a line ends as Enter does, and the text cannot end the paste by
/// itself nor give an order to the terminal.
fn paste_bytes(text: &str, modes: TerminalModes) -> Vec<u8> {
    let text: String = text
        .replace("\r\n", "\r")
        .replace('\n', "\r")
        .chars()
        .filter(|char| *char != '\x1b' && *char != '\u{9b}')
        .collect();
    if modes.bracketed_paste {
        format!("\x1b[200~{text}\x1b[201~").into_bytes()
    } else {
        text.into_bytes()
    }
}

/// The bytes of a wheel over a program that has the whole terminal (`less`, `vi`): there is
/// nothing above, so the wheel is the arrows.
pub fn wheel_bytes(lines: i64, modes: TerminalModes) -> Vec<u8> {
    let arrow = match (lines < 0, modes.application_cursor) {
        (true, true) => "\x1bOA",
        (true, false) => "\x1b[A",
        (false, true) => "\x1bOB",
        (false, false) => "\x1b[B",
    };
    let count = usize::try_from(lines.unsigned_abs()).unwrap_or(0).min(50);
    arrow.repeat(count).into_bytes()
}

#[cfg(test)]
mod tests;
