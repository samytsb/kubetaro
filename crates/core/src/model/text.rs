//! Raw messages copied from the cluster (kubelet messages, condition messages, Event
//! messages), sanitized before they enter any core type.

use serde::{Deserialize, Serialize};

use crate::auth::sanitize::{has_secret_prefix, is_aws_key_id};

/// Longest raw message kept, in bytes. Longer messages are cut on a character boundary.
pub const MAX_MESSAGE_BYTES: usize = 2048;

/// What replaces a redacted token.
pub const REDACTED: &str = "[redacted]";

/// A sanitized raw message.
///
/// Built only through [`RawMessage::sanitized`] (serde goes through it too), which:
/// - removes C0 and C1 control characters (except newline and tab) and bidi overrides;
/// - redacts token-like words (JWT `eyJ…`, the vendor tokens of [`crate::auth`] such as
///   `ya29.…` or `hvs.…`, AWS key ids, the word after `Bearer`), alone or beside a label, a
///   quote or a bracket (`token=eyJ…`), and PEM blocks. The value of a label alone
///   (`secret: api-token`) stays: it is most often the name of an object;
/// - cuts the message to [`MAX_MESSAGE_BYTES`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub struct RawMessage(Box<str>);

impl RawMessage {
    /// Sanitizes `text` and keeps the result.
    pub fn sanitized(text: &str) -> Self {
        // First, so that none hides the start of a token; those that end a word (`\r`) go
        // once the words are read.
        let words_kept = remove_characters(text, |character| {
            is_removed_character(character) && !character.is_whitespace()
        });
        let without_pem = redact_pem_blocks(&words_kept);
        let without_tokens = redact_tokens(&without_pem);
        let without_controls = remove_characters(&without_tokens, is_removed_character);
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

fn remove_characters(text: &str, removed: impl Fn(char) -> bool) -> String {
    text.chars()
        .filter(|character| !removed(*character))
        .collect()
}

fn is_quote(character: char) -> bool {
    matches!(character, '"' | '\'' | '`')
}

/// What may stand right before a token.
fn is_separator(character: char) -> bool {
    character.is_whitespace()
        || is_quote(character)
        || matches!(
            character,
            '=' | ':' | ',' | ';' | '{' | '}' | '[' | ']' | '(' | ')' | '<' | '>'
        )
}

/// What may stand between `Bearer` and its token.
fn follows_bearer(character: char) -> bool {
    character.is_whitespace() || is_quote(character) || matches!(character, '=' | ':')
}

/// The start of `text` that is hidden when a token starts there: up to a space or a quote,
/// without the punctuation at its end. A `:` or a `=` does not end it (`AKIA…:<key>`, the
/// padding of base64), and a `]` is part of it, so that [`REDACTED`] stays as it is.
fn token_at_start(text: &str) -> &str {
    let end = text
        .find(|character: char| character.is_whitespace() || is_quote(character))
        .unwrap_or(text.len());
    text[..end].trim_end_matches([',', ';', ':', '.', ')', '}', '>'])
}

fn looks_like_token(word: &str) -> bool {
    let capitals = word
        .find(|character: char| !(character.is_ascii_uppercase() || character.is_ascii_digit()))
        .unwrap_or(word.len());
    let long_jwt = word.starts_with("eyJ") && word.len() > 20;
    long_jwt || has_secret_prefix(word) || is_aws_key_id(&word[..capitals])
}

fn redact_tokens(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut rest = text;
    let mut after_bearer = false;
    while !rest.is_empty() {
        let is_between = if after_bearer {
            follows_bearer
        } else {
            is_separator
        };
        let start = rest
            .find(|character| !is_between(character))
            .unwrap_or(rest.len());
        output.push_str(&rest[..start]);
        rest = &rest[start..];
        let token = token_at_start(rest);
        let word = if !token.is_empty() && (after_bearer || looks_like_token(token)) {
            output.push_str(REDACTED);
            token
        } else {
            let word = &rest[..rest.find(is_separator).unwrap_or(rest.len())];
            output.push_str(word);
            word
        };
        rest = &rest[word.len()..];
        after_bearer = word.eq_ignore_ascii_case("bearer")
            && rest.starts_with(|next: char| follows_bearer(next) && !is_quote(next));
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
    fn redacts_tokens_beside_a_label_or_a_quote() {
        let jwt = "eyJhbGciOiJub25lIn0.kd-witness.sig"; // gitleaks:allow (fake test value)
        for (text, expected) in [
            ("sent \"Bearer kd-witness\"", "sent \"Bearer [redacted]\""),
            (
                "Authorization:Bearer kd-witness failed",
                "Authorization:Bearer [redacted] failed",
            ),
            (
                "'authorization': 'Bearer kd-witness', code 401",
                "'authorization': 'Bearer [redacted]', code 401",
            ),
            ("Bearer: \"kd-witness\"", "Bearer: \"[redacted]\""),
            // The secret half of a token goes with it.
            ("Bearer token-x:kd-witness", "Bearer [redacted]"),
            (&format!("token={jwt} expired"), "token=[redacted] expired"),
            (
                &format!("{{\"token\":\"{jwt}\",\"code\":401}}"),
                "{\"token\":\"[redacted]\",\"code\":401}",
            ),
            (&format!("refused ({jwt})."), "refused ([redacted])."),
            (&format!("sent \u{200E}{jwt}"), "sent [redacted]"),
            (&format!("sent \u{1b}{jwt}"), "sent [redacted]"),
            ("Bearer\rkd-witness", "Bearer[redacted]"),
            (
                "keys AKIAABCDEFGHIJKLMNOP:kd-witness", // gitleaks:allow (fake test value)
                "keys [redacted]",
            ),
            // The padding of base64 ends no token.
            ("eyJhbGciOiJub25lIn0=.kd-witness==.sig", "[redacted]"), // gitleaks:allow
        ] {
            let message = RawMessage::sanitized(text);
            assert_eq!(message.as_str(), expected, "{text:?}");
            // The store reads it through the sanitizer again.
            assert_eq!(RawMessage::sanitized(expected), message, "{text:?}");
        }
    }

    #[test]
    fn redacts_the_tokens_of_the_vendors() {
        for token in [
            "hvs.kd-witness",
            "ghp_kd-witness",
            "glpat-kd-witness",
            "xoxb-kd-witness",
        ] {
            let message = RawMessage::sanitized(&format!("vault answered: token={token}, denied"));
            assert_eq!(
                message.as_str(),
                "vault answered: token=[redacted], denied",
                "{token}"
            );
        }
    }

    /// What says which object is wrong stays as it is.
    #[test]
    fn keeps_the_names_of_objects() {
        for text in [
            "secret: api-token not found",
            "secrets \"bearer\" not found",
            "couldn't find key password in Secret payments/db",
            "MountVolume.SetUp failed for volume \"token\" : secret \"db-password\" not found",
            "Back-off pulling image \"registry.test/api@sha256:0123456789abcdef0123456789abcdef\"",
            "{\"reason\":\"Forbidden\",\"key\":\"payments/db\"}",
        ] {
            assert_eq!(RawMessage::sanitized(text).as_str(), text);
        }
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
