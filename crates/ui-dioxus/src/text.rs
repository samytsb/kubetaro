//! Small text helpers: middle truncation and the display filter for text that comes
//! from the cluster.

use std::borrow::Cow;

/// The ellipsis that replaces the middle of a long name.
pub const ELLIPSIS: char = '…';

/// Width of one mono character, as a fraction of the font size (JetBrains Mono, SF Mono and
/// Menlo all advance 0.6 em).
pub const MONO_ADVANCE_EM: f64 = 0.6;

/// Shortens `text` to at most `max_chars` characters by replacing its middle with
/// `…`, keeping a little more of the end (the distinctive suffix of generated names).
/// Text that fits is returned as is.
pub fn middle_truncate(text: &str, max_chars: usize) -> Cow<'_, str> {
    let count = text.chars().count();
    if count <= max_chars {
        return Cow::Borrowed(text);
    }
    if max_chars <= 1 {
        return Cow::Owned(ELLIPSIS.to_string());
    }
    let kept = max_chars - 1;
    let head = kept / 2;
    let tail = kept - head;
    let mut out: String = text.chars().take(head).collect();
    out.push(ELLIPSIS);
    out.extend(text.chars().skip(count - tail));
    Cow::Owned(out)
}

/// The advance of the widest font of the mono family as the webview draws it, as a
/// fraction of the font size: SF Mono in WebKit (7.42 px at 12 px, where JetBrains Mono
/// and Menlo advance 0.6 em). A name cut to fill a box exactly counts in it
/// ([`mono_fit_chars`]), so that it never overflows its box (a second ellipsis at its
/// end) whichever font draws it.
pub const MONO_ADVANCE_EM_WIDEST: f64 = 0.62;

/// How many mono characters of `font_size` px surely fit in `width` px, in the widest
/// font of the family ([`MONO_ADVANCE_EM_WIDEST`]).
pub fn mono_fit_chars(width: f64, font_size: f64) -> usize {
    chars_in(width, font_size * MONO_ADVANCE_EM_WIDEST)
}

/// The width of `chars` mono characters of `font_size` px in the widest font of the
/// family ([`MONO_ADVANCE_EM_WIDEST`]).
pub fn mono_fit_width(chars: usize, font_size: f64) -> f64 {
    let chars = f64::from(u32::try_from(chars).unwrap_or(u32::MAX));
    chars * font_size * MONO_ADVANCE_EM_WIDEST
}

/// How many mono characters of `font_size` px fit in `width` px.
pub fn mono_chars_in(width: f64, font_size: f64) -> usize {
    chars_in(width, font_size * MONO_ADVANCE_EM)
}

/// How many characters of `advance` px fit in `width` px.
fn chars_in(width: f64, advance: f64) -> usize {
    if width <= 0.0 || advance <= 0.0 {
        return 0;
    }
    let chars = (width / advance).floor();
    if chars.is_finite() && chars > 0.0 {
        // `as` on a finite, positive, floored value cannot wrap for any window width.
        chars as usize
    } else {
        0
    }
}

/// The width of `chars` mono characters of `font_size` px.
pub fn mono_text_width(chars: usize, font_size: f64) -> f64 {
    let chars = f64::from(u32::try_from(chars).unwrap_or(u32::MAX));
    chars * font_size * MONO_ADVANCE_EM
}

/// The weight of a text of the UI font, for [`ui_text_width`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Weight {
    /// Regular (cells).
    Regular,
    /// Medium (column headers): a little wider.
    Medium,
}

/// The advances of the UI font (SF Pro Text, regular), in thousandths of an em, of the
/// printable ASCII characters (space to `~`), as the webview measures them at 12 px
/// (a little wider than at 13 px). Every digit takes the widest one (tabular numbers).
const UI_ADVANCES: [u16; 95] = [
    // ' ' to '/'
    282, 311, 478, 630, 630, 926, 712, 297, 382, 382, 472, 630, 297, 472, 297, 305,
    // '0' to '?'
    644, 644, 644, 644, 644, 644, 644, 644, 644, 644, 297, 297, 630, 630, 630, 513,
    // '@' to 'O'
    918, 674, 658, 716, 727, 596, 573, 747, 743, 268, 539, 659, 568, 874, 743, 772,
    // 'P' to '_'
    636, 772, 654, 638, 634, 738, 674, 968, 679, 656, 662, 382, 305, 382, 630, 547,
    // '`' to 'o'
    500, 552, 615, 560, 615, 572, 362, 610, 589, 248, 247, 543, 253, 871, 584, 591,
    // 'p' to '~'
    611, 610, 391, 515, 364, 584, 542, 775, 525, 543, 540, 382, 259, 382, 630,
];

/// The Latin-1 letters U+00C0 to U+00FF, as the ASCII character that advances as much
/// or a little more (`Æ` as `W`, `ß` as `G`, `×` as `+`).
const LATIN1_LIKE: &[u8; 64] = b"AAAAAAWCEEEEIIIIDNOOOOO+OUUUUYPGaaaaaamceeeeiiiionooooo+ouuuuypy";

/// The advance of `ch` in the UI font, in thousandths of an em ([`UI_ADVANCES`]).
fn ui_advance(ch: char) -> u32 {
    let ascii = |byte: u8| u32::from(UI_ADVANCES[usize::from(byte - b' ')]);
    match ch {
        ' '..='~' => ascii(ch as u8),
        '\u{a0}' | '\u{202f}' => ascii(b' '),
        '\u{c0}'..='\u{ff}' => ascii(LATIN1_LIKE[ch as usize - 0xc0]),
        '·' => 314,
        '–' => 598,
        '—' => 885,
        '…' => 855,
        '←' | '↑' | '→' | '↓' => 793,
        '↻' => 825,
        // Other scripts: as wide as a CJK character, never short.
        _ => 1_000,
    }
}

/// WebKitGTK advances each letter by whole pixels; WebKit on macOS and Chromium on Windows by
/// fractions of one, as the tables of this module say.
const WHOLE_PIXELS: bool = cfg!(target_os = "linux");

/// The px that letters advance by at `em` px, each of `advances` in thousandths of an em. On
/// `whole` pixels no letter is counted narrower than its table says: the font drawn is not
/// always the one of the table.
fn advance_px(advances: impl Iterator<Item = u32>, em: f64, whole: bool) -> f64 {
    let px = |thousandths: u32| f64::from(thousandths) / 1_000.0 * em;
    if whole {
        advances.map(|own| px(own).max(px(own).round())).sum()
    } else {
        px(advances.sum())
    }
}

/// The width `text` takes in the UI font of `font_size` px and `weight`, as the webview
/// draws it (measured advances, [`UI_ADVANCES`]), with one pixel more for the rounding:
/// never short for the Latin scripts of the catalog. Medium is up to 6 % wider than
/// regular for a letter (4.5 % taken, the pixel covers the rest); from 13 px the text
/// is set at most 99.4 % as wide as at 12 px.
pub fn ui_text_width(text: &str, font_size: f64, weight: Weight) -> f64 {
    let medium = match weight {
        Weight::Regular => 1.0,
        Weight::Medium => 1.045,
    };
    let size = if font_size >= 13.0 { 0.994 } else { 1.0 };
    let em = font_size * medium * size;
    (advance_px(text.chars().map(ui_advance), em, WHOLE_PIXELS) + 1.0).ceil()
}

/// The letters of a list and of the headline, in Mona Sans. The width axis of the font is what
/// lets a table hold this much, so each face has its own advances.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Face {
    /// A plain cell and the header of a column (the role `cell`).
    Cell,
    /// The name of a row, and a status that fails or waits.
    Strong,
    /// A status of more than [`LONG_STATUS`] letters, condensed (the role `cell-long`).
    Condensed,
    /// The sentence of the Overview (the role `headline`).
    Headline,
}

impl Face {
    /// What the role adds after each letter, in em.
    fn spacing(self) -> f64 {
        match self {
            Face::Headline => -0.028,
            Face::Cell | Face::Strong | Face::Condensed => 0.0,
        }
    }
}

/// A status with more letters than this one is condensed.
pub const LONG_STATUS: usize = 20;

/// The advances of Mona Sans in thousandths of an em, of the printable ASCII characters
/// (space to `~`), measured at 1 000 px: `wght` 440, `wdth` 89, tabular figures.
const CELL_ADVANCES: [u16; 95] = [
    // ' ' to '/'
    219, 221, 344, 573, 553, 759, 672, 169, 298, 298, 288, 548, 182, 352, 173, 334,
    // '0' to '?'
    548, 548, 548, 548, 548, 548, 548, 548, 548, 548, 173, 182, 548, 548, 548, 460,
    // '@' to 'O'
    801, 584, 568, 621, 613, 497, 485, 652, 636, 229, 319, 565, 442, 749, 636, 649,
    // 'P' to '_'
    549, 670, 587, 540, 494, 610, 586, 836, 584, 559, 512, 313, 330, 313, 548, 415,
    // '`' to 'o'
    235, 514, 514, 473, 514, 463, 268, 503, 513, 212, 212, 465, 212, 813, 513, 500,
    // 'p' to '~'
    514, 514, 315, 434, 295, 513, 441, 636, 461, 437, 402, 342, 243, 342, 548,
];

/// The same at `wght` 540.
const STRONG_ADVANCES: [u16; 95] = [
    // ' ' to '/'
    211, 230, 365, 587, 559, 769, 680, 178, 309, 309, 288, 548, 192, 362, 183, 355,
    // '0' to '?'
    548, 548, 548, 548, 548, 548, 548, 548, 548, 548, 183, 192, 548, 548, 548, 473,
    // '@' to 'O'
    802, 598, 576, 626, 619, 504, 493, 658, 643, 242, 331, 582, 451, 761, 640, 652,
    // 'P' to '_'
    557, 677, 595, 548, 503, 614, 598, 853, 602, 577, 520, 323, 348, 323, 548, 422,
    // '`' to 'o'
    254, 527, 527, 484, 527, 478, 289, 516, 526, 225, 225, 488, 225, 826, 526, 509,
    // 'p' to '~'
    527, 527, 329, 447, 312, 526, 462, 665, 487, 457, 417, 353, 249, 353, 548,
];

/// The same at `wght` 540, `wdth` 78, figures as they are.
const CONDENSED_ADVANCES: [u16; 95] = [
    // ' ' to '/'
    199, 203, 329, 510, 455, 684, 583, 158, 267, 267, 265, 495, 175, 319, 164, 293,
    // '0' to '?'
    468, 287, 416, 436, 462, 441, 460, 427, 452, 460, 164, 175, 495, 495, 495, 402,
    // '@' to 'O'
    692, 474, 452, 481, 489, 380, 367, 504, 499, 212, 255, 465, 339, 618, 504, 499,
    // 'P' to '_'
    450, 519, 474, 441, 385, 495, 466, 709, 471, 459, 410, 279, 295, 279, 495, 379,
    // '`' to 'o'
    254, 432, 432, 398, 432, 400, 245, 427, 437, 197, 197, 396, 197, 685, 437, 419,
    // 'p' to '~'
    432, 432, 273, 373, 243, 437, 376, 577, 389, 368, 319, 303, 214, 303, 495,
];

/// The same at `wght` 560, `wdth` 102, figures as they are.
const HEADLINE_ADVANCES: [u16; 95] = [
    // ' ' to '/'
    221, 256, 403, 668, 666, 863, 777, 197, 354, 354, 309, 610, 211, 406, 203, 426,
    // '0' to '?'
    629, 393, 569, 591, 640, 603, 627, 573, 607, 627, 203, 211, 610, 610, 610, 547,
    // '@' to 'O'
    915, 733, 704, 775, 753, 634, 622, 817, 791, 274, 413, 709, 567, 911, 783, 810,
    // 'P' to '_'
    670, 840, 721, 662, 628, 737, 742, 1009, 742, 705, 635, 369, 409, 369, 610, 466,
    // '`' to 'o'
    259, 629, 629, 576, 629, 566, 340, 610, 621, 254, 254, 590, 254, 975, 621, 605,
    // 'p' to '~'
    629, 629, 388, 527, 385, 622, 558, 769, 592, 554, 521, 407, 284, 407, 610,
];

/// The advance of `ch` in `face`, in thousandths of an em.
fn face_advance(ch: char, face: Face) -> u32 {
    let table = match face {
        Face::Cell => &CELL_ADVANCES,
        Face::Strong => &STRONG_ADVANCES,
        Face::Condensed => &CONDENSED_ADVANCES,
        Face::Headline => &HEADLINE_ADVANCES,
    };
    // The headline is wider than the lists.
    let or = |list: u32, headline: u32| {
        if face == Face::Headline {
            headline
        } else {
            list
        }
    };
    let ascii = |byte: u8| u32::from(table[usize::from(byte - b' ')]);
    match ch {
        ' '..='~' => ascii(ch as u8),
        '\u{a0}' | '\u{202f}' => ascii(b' '),
        'è'..='ë' if face == Face::Headline => 587,
        '\u{c0}'..='\u{ff}' => ascii(LATIN1_LIKE[ch as usize - 0xc0]),
        '·' => or(201, 215),
        '–' => or(483, 529),
        '—' => or(655, 698),
        ELLIPSIS => or(624, 668),
        '←' | '→' => or(702, 740),
        '↑' | '↓' => or(507, 536),
        '↻' => 603,
        // Other scripts come from another font: as wide as a CJK character, never short.
        _ => 1_000,
    }
}

/// The width `text` takes in `face` at `font_size` px, with one pixel more for the kerning
/// and the rounding: never short.
pub fn face_width(text: &str, font_size: f64, face: Face) -> f64 {
    let advances = text.chars().map(|ch| face_advance(ch, face));
    let spacing = face.spacing() * font_size * text.chars().count() as f64;
    advance_px(advances, font_size, WHOLE_PIXELS) + spacing + 1.0
}

/// The letters at the end of a name that always show: they tell two Pods of a workload
/// apart.
pub const NAME_TAIL: usize = 6;

/// `text` cut in its middle so that it fits in `width` px of `face`: as many letters as the
/// room takes, half of them from each end, never less than [`NAME_TAIL`] at its end. Text
/// that fits is returned as is, and so is one no longer than that end.
pub fn middle_fit(text: &str, width: f64, font_size: f64, face: Face) -> Cow<'_, str> {
    if face_width(text, font_size, face) <= width {
        return Cow::Borrowed(text);
    }
    let letters: Vec<char> = text.chars().collect();
    let tail_floor = NAME_TAIL;
    if letters.len() <= tail_floor {
        return Cow::Borrowed(text);
    }
    // Without the pixel more that a width has.
    let advance = |ch: char| face_width(ch.encode_utf8(&mut [0; 4]), font_size, face) - 1.0;
    let mut room = width - 1.0 - advance(ELLIPSIS);
    let (mut head, mut tail) = (0, 0);
    // The end first, then one letter from each side in turn.
    while head + tail < letters.len() {
        let from_end = tail < tail_floor || tail <= head;
        let ch = if from_end {
            letters[letters.len() - 1 - tail]
        } else {
            letters[head]
        };
        room -= advance(ch);
        if room < 0.0 && tail >= tail_floor {
            break;
        }
        if from_end {
            tail += 1;
        } else {
            head += 1;
        }
    }
    let mut out: String = letters[..head].iter().collect();
    out.push(ELLIPSIS);
    out.extend(&letters[letters.len() - tail..]);
    Cow::Owned(out)
}

/// How many lines `text` takes in a box of `width` mono characters, wrapped like the
/// webview wraps it with `overflow-wrap: anywhere`: runs of white space are one space,
/// lines break between words, and a word longer than the line breaks inside itself.
/// A break after a hyphen, which the webview may also take, is not counted: the
/// estimate is never short. Empty text takes no line.
pub fn wrapped_line_count(text: &str, width: usize) -> usize {
    let width = width.max(1);
    let mut lines = 0;
    // Characters on the line being filled; 0 means no line started.
    let mut used = 0;
    for word in text.split_whitespace() {
        let length = word.chars().count();
        if used > 0 && used + 1 + length <= width {
            used += 1 + length;
            continue;
        }
        if used > 0 {
            lines += 1;
        }
        // The word starts a line, and fills whole lines while it is too long.
        lines += (length - 1) / width;
        used = (length - 1) % width + 1;
    }
    if used > 0 {
        lines += 1;
    }
    lines
}

/// Removes C0 and C1 control characters (newline and tab are kept, and the webview
/// collapses them into a space) and the bidi controls from text that comes from the
/// cluster, before it is displayed. It is the rule shared with the core
/// (`kd_api::text::display_safe`). Text without them is returned as is.
pub use kd_api::text::display_safe;

/// `command`, a `kubectl` one, on `context`: run without it, `kubectl` answers for its own.
pub fn with_context(command: String, context: Option<&str>) -> String {
    match context.and_then(kd_api::text::shell_word) {
        Some(context) => format!("{command} --context={context}"),
        None => command,
    }
}

/// The lowercase form used to match a search text.
pub fn search_form(text: &str) -> String {
    text.to_lowercase()
}

/// Whether `character` cannot be seen in a context name: what [`display_safe`] removes
/// (C0 and C1 controls, bidi controls), a Unicode default-ignorable code point (drawn as
/// nothing: zero-width spaces and joiners, the soft hyphen, variation selectors, tags,
/// Hangul fillers…), the blank braille pattern U+2800, or a character outside
/// Default_Ignorable that the webview still draws as nothing or as a bare blank (the
/// interlinear annotation controls U+FFF9 to U+FFFB, the object replacement character
/// U+FFFC, the Khitan filler U+16FE4).
///
/// Not the zero-width table of the log lines ([`crate::logs`]): that one measures
/// columns and keeps visible marks.
pub fn is_hidden_in_name(character: char) -> bool {
    kd_api::text::is_unsafe_for_display(character)
        || is_default_ignorable(character)
        || matches!(
            character,
            '\u{2800}' | '\u{FFF9}'..='\u{FFFC}' | '\u{16FE4}'
        )
}

/// The Default_Ignorable_Code_Point property of Unicode (`DerivedCoreProperties.txt`).
fn is_default_ignorable(character: char) -> bool {
    matches!(
        character,
        '\u{00AD}'
            | '\u{034F}'
            | '\u{061C}'
            | '\u{115F}'..='\u{1160}'
            | '\u{17B4}'..='\u{17B5}'
            | '\u{180B}'..='\u{180F}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{3164}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{FEFF}'
            | '\u{FFA0}'
            | '\u{FFF0}'..='\u{FFF8}'
            | '\u{1BCA0}'..='\u{1BCA3}'
            | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0000}'..='\u{E0FFF}'
    )
}

/// The form two context names that look the same share: hidden characters
/// ([`is_hidden_in_name`]) dropped, every run of white space one space, trimmed. The
/// case is kept (`PROD` and `prod` do not look the same). Unicode confusables (a
/// Cyrillic `а` for a Latin `a`) are not folded: that needs a confusables table.
pub fn look_alike_key(name: &str) -> String {
    let mut key = String::with_capacity(name.len());
    let mut space = false;
    for character in name.chars() {
        if is_hidden_in_name(character) {
            continue;
        }
        if character.is_whitespace() {
            space = true;
            continue;
        }
        if space && !key.is_empty() {
            key.push(' ');
        }
        space = false;
        key.push(character);
    }
    key
}

/// A part of a context name drawn for a look-alike ([`name_parts`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NamePart {
    /// Visible characters, drawn as they are.
    Text(String),
    /// A run of `count` times one hidden or white-space code point, drawn as a box with
    /// its code ([`NamePart::code_label`]).
    Hidden {
        /// The code point.
        code: u32,
        /// How many times it repeats.
        count: usize,
    },
}

impl NamePart {
    /// The text of the box of a hidden run: "U+202E", or "U+200B ×64" for a run (a
    /// notation, the same in every language). `None` for visible text.
    pub fn code_label(&self) -> Option<String> {
        match self {
            NamePart::Text(_) => None,
            NamePart::Hidden { code, count: 1 } => Some(format!("U+{code:04X}")),
            NamePart::Hidden { code, count } => Some(format!("U+{code:04X} ×{count}")),
        }
    }
}

/// Whether `character` is drawn as a box in the name of a look-alike: hidden, or white
/// space (spaces collapse, so two names may differ by them alone).
fn is_boxed_in_name(character: char) -> bool {
    is_hidden_in_name(character) || character.is_whitespace()
}

/// The parts of the name of a look-alike: its visible runs as text, and each run of
/// one hidden or white-space code point (U+0020 included) as one [`NamePart::Hidden`].
/// Two different names never give the same parts.
pub fn name_parts(name: &str) -> Vec<NamePart> {
    let mut parts: Vec<NamePart> = Vec::new();
    for character in name.chars() {
        if is_boxed_in_name(character) {
            let code = u32::from(character);
            match parts.last_mut() {
                Some(NamePart::Hidden { code: last, count }) if *last == code => *count += 1,
                _ => parts.push(NamePart::Hidden { code, count: 1 }),
            }
        } else {
            match parts.last_mut() {
                Some(NamePart::Text(text)) => text.push(character),
                _ => parts.push(NamePart::Text(character.to_string())),
            }
        }
    }
    parts
}

/// The name of a look-alike as visible text only, for a tooltip or a sentence: `\` as
/// `\\`, each hidden or white-space character as `\u{202e}`.
pub fn escaped_name(name: &str) -> String {
    let mut escaped = String::with_capacity(name.len());
    for character in name.chars() {
        if character == '\\' {
            escaped.push_str("\\\\");
        } else if is_boxed_in_name(character) {
            escaped.push_str(&format!("\\u{{{:x}}}", u32::from(character)));
        } else {
            escaped.push(character);
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_text_is_kept() {
        assert_eq!(middle_truncate("redis-0", 20), "redis-0");
    }

    #[test]
    fn long_text_loses_its_middle() {
        let name = "ingest-worker-eu-west-1-shard-07-5d8f7c9b6-q2w9x";
        let short = middle_truncate(name, 24);
        assert_eq!(short.chars().count(), 24);
        assert!(short.starts_with("ingest-work"));
        assert!(short.ends_with("c9b6-q2w9x"));
        assert!(short.contains(ELLIPSIS));
        assert_eq!(middle_truncate(name, 1), "…");
    }

    #[test]
    fn mono_width_is_measured_in_whole_characters() {
        assert_eq!(mono_chars_in(72.0, 12.0), 10);
        assert_eq!(mono_chars_in(0.0, 12.0), 0);
        assert_eq!(mono_chars_in(f64::NAN, 12.0), 0);
    }

    /// How much longer than on macOS an estimate may be, for the UI font and for a list: more
    /// where a letter advances by whole pixels.
    const LONG_BY: (f64, f64) = if cfg!(target_os = "linux") {
        (8.0, 8.0)
    } else {
        (6.0, 3.0)
    };

    /// The widths the webview measures (SF Pro Text): the estimate is never short and
    /// at most a few pixels long.
    #[test]
    fn ui_text_is_measured_with_the_advances_of_the_font() {
        for (text, size, weight, measured) in [
            ("Neustarts", 12.0, Weight::Medium, 56.72),
            ("Namespace", 12.0, Weight::Medium, 67.94),
            ("Health Status", 12.0, Weight::Medium, 78.41),
            ("Letzter Erfolg", 12.0, Weight::Medium, 78.77),
            ("recommendation", 13.0, Weight::Regular, 102.07),
            ("letsencrypt-prod", 13.0, Weight::Regular, 102.15),
            ("CrashLoopBackOff", 12.0, Weight::Regular, 106.83),
            ("CreateContainerConfigError", 12.0, Weight::Regular, 157.83),
        ] {
            let estimate = ui_text_width(text, size, weight);
            assert!(
                estimate >= measured && estimate <= measured + LONG_BY.0,
                "{text}: {estimate} for {measured}"
            );
        }
        assert_eq!(ui_text_width("", 12.0, Weight::Regular), 1.0);
        assert_eq!(
            ui_text_width("Größe", 12.0, Weight::Medium),
            ui_text_width("GroGe", 12.0, Weight::Medium),
            "Latin-1 letters advance like their ASCII stand-in"
        );
        assert_eq!(mono_text_width(10, 12.0), 72.0);
    }

    /// The widths the webview measures in Mona Sans: the estimate is never short, and long
    /// by little.
    #[test]
    fn the_letters_of_a_list_are_measured_with_the_advances_of_the_font() {
        for (text, face, measured) in [
            ("CreateContainerConfigError", Face::Condensed, 116.6),
            ("CrashLoopBackOff", Face::Strong, 96.4),
            ("checkout-api-7f9c4d-x2k8q", Face::Strong, 145.7),
            ("ip-10-0-15-120", Face::Cell, 81.6),
            ("Redémarrages", Face::Cell, 73.9),
            ("214 Mi", Face::Cell, 35.3),
        ] {
            let estimate = face_width(text, 12.5, face);
            assert!(
                estimate >= measured && estimate <= measured + LONG_BY.1,
                "{text}: {estimate} for {measured}"
            );
        }
    }

    /// Three names and a status as WebKitGTK drew them in a window.
    #[test]
    fn letters_that_advance_by_whole_pixels_are_counted_as_wide_as_they_are_drawn() {
        for (text, drawn) in [
            ("kd-win-understa…b9f8b4ddd-9qxdr", 192.0),
            ("kd-win-understa…-c59d4d46f-2jwdd", 193.0),
            ("kd-win-understand/shop-66c9544889-jg7fn", 237.0),
            ("CrashLoopBackOff", 99.0),
        ] {
            let advances = || text.chars().map(|ch| face_advance(ch, Face::Strong));
            let whole = advance_px(advances(), 12.5, true);
            assert!(
                whole >= drawn && whole <= drawn * 1.04,
                "{text}: {whole} for {drawn}"
            );
            // Elsewhere a letter advances by a fraction of a pixel, and takes less.
            assert!(advance_px(advances(), 12.5, false) < drawn, "{text}");
        }
    }

    #[test]
    fn a_name_is_cut_in_its_middle_to_fill_its_room() {
        let name = "ingest-worker-eu-west-1-shard-07-5d8f7c9b6-q2w9x";
        let cut = |width: f64| middle_fit(name, width, 12.5, Face::Strong).into_owned();
        assert_eq!(cut(400.0), name);
        for width in [90.0, 140.0, 200.0, 260.0] {
            let short = cut(width);
            let wide = face_width(&short, 12.5, Face::Strong);
            assert!(
                wide <= width && wide > width - 11.0,
                "{short}: {wide} in {width}"
            );
            assert!(short.starts_with("in") && short.ends_with("-q2w9x"));
        }
        // Narrower than its end: the end is still there, whole.
        assert_eq!(cut(10.0), "…-q2w9x");
        assert_eq!(middle_fit("redis-0", 10.0, 12.5, Face::Strong), "…edis-0");
        // No longer than its end: it would only get longer.
        for name in ["", "db", "api-0"] {
            assert_eq!(middle_fit(name, 0.0, 12.5, Face::Strong), name);
        }
    }

    #[test]
    fn wrapping_breaks_between_words_and_inside_long_ones() {
        assert_eq!(wrapped_line_count("", 10), 0);
        assert_eq!(wrapped_line_count("   ", 10), 0);
        assert_eq!(wrapped_line_count("abc def", 10), 1);
        assert_eq!(wrapped_line_count("abcde fghij", 10), 2);
        assert_eq!(
            wrapped_line_count("abcde\n\tfghi", 10),
            1,
            "white space is one space"
        );
        assert_eq!(wrapped_line_count(&"x".repeat(10), 10), 1);
        assert_eq!(
            wrapped_line_count(&"x".repeat(25), 10),
            3,
            "a token breaks inside"
        );
        assert_eq!(wrapped_line_count(&format!("ab {}", "x".repeat(25)), 10), 4);
        assert_eq!(wrapped_line_count(&format!("{} ab", "x".repeat(25)), 10), 3);
    }

    #[test]
    fn hidden_characters_and_spacing_do_not_change_the_look_alike_key() {
        for hidden in [
            '\u{202e}',
            '\u{200b}',
            '\u{feff}',
            '\u{ad}',
            '\u{2060}',
            '\u{180e}',
            '\u{e0041}',
            '\u{2800}',
            '\u{7}',
            '\u{fff9}',
            '\u{fffa}',
            '\u{fffb}',
            '\u{fffc}',
            '\u{16fe4}',
        ] {
            for name in [
                format!("prod-eu-west{hidden}"),
                format!("{hidden}prod-eu-west"),
                format!("prod-{hidden}eu-west"),
            ] {
                assert_eq!(look_alike_key(&name), "prod-eu-west", "{name:?}");
            }
        }
        let spaced = [
            "prod eu",
            "prod\teu",
            "prod  eu",
            "prod\u{a0}eu",
            " prod eu ",
        ];
        for name in spaced {
            assert_eq!(look_alike_key(name), "prod eu", "{name:?}");
        }
        assert_eq!(look_alike_key("prodeu"), "prodeu");
        assert_ne!(look_alike_key("PROD-eu"), look_alike_key("prod-eu"));
        assert_eq!(look_alike_key("prod\u{200b} eu"), "prod eu");
    }

    #[test]
    fn the_name_of_a_look_alike_shows_its_hidden_characters_by_their_code() {
        use NamePart::{Hidden, Text};
        let text = |text: &str| Text(text.to_string());
        assert_eq!(
            name_parts("prod-eu-west\u{202e}"),
            vec![
                text("prod-eu-west"),
                Hidden {
                    code: 0x202e,
                    count: 1
                }
            ]
        );
        let run = format!("a{}b", "\u{200b}".repeat(64));
        assert_eq!(
            name_parts(&run),
            vec![
                text("a"),
                Hidden {
                    code: 0x200b,
                    count: 64
                },
                text("b")
            ]
        );
        assert_eq!(
            name_parts("prod  eu\u{a0}x"),
            vec![
                text("prod"),
                Hidden {
                    code: 0x20,
                    count: 2
                },
                text("eu"),
                Hidden {
                    code: 0xa0,
                    count: 1
                },
                text("x")
            ]
        );
        assert_eq!(
            name_parts("\u{202e}\u{2066}"),
            vec![
                Hidden {
                    code: 0x202e,
                    count: 1
                },
                Hidden {
                    code: 0x2066,
                    count: 1
                }
            ]
        );
        assert_eq!(
            Hidden {
                code: 0x202e,
                count: 1
            }
            .code_label()
            .as_deref(),
            Some("U+202E")
        );
        assert_eq!(
            Hidden {
                code: 0x200b,
                count: 64
            }
            .code_label()
            .as_deref(),
            Some("U+200B ×64")
        );
        assert_eq!(
            Hidden {
                code: 0x20,
                count: 1
            }
            .code_label()
            .as_deref(),
            Some("U+0020")
        );
        assert_eq!(text("U+202E").code_label(), None);
        // Injective on names that share a key.
        let names = [
            "prod eu",
            "prod\teu",
            "prod  eu",
            "prod\u{a0}eu",
            "prod-eu-west",
            "prod-eu-west\u{202e}",
            "prod-eu-west\u{202e}\u{202e}",
            "prod-eu-\u{200b}west",
            "prod-eu-west\u{200b}",
            "prod-eu-westU+202E",
        ];
        for (index, a) in names.iter().enumerate() {
            for b in &names[index + 1..] {
                assert_ne!(name_parts(a), name_parts(b), "{a:?} {b:?}");
            }
        }
    }

    #[test]
    fn the_escaped_name_holds_only_visible_characters() {
        assert_eq!(
            escaped_name("prod-eu-west\u{202e}"),
            "prod-eu-west\\u{202e}"
        );
        assert_eq!(escaped_name("a b\\c"), "a\\u{20}b\\\\c");
        // The ASCII text `\u{202e}` and the real U+202E read differently.
        assert_ne!(escaped_name("prod\\u{202e}"), escaped_name("prod\u{202e}"));
        let hostile = format!(
            "x\u{7}\u{1b}\u{9b}\u{feff}\u{e0041}{}",
            "\u{200b}".repeat(64)
        );
        let escaped = escaped_name(&hostile);
        assert!(
            !escaped
                .chars()
                .any(|c| is_hidden_in_name(c) || c.is_whitespace()),
            "{escaped}"
        );
    }

    #[test]
    fn controls_and_bidi_overrides_are_removed() {
        assert_eq!(display_safe("api\u{202E}gnp.exe\u{0007}"), "apignp.exe");
        assert_eq!(display_safe("a\u{200F}b\u{061C}c"), "abc");
        assert!(matches!(display_safe("plain"), Cow::Borrowed(_)));
    }
}
