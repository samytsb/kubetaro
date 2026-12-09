//! Raw messages copied from the cluster (kubelet messages, condition messages, Event
//! messages), sanitized before they enter any core type.

use serde::{Deserialize, Serialize};

/// Longest raw message kept, in bytes. Longer messages are cut on a character boundary.
pub const MAX_MESSAGE_BYTES: usize = 2048;

/// What replaces a redacted token.
pub const REDACTED: &str = "[redacted]";

/// A sanitized raw message.
///
/// Built only through [`RawMessage::sanitized`] (serde goes through it too), which:
/// - removes C0 and C1 control characters (except newline and tab) and bidi overrides;
/// - redacts token-like words (JWT `eyJ…`, Google `ya29.…`, AWS `AKIA…`/`ASIA…`, the word
///   after `Bearer`) and PEM blocks;
/// - cuts the message to [`MAX_MESSAGE_BYTES`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub struct RawMessage(Box<str>);

impl RawMessage {
    /// Sanitizes `text` and keeps the result.
    pub fn sanitized(text: &str) -> Self {
        let without_pem = redact_pem_blocks(text);
        let without_tokens = redact_tokens(&without_pem);
        let without_controls = remove_control_characters(&without_tokens);
        let cut = cut_to_boundary(&without_controls, MAX_MESSAGE_BYTES);
        RawMessage(cut.into())
    }

    /// The sanitized text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<String> for RawMessage {
    fn from(text: String) -> Self {
        RawMessage::sanitized(&text)
    }
}

impl From<RawMessage> for String {
    fn from(message: RawMessage) -> Self {
        message.0.into()
    }
}

fn is_removed_character(character: char) -> bool {
    let is_control = character.is_control() && character != '\n' && character != '\t';
    let is_bidi = matches!(
        character,
        '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}' | '\u{061C}'
    );
    is_control || is_bidi
}

fn remove_control_characters(text: &str) -> String {
    text.chars()
        .filter(|character| !is_removed_character(*character))
        .collect()
}

fn looks_like_token(word: &str) -> bool {
    let trimmed = word.trim_matches(|character: char| {
        matches!(character, '"' | '\'' | ',' | ';' | '(' | ')' | '[' | ']')
    });
    let long_jwt = trimmed.starts_with("eyJ") && trimmed.len() > 20;
    let google = trimmed.starts_with("ya29.");
    let aws = (trimmed.starts_with("AKIA") || trimmed.starts_with("ASIA")) && trimmed.len() >= 16;
    long_jwt || google || aws
}

fn redact_tokens(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut previous_was_bearer = false;
    for piece in text.split_inclusive(char::is_whitespace) {
        let word = piece.trim_end_matches(char::is_whitespace);
        let separator = &piece[word.len()..];
        if !word.is_empty() && (previous_was_bearer || looks_like_token(word)) {
            output.push_str(REDACTED);
        } else {
            output.push_str(word);
        }
        output.push_str(separator);
        if !word.is_empty() {
            previous_was_bearer = word.eq_ignore_ascii_case("bearer");
        }
    }
    output
}

fn redact_pem_blocks(text: &str) -> String {
    const BEGIN: &str = "-----BEGIN";
    const END: &str = "-----END";
    let mut output = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(BEGIN) {
        output.push_str(&rest[..start]);
        output.push_str(REDACTED);
        let after_begin = &rest[start + BEGIN.len()..];
        rest = match after_begin.find(END) {
            Some(end) => skip_end_marker(&after_begin[end + END.len()..]),
            None => "",
        };
    }
    output.push_str(rest);
    output
}

/// Skips the label and the closing dashes of a PEM `-----END <label>-----` marker.
fn skip_end_marker(text: &str) -> &str {
    match text.find("-----") {
        Some(position) => &text[position + 5..],
        None => "",
    }
}

fn cut_to_boundary(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_controls_and_bidi_but_keeps_newlines() {
        let message = RawMessage::sanitized("a\u{1b}[31mb\u{202E}c\nd");
        assert_eq!(message.as_str(), "a[31mbc\nd");
    }

    #[test]
    fn redacts_tokens() {
        let message = RawMessage::sanitized("auth Bearer abc.def failed for AKIAABCDEFGHIJKLMNOP"); // gitleaks:allow (fake test value)
        assert_eq!(
            message.as_str(),
            "auth Bearer [redacted] failed for [redacted]"
        );
    }

    #[test]
    fn redacts_pem_blocks() {
        let message = RawMessage::sanitized(
            "key -----BEGIN PRIVATE KEY-----\nMIIB\n-----END PRIVATE KEY----- rejected", // gitleaks:allow (fake test value)
        );
        assert_eq!(message.as_str(), "key [redacted] rejected");
    }

    #[test]
    fn serde_goes_through_the_sanitizer() {
        let message: RawMessage = serde_json::from_str("\"x\\u0007y\"").unwrap();
        assert_eq!(message.as_str(), "xy");
    }

    #[test]
    fn cuts_long_messages_on_a_char_boundary() {
        let long = "é".repeat(MAX_MESSAGE_BYTES);
        let message = RawMessage::sanitized(&long);
        assert!(message.as_str().len() <= MAX_MESSAGE_BYTES);
    }
}
