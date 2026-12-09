//! The display sanitizer for cluster text.
//!
//! One rule for the core and for the UI: no text from the cluster may move the cursor,
//! clear a terminal or reorder a line with bidi controls. The core cleans raw messages
//! when they enter it; the UI runs [`display_safe`] again on every cluster string it
//! draws (names, reasons, labels, catalog sentences with cluster params).

use std::borrow::Cow;

/// Removes C0 and C1 control characters (except newline and tab) and bidi controls
/// (embeddings, overrides, isolates and marks) from `text`.
///
/// Returns the input unchanged, without copying it, when there is nothing to remove:
/// [`Cow::Borrowed`] holds the original text, [`Cow::Owned`] a cleaned copy.
pub fn display_safe(text: &str) -> Cow<'_, str> {
    if !text.chars().any(is_unsafe_for_display) {
        return Cow::Borrowed(text);
    }
    let cleaned: String = text
        .chars()
        .filter(|character| !is_unsafe_for_display(*character))
        .collect();
    Cow::Owned(cleaned)
}

/// Whether `character` is removed by [`display_safe`].
pub fn is_unsafe_for_display(character: char) -> bool {
    // `char::is_control` covers C0 (U+0000 to U+001F), DEL (U+007F) and C1
    // (U+0080 to U+009F).
    let is_control = character.is_control() && character != '\n' && character != '\t';
    is_control || is_bidi_control(character)
}

/// Cleans one log line for display: removes every terminal escape sequence (CSI
/// sequences such as SGR colours and cursor moves, OSC titles and links, DCS, SOS, PM
/// and APC strings, two-character escapes), then what [`display_safe`] removes (C0 and
/// C1 controls except tab, bidi controls).
///
/// SGR colours are removed too: the UI shows log text as plain text and never interprets
/// ANSI (SGR at most could be allowed; v0.1 keeps none). An escape string that never ends
/// removes the rest of the line.
pub fn log_safe(text: &str) -> Cow<'_, str> {
    let needs_cleaning = text
        .chars()
        .any(|character| character == '\u{1b}' || is_unsafe_for_display(character));
    if !needs_cleaning {
        return Cow::Borrowed(text);
    }
    let mut cleaned = String::with_capacity(text.len());
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\u{1b}' => skip_escape(&mut characters),
            // C1 forms of CSI, and of the strings ended by ST: DCS, SOS, OSC, PM, APC.
            '\u{9b}' => skip_control_sequence(&mut characters),
            '\u{90}' | '\u{98}' | '\u{9d}' | '\u{9e}' | '\u{9f}' => {
                skip_string(&mut characters);
            }
            '\n' => {}
            other if is_unsafe_for_display(other) => {}
            other => cleaned.push(other),
        }
    }
    Cow::Owned(cleaned)
}

type Characters<'a> = std::iter::Peekable<std::str::Chars<'a>>;

/// Skips what follows an ESC: a CSI sequence (`ESC [`), a string (`ESC ]`, `ESC P`,
/// `ESC X`, `ESC ^`, `ESC _`), or an escape with intermediate bytes and a final byte.
fn skip_escape(characters: &mut Characters<'_>) {
    match characters.peek().copied() {
        Some('[') => {
            characters.next();
            skip_control_sequence(characters);
        }
        Some(']' | 'P' | 'X' | '^' | '_') => {
            characters.next();
            skip_string(characters);
        }
        Some(_) => {
            // Intermediate bytes (0x20 to 0x2F), then one final byte.
            while characters
                .peek()
                .is_some_and(|next| ('\u{20}'..='\u{2f}').contains(next))
            {
                characters.next();
            }
            characters.next();
        }
        None => {}
    }
}

/// Skips the rest of a CSI sequence: parameter bytes (0x30 to 0x3F), intermediate bytes
/// (0x20 to 0x2F), then the final byte (0x40 to 0x7E) when there is one.
fn skip_control_sequence(characters: &mut Characters<'_>) {
    while characters
        .peek()
        .is_some_and(|next| ('\u{30}'..='\u{3f}').contains(next))
    {
        characters.next();
    }
    while characters
        .peek()
        .is_some_and(|next| ('\u{20}'..='\u{2f}').contains(next))
    {
        characters.next();
    }
    if characters
        .peek()
        .is_some_and(|next| ('\u{40}'..='\u{7e}').contains(next))
    {
        characters.next();
    }
}

/// Skips an OSC, DCS, SOS, PM or APC string up to its end: BEL, `ESC \\` or the C1 ST.
fn skip_string(characters: &mut Characters<'_>) {
    while let Some(character) = characters.next() {
        match character {
            '\u{7}' | '\u{9c}' => return,
            '\u{1b}' => {
                if characters.peek() == Some(&'\\') {
                    characters.next();
                }
                return;
            }
            _ => {}
        }
    }
}

/// Bidi embeddings and overrides (U+202A to U+202E), isolates (U+2066 to U+2069), and
/// the left-to-right, right-to-left and Arabic letter marks.
fn is_bidi_control(character: char) -> bool {
    matches!(
        character,
        '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}' | '\u{061C}'
    )
}

/// `value` as one POSIX shell word, for a command line the user copies (never run by
/// the app): as is when it only has safe characters (ASCII letters and digits and
/// `-_.:/@,+=%`), else in single quotes. `None` for an empty value or a control
/// character: a copied command never holds a line break or an escape.
///
/// The one quoting of every copied command line (`kubectl auth can-i` of a refused
/// read, "Check the permission" of the Issues screen).
pub fn shell_word(value: &str) -> Option<String> {
    if value.is_empty() || value.chars().any(char::is_control) {
        return None;
    }
    let safe = value
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "-_.:/@,+=%".contains(c));
    if safe {
        Some(value.to_string())
    } else {
        Some(format!("'{}'", value.replace('\'', r"'\''")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_words_are_quoted() {
        assert_eq!(shell_word("payments").as_deref(), Some("payments"));
        assert_eq!(
            shell_word("arn:aws:eks:eu-west-1:1:cluster/prod").as_deref(),
            Some("arn:aws:eks:eu-west-1:1:cluster/prod")
        );
        assert_eq!(shell_word("my ctx").as_deref(), Some("'my ctx'"));
        assert_eq!(shell_word("it's").as_deref(), Some(r"'it'\''s'"));
        assert_eq!(shell_word("$(id)").as_deref(), Some("'$(id)'"));
        assert_eq!(shell_word("a\nb"), None);
        assert_eq!(shell_word(""), None);
    }

    #[test]
    fn clean_text_is_borrowed() {
        let text = "secret \"db\" not found\n\tretrying";
        assert!(matches!(display_safe(text), Cow::Borrowed(_)));
    }

    #[test]
    fn strips_c0_and_c1_controls() {
        let text = "a\u{1b}[2Jb\u{7}c\rd\u{7f}e\u{9b}f\u{85}g";
        assert_eq!(display_safe(text), "a[2Jbcdefg");
    }

    #[test]
    fn strips_bidi_controls() {
        let text = "\u{202E}gpj.exe\u{202C} \u{2066}x\u{2069} \u{200E}y\u{200F}\u{61C}";
        assert_eq!(display_safe(text), "gpj.exe x y");
    }

    #[test]
    fn keeps_other_unicode() {
        let text = "échec · 失败 · ошибка 🙂";
        assert_eq!(display_safe(text), text);
    }

    #[test]
    fn log_lines_lose_every_escape_sequence() {
        let colored = "\u{1b}[1;31mERROR\u{1b}[0m db down";
        assert_eq!(log_safe(colored), "ERROR db down");
        let moves = "a\u{1b}[2J\u{1b}[Hb\u{1b}7c\u{1b}(Bd";
        assert_eq!(log_safe(moves), "abcd");
        let title = "\u{1b}]0;pwned\u{7}ok \u{1b}]8;;https://x\u{1b}\\link\u{1b}]8;;\u{1b}\\";
        assert_eq!(log_safe(title), "ok link");
        let c1 = "x\u{9b}31my\u{9d}title\u{9c}z";
        assert_eq!(log_safe(c1), "xyz");
        let bidi = "\u{202e}txt.exe\tok\r";
        assert_eq!(log_safe(bidi), "txt.exe\tok");
        assert!(matches!(log_safe("plain line"), Cow::Borrowed(_)));
    }
}
