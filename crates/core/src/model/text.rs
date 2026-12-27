//! Raw messages copied from the cluster (kubelet messages, condition messages, Event
//! messages), sanitized before they enter any core type.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use crate::auth::sanitize::{has_secret_prefix, is_aws_key_id};

/// Longest raw message kept, in bytes. Longer messages are cut on a character boundary.
pub const MAX_MESSAGE_BYTES: usize = 2048;

/// What replaces a redacted token.
pub const REDACTED: &str = "[redacted]";

/// A sanitized raw message.
///
/// Built only through [`RawMessage::sanitized`] (serde goes through it too), which:
/// - removes the colors of a terminal, the C0 and C1 control characters (except newline and
///   tab) and the bidi overrides;
/// - takes the user name, the password and the query out of the addresses (`https://…`);
/// - redacts token-like words (JWT `eyJ…`, the vendor tokens of [`crate::auth`] such as
///   `ya29.…` or `hvs.…`, AWS key ids, the word after `Bearer`), alone, beside a label, a
///   quote or a bracket (`token=eyJ…`) or in a URL, and PEM blocks. The value of a label alone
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
        let words_kept = remove_characters(&remove_colors(text), |character| {
            is_removed_character(character) && !character.is_whitespace()
        });
        let without_pem = redact_pem_blocks(&with_plain_addresses(&words_kept));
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

/// A message of a controller as the app shows it ([`RawMessage`]).
pub(crate) fn clean_message(text: &str) -> String {
    RawMessage::sanitized(text).into()
}

/// An address that somebody wrote in an object, as a message shows one ([`clean_message`]): a
/// list, a detail and a sentence say the same. The whole text is the address here, so that no
/// character of a password ends it.
pub(crate) fn clean_address(address: &str) -> String {
    let Some((scheme, rest)) = address.split_once("://") else {
        return clean_message(address);
    };
    let host_end = rest.find('/').unwrap_or(rest.len());
    match host_start(&rest[..host_end]) {
        Some(from) => clean_message(&format!("{scheme}://{}", &rest[from..])),
        None => clean_message(&format!("{scheme}://…")),
    }
}

/// Where the host starts, after the account. `None` when a `?` stands before an `@`: it is of
/// the password or it starts the query, and neither side is safe to show.
fn host_start(authority: &str) -> Option<usize> {
    let Some(at) = authority.rfind('@') else {
        return Some(0);
    };
    (!authority[..at].contains('?')).then_some(at + 1)
}

/// The addresses without their user name, their password and their query. Most messages have no
/// address: they are not copied.
fn with_plain_addresses(text: &str) -> Cow<'_, str> {
    if !text.contains("://") {
        return Cow::Borrowed(text);
    }
    let mut safe = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let after = at + 3;
        safe.push_str(&rest[..after]);
        rest = &rest[after..];
        // A password may hold what ends an address in a sentence: `,`, `'` and `)`.
        let host_end = rest
            .find(|c: char| c.is_whitespace() || matches!(c, '/' | '"' | '`' | '>'))
            .unwrap_or(rest.len());
        let host = host_start(&rest[..host_end]);
        let from = host.or_else(|| rest[..host_end].rfind('@')).unwrap_or(0);
        rest = &rest[from..];
        let end = rest
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | ')' | '>' | ','))
            .unwrap_or(rest.len());
        match (host, rest[..end].split_once('?')) {
            (None, _) => safe.push('…'),
            (_, Some((address, _))) => {
                safe.push_str(address);
                safe.push_str("?…");
            }
            (_, None) => safe.push_str(&rest[..end]),
        }
        rest = &rest[end..];
    }
    safe.push_str(rest);
    Cow::Owned(safe)
}

fn is_removed_character(character: char) -> bool {
    let is_control = character.is_control() && character != '\n' && character != '\t';
    let is_bidi = matches!(
        character,
        '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}' | '\u{061C}'
    );
    is_control || is_bidi
}

/// Without the `ESC [ 1 ; 33 m` of a program that colors its words: what is left of one would
/// stick to the start of a token.
fn remove_colors(text: &str) -> String {
    let mut pieces = text.split("\u{1b}[");
    let mut output = pieces.next().unwrap_or_default().to_string();
    for piece in pieces {
        let numbers = |character: char| character.is_ascii_digit() || character == ';';
        if let Some(after) = piece.trim_start_matches(numbers).strip_prefix('m') {
            output.push_str(after);
        } else {
            output.push('[');
            output.push_str(piece);
        }
    }
    output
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

/// What is hidden at the start of `text` when a token starts there, up to a space and without
/// the punctuation at its end. A `:` or a `=` does not end it (the padding of base64), and a
/// `]` is part of it, so that [`REDACTED`] stays as it is.
fn token_at_start(text: &str, after_bearer: bool) -> Option<&str> {
    let word = &text[..text.find(is_separator).unwrap_or(text.len())];
    let capitals = word
        .find(|character: char| !(character.is_ascii_uppercase() || character.is_ascii_digit()))
        .unwrap_or(word.len());
    // The secret may come after a quote: `Bearer token="…"`, `"AKIA…","<its key>"`.
    let past_quotes = after_bearer || is_aws_key_id(&word[..capitals]);
    let is_jwt = word.starts_with("eyJ");
    if !(past_quotes || is_jwt || has_secret_prefix(word)) {
        return None;
    }
    let end = text
        .find(|character: char| character.is_whitespace() || (is_quote(character) && !past_quotes))
        .unwrap_or(text.len());
    let token = text[..end].trim_end_matches(|character: char| {
        is_quote(character) || matches!(character, ',' | ';' | ':' | '.' | ')' | '}' | '>')
    });
    // Three letters alone say little.
    let is_whole = past_quotes || !is_jwt || token.len() > 20;
    (is_whole && !token.is_empty()).then_some(token)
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
        let mut start = rest
            .find(|character| !is_between(character))
            .unwrap_or(rest.len());
        // `https://<token>@host`
        if !after_bearer && rest[start..].starts_with("//") {
            start += 2;
        }
        output.push_str(&rest[..start]);
        rest = &rest[start..];
        let word = if let Some(token) = token_at_start(rest, after_bearer) {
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
        assert_eq!(message.as_str(), "abc\nd", "the color goes whole");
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

    /// The secret can come after a quote: a key id does not end what is hidden.
    #[test]
    fn redacts_what_follows_a_token_in_quotes() {
        for (text, expected) in [
            (
                "Bearer token=\"kd-witness\", code 401",
                "Bearer [redacted]\", code 401",
            ),
            (
                "sent Bearer \\\"kd-witness\\\" twice",
                "sent Bearer [redacted]\" twice",
            ),
            (
                "keys ('AKIAABCDEFGHIJKLMNOP','kd-witness') refused", // gitleaks:allow (fake test value)
                "keys ('[redacted]') refused",
            ),
            (
                "{\"id\":\"AKIAABCDEFGHIJKLMNOP\",\"key\":\"kd-witness\"}", // gitleaks:allow (fake test value)
                "{\"id\":\"[redacted]\"}",
            ),
        ] {
            let message = RawMessage::sanitized(text);
            assert_eq!(message.as_str(), expected, "{text:?}");
            assert_eq!(RawMessage::sanitized(expected), message, "{text:?}");
        }
    }

    #[test]
    fn redacts_a_token_after_a_color_or_in_a_url() {
        let jwt = "eyJhbGciOiJub25lIn0.kd-witness.sig"; // gitleaks:allow (fake test value)
        for (text, expected) in [
            (
                format!("token \u{1b}[1;33m{jwt}\u{1b}[0m expired"),
                "token [redacted] expired",
            ),
            (
                "clone https://ghp_kdwitness@git.test/shop.git: 403".to_string(),
                "clone https://git.test/shop.git: 403",
            ),
        ] {
            let message = RawMessage::sanitized(&text);
            assert_eq!(message.as_str(), expected, "{text:?}");
        }
    }

    #[test]
    fn an_address_loses_its_account_and_its_query() {
        for (text, expected) in [
            (
                "dial amqp://shop:kd-witness@rabbit.shop:5672/vhost: refused",
                "dial amqp://rabbit.shop:5672/vhost: refused",
            ),
            (
                "Get \"http://reader:***@nowhere.test/api?key=kd-witness\": no such host",
                "Get \"http://nowhere.test/api?…\": no such host",
            ),
            (
                "https://kd-witness@one.test, https://two.test/@scope/x and three@four.test",
                "https://one.test, https://two.test/@scope/x and three@four.test",
            ),
            // What a password may hold without being escaped.
            (
                "clone https://bot:kd-,wit'ne)ss@one.test/x: 403",
                "clone https://one.test/x: 403",
            ),
            (
                "clone https://bot:kd?witness@one.test/x: 403",
                "clone https://… 403",
            ),
            // A control character hides no address.
            (
                "at http:\u{200E}//bot:kd-witness@one.test",
                "at http://one.test",
            ),
            (
                "clone git@git.test:shop/web.git: denied",
                "clone git@git.test:shop/web.git: denied",
            ),
        ] {
            let message = RawMessage::sanitized(text);
            assert_eq!(message.as_str(), expected, "{text:?}");
            // The store reads it through the sanitizer again.
            assert_eq!(RawMessage::sanitized(expected), message, "{text:?}");
        }
    }

    /// The whole message is read before it is cut: its length must not count twice.
    #[test]
    fn a_very_long_message_without_a_space_is_read_at_once() {
        let started = std::time::Instant::now();
        let message = RawMessage::sanitized(&"1,".repeat(50_000));
        assert_eq!(message.as_str().len(), MAX_MESSAGE_BYTES);
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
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
