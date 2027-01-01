//! Sanitizing exec plugin stderr before the UI shows it.
//!
//! Token-like words are replaced with [`REDACTED`]: JWTs, vendor tokens (Google `ya29.`,
//! Vault `hvs.`, GitHub `ghp_`, the EKS `k8s-aws-v1.` token…), the credential after
//! `Bearer`, `Basic` or `Authorization`, `key=value`, `key:value`, `key: value` and
//! quoted JSON pairs whose key looks secret, URL userinfo, AWS access key ids, PEM
//! blocks and long opaque strings. URLs and device codes stay readable, because the
//! user needs them to log in. Control characters, ANSI escapes and bidi overrides are
//! removed.

/// What replaces a redacted word.
pub(crate) const REDACTED: &str = "[REDACTED]";

/// What replaces a PEM block (or one of its marker lines).
pub(crate) const REDACTED_PEM: &str = "[REDACTED PEM BLOCK]";

/// Words shorter than this are never treated as opaque secrets (device codes are 8 to
/// 16 characters).
const OPAQUE_MIN_LEN: usize = 32;

/// How long opaque words are recognized.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum OpaqueRule {
    /// The whole word is examined: 32+ characters of `[A-Za-z0-9+/=_.-]` with letters and
    /// digits (plugin stderr).
    #[default]
    Words,
    /// The word is split on `-` and `.`, and hidden only when one segment alone is opaque,
    /// so that UIDs and long generated names stay readable (the assistant). Two more
    /// rules apply: an OpenAI-style key (`sk-…`, the LiteLLM keys) is hidden whatever
    /// its segments, and so is the value of a name ending in `_key` or `-key`
    /// (`LITELLM_KEY: …`) when it is 16 or more opaque characters.
    Segments,
}

/// Characters of an OpenAI-style key after `sk-` (a LiteLLM virtual key has 22), and of
/// the value of a `*_key` name, from which they are hidden.
const SHORT_OPAQUE_MIN_LEN: usize = 16;

/// Redacts token-like words of one plugin stderr line, keeping URLs and device codes
/// readable, and removes control characters.
pub fn sanitize_stderr_line(line: &str) -> String {
    let cleaned = strip_controls(line);
    if cleaned.contains("-----BEGIN") || cleaned.contains("-----END") {
        return REDACTED_PEM.to_string();
    }
    redact_words(
        &redact_quoted_pairs(&cleaned, OpaqueRule::Words),
        OpaqueRule::Words,
    )
}

/// One sanitized stderr line and what it shows for an interactive login.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ScannedLine {
    /// The sanitized text, `None` when the line is hidden (inside a PEM block).
    pub(crate) text: Option<String>,
    /// The first URL of the line.
    pub(super) url: Option<String>,
    /// A device code on the line.
    pub(super) device_code: Option<String>,
}

/// Sanitizes stderr line by line, with the state that spans lines: PEM blocks are
/// hidden whole, and a device code alone on a line is recognized when the previous
/// line asked to "enter the code" (the AWS SSO layout).
#[derive(Debug, Default)]
pub(crate) struct StderrScanner {
    in_pem: bool,
    previous_mentions_code: bool,
    rule: OpaqueRule,
}

/// One line after the PEM state: inside a block, or sanitized text.
enum Step {
    /// A PEM line: the marker on its first line, `None` on the others.
    Pem(Option<String>),
    /// The sanitized text.
    Text(String),
}

impl StderrScanner {
    /// A scanner that recognizes opaque words with `rule`.
    pub(crate) fn with_rule(rule: OpaqueRule) -> StderrScanner {
        StderrScanner {
            rule,
            ..StderrScanner::default()
        }
    }

    /// Sanitizes `line` (no URL or device code lookup): `None` when the line is hidden
    /// inside a PEM block.
    pub(crate) fn redact_line(&mut self, line: &str) -> Option<String> {
        match self.step(line) {
            Step::Pem(text) => text,
            Step::Text(text) => Some(text),
        }
    }

    /// Follows the PEM state and sanitizes the line outside a block.
    fn step(&mut self, line: &str) -> Step {
        let cleaned = strip_controls(line);
        let begins = cleaned.contains("-----BEGIN");
        let ends = cleaned.contains("-----END");
        if self.in_pem || begins || ends {
            let first = !self.in_pem;
            self.in_pem = if ends { false } else { self.in_pem || begins };
            return Step::Pem(first.then(|| REDACTED_PEM.to_string()));
        }
        Step::Text(redact_words(
            &redact_quoted_pairs(&cleaned, self.rule),
            self.rule,
        ))
    }

    /// Sanitizes `line` and looks for a URL and a device code in it.
    pub(crate) fn scan(&mut self, line: &str) -> ScannedLine {
        let text = match self.step(line) {
            Step::Pem(text) => {
                return ScannedLine {
                    text,
                    url: None,
                    device_code: None,
                };
            }
            Step::Text(text) => text,
        };
        let url = find_url(&text);
        let device_code = find_device_code(&text, self.previous_mentions_code);
        if !text.trim().is_empty() {
            self.previous_mentions_code = text.to_ascii_lowercase().contains("code");
        }
        ScannedLine {
            text: Some(text),
            url,
            device_code,
        }
    }
}

/// Removes ANSI escape sequences, control characters (C0, DEL, C1) and bidi controls;
/// a tab becomes a space.
fn strip_controls(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            skip_escape(&mut chars);
            continue;
        }
        if c == '\t' {
            out.push(' ');
        } else if !c.is_control() && !is_bidi_control(c) {
            out.push(c);
        }
    }
    out
}

/// Skips the rest of an escape sequence after ESC: CSI (`ESC [ … final`), OSC
/// (`ESC ] … BEL` or `ESC ] … ESC \`), or a single character.
fn skip_escape(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
    match chars.next() {
        Some('[') => {
            for c in chars.by_ref() {
                if ('\u{40}'..='\u{7e}').contains(&c) {
                    break;
                }
            }
        }
        Some(']') => {
            while let Some(c) = chars.next() {
                if c == '\u{7}' {
                    break;
                }
                if c == '\u{1b}' {
                    chars.next();
                    break;
                }
            }
        }
        _ => {}
    }
}

/// Bidi embedding, override and isolate controls, and the directional marks.
fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200e}' | '\u{200f}' | '\u{061c}')
}

/// Redacts the values of quoted key/value pairs (`"token":"…"`, `'password': '…'`), the
/// layout of compact JSON that the word rules cannot split. A value is redacted when its
/// key names a secret or when it looks like a secret by itself.
fn redact_quoted_pairs(line: &str, rule: OpaqueRule) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(open) = rest.find(['"', '\'']) {
        out.push_str(&rest[..open]);
        rest = &rest[open..];
        match quoted_pair(rest) {
            Some(pair) => {
                out.push_str(&rest[..pair.value_start]);
                let value = &rest[pair.value_start..pair.value_end];
                if is_secret_key(pair.key)
                    || is_secret_like(value, rule)
                    || is_key_value(pair.key, value, rule)
                {
                    out.push_str(REDACTED);
                } else {
                    out.push_str(value);
                }
                rest = &rest[pair.value_end..];
            }
            None => {
                // Not a pair: keep the quote and look for the next one.
                out.push_str(&rest[..1]);
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// A `"key" : "value"` pair at the start of a text: the key, and the byte range of the
/// value without its quotes.
struct QuotedPair<'a> {
    key: &'a str,
    value_start: usize,
    value_end: usize,
}

/// Matches `q key q \s* : \s* q value q` at the start of `text`, where `q` is `"` or `'`,
/// the key is made of letters, digits, `_`, `-` and `.`, and the value may hold
/// backslash escapes.
fn quoted_pair(text: &str) -> Option<QuotedPair<'_>> {
    let key_quote = text.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let after_open = &text[1..];
    let key_len = after_open
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')))
        .unwrap_or(after_open.len());
    if key_len == 0 || !after_open[key_len..].starts_with(key_quote) {
        return None;
    }
    let key = &after_open[..key_len];
    let after_key = &after_open[key_len + 1..];
    let after_colon = after_key.trim_start().strip_prefix(':')?.trim_start();
    let value_quote = after_colon
        .chars()
        .next()
        .filter(|c| matches!(c, '"' | '\''))?;
    let value_text = &after_colon[1..];
    let mut escaped = false;
    let value_len = value_text.char_indices().find_map(|(index, c)| {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == value_quote {
            return Some(index);
        }
        None
    })?;
    let value_start = text.len() - value_text.len();
    Some(QuotedPair {
        key,
        value_start,
        value_end: value_start + value_len,
    })
}

/// What the previous words ask of the next one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pending {
    /// Nothing: the word is examined by itself.
    Nothing,
    /// After `Authorization`: a scheme (kept), or the credential itself.
    AuthorizationValue,
    /// After `Bearer` or a scheme in an `Authorization` header: the credential.
    Credential,
    /// After `Basic` or `Negotiate` in free text: the credential if it looks encoded.
    EncodedCredential,
    /// After a secret label such as `password:`.
    LabelValue,
    /// After a label whose name ends in `_key` or `-key` (`LITELLM_KEY:`, the
    /// name-friendly rule only): the value if it is 16 or more opaque characters.
    KeyValue,
}

/// Redacts word by word, keeping the whitespace between words.
fn redact_words(line: &str, rule: OpaqueRule) -> String {
    let mut out = String::with_capacity(line.len());
    let mut pending = Pending::Nothing;
    let mut rest = line;
    while !rest.is_empty() {
        let space_len = rest.len() - rest.trim_start().len();
        out.push_str(&rest[..space_len]);
        rest = &rest[space_len..];
        let word_len = rest.find(char::is_whitespace).unwrap_or(rest.len());
        if word_len == 0 {
            break;
        }
        let word = &rest[..word_len];
        let (redacted, next) = redact_word(word, pending, rule);
        out.push_str(&redacted);
        pending = next;
        rest = &rest[word_len..];
    }
    out
}

/// Characters trimmed around a word before it is examined (and put back after).
fn is_wrapping(c: char) -> bool {
    matches!(
        c,
        '"' | '\'' | '`' | '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>' | ',' | ';' | '.' | ':'
    )
}

/// Redacts one word given what the previous words asked; returns the word and what it
/// asks of the next one.
fn redact_word(word: &str, pending: Pending, rule: OpaqueRule) -> (String, Pending) {
    let start = word.len() - word.trim_start_matches(is_wrapping).len();
    let mut end = word.trim_end_matches(is_wrapping).len().max(start);
    // A text can come here twice, and a message of the cluster was redacted when it was read:
    // the brackets of a marker are not around it, they are in it.
    let marker = [REDACTED, crate::model::text::REDACTED]
        .map(|marker| marker.trim_end_matches(']'))
        .into_iter()
        .find(|marker| word[..end].ends_with(marker));
    if let Some(marker) = marker
        && word[end..].starts_with(']')
    {
        if word[start..end] == marker[1..] {
            return (word.to_string(), Pending::Nothing);
        }
        end += 1;
    }
    let (prefix, core, suffix) = (&word[..start], &word[start..end], &word[end..]);
    if core.is_empty() {
        return (word.to_string(), pending);
    }
    let lower = core.to_ascii_lowercase();
    let (replaced, next) = match pending {
        Pending::AuthorizationValue if is_auth_scheme(&lower) => {
            (core.to_string(), Pending::Credential)
        }
        Pending::AuthorizationValue | Pending::Credential | Pending::LabelValue => {
            (REDACTED.to_string(), Pending::Nothing)
        }
        Pending::EncodedCredential if looks_encoded(core) => {
            (REDACTED.to_string(), Pending::Nothing)
        }
        Pending::KeyValue if is_short_opaque(core) => (REDACTED.to_string(), Pending::Nothing),
        Pending::EncodedCredential | Pending::KeyValue | Pending::Nothing => {
            (examine(core, rule), what_follows(&lower, word, rule))
        }
    };
    (format!("{prefix}{replaced}{suffix}"), next)
}

/// What a word that was examined by itself asks of the next one.
fn what_follows(lower_core: &str, word: &str, rule: OpaqueRule) -> Pending {
    match lower_core {
        "authorization" | "proxy-authorization" => Pending::AuthorizationValue,
        "bearer" => Pending::Credential,
        "basic" | "negotiate" => Pending::EncodedCredential,
        key if word.ends_with(':') && is_secret_key(key) => Pending::LabelValue,
        key if word.ends_with(':') && rule == OpaqueRule::Segments && is_key_name(key) => {
            Pending::KeyValue
        }
        _ => Pending::Nothing,
    }
}

/// HTTP authentication schemes whose next word is the credential.
fn is_auth_scheme(lower: &str) -> bool {
    matches!(lower, "bearer" | "basic" | "negotiate" | "digest" | "token")
}

/// Whether a word after `Basic` or `Negotiate` looks like an encoded credential rather
/// than an English word: base64 characters with a digit or a `+`, `/` or `=`.
fn looks_encoded(word: &str) -> bool {
    word.len() >= 8
        && word
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'='))
        && word
            .bytes()
            .any(|byte| byte.is_ascii_digit() || matches!(byte, b'+' | b'/' | b'='))
}

/// Redacts a word by itself: URLs (userinfo and secret query values), `key=value` and
/// `key:value` pairs whose key or value is secret, and secret-looking words.
fn examine(core: &str, rule: OpaqueRule) -> String {
    if let Some(url_start) = find_scheme_start(core) {
        let (head, url) = core.split_at(url_start);
        let key = head.trim_end_matches(['=', ':', '"', '\'']);
        return if !head.is_empty() && is_secret_key(key) {
            format!("{head}{REDACTED}")
        } else {
            format!("{head}{}", redact_url(url, rule))
        };
    }
    // Quoted JSON pairs were handled by `redact_quoted_pairs`: a word that holds quotes
    // or braces is not split on `:`, which would swallow the rest of the object.
    let structured = core.contains(['"', '\'', '{', '}']);
    for separator in ['=', ':'] {
        if separator == ':' && structured {
            continue;
        }
        if let Some((key, value)) = core.split_once(separator)
            && !value.is_empty()
        {
            let bare_key = key.trim_matches(['"', '\'']);
            let bare_value = value.trim_matches(['"', '\'']);
            if is_secret_key(bare_key)
                || is_secret_like(bare_value, rule)
                || is_key_value(bare_key, bare_value, rule)
            {
                return format!("{key}{separator}{REDACTED}");
            }
        }
    }
    if is_secret_like(core, rule) {
        REDACTED.to_string()
    } else {
        core.to_string()
    }
}

/// The byte index where a `scheme://` URL starts in `word`, if it holds one.
fn find_scheme_start(word: &str) -> Option<usize> {
    let separator = word.find("://")?;
    let scheme_len = word[..separator]
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        .count();
    (scheme_len > 0).then(|| separator - scheme_len)
}

/// Whether a `key=value` or `key: value` key names a secret.
fn is_secret_key(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    [
        "token",
        "secret",
        "password",
        "passwd",
        "credential",
        "apikey",
        "api_key",
        "api-key",
        "signature",
        "assertion",
        "session",
        "authorization",
        "cookie",
        "keydata",
        "privatekey",
        "private_key",
        "private-key",
    ]
    .iter()
    .any(|needle| key.contains(needle))
}

/// Prefixes of vendor tokens, redacted whatever their length: Google OAuth, OpenShift,
/// Vault, GitHub, GitLab, the EKS presigned token, Slack.
const SECRET_PREFIXES: [&str; 18] = [
    "ya29.",
    "sha256~",
    "hvs.",
    "hvb.",
    "hvr.",
    "ghp_",
    "gho_",
    "ghs_",
    "ghu_",
    "ghr_",
    "github_pat_",
    "glpat-",
    "k8s-aws-v1.",
    "xoxa-",
    "xoxb-",
    "xoxe-",
    "xoxp-",
    "xoxs-",
];

/// Whether a word starts as a vendor token does ([`SECRET_PREFIXES`]).
pub(crate) fn has_secret_prefix(word: &str) -> bool {
    SECRET_PREFIXES
        .iter()
        .any(|prefix| word.len() > prefix.len() && word.starts_with(prefix))
}

/// Whether a word looks like a secret by itself.
fn is_secret_like(word: &str, rule: OpaqueRule) -> bool {
    if has_secret_prefix(word) {
        return true;
    }
    if word.starts_with("eyJ") && word.contains('.') && word.len() >= 20 {
        return true;
    }
    if is_aws_key_id(word) {
        return true;
    }
    match rule {
        OpaqueRule::Words => is_opaque(word),
        OpaqueRule::Segments => {
            is_openai_style_key(word)
                || (!word.starts_with('/')
                    && !word.starts_with('~')
                    && word.split(['-', '.']).any(is_opaque))
        }
    }
}

/// An OpenAI-style key (`sk-…` or `sk_…`: LiteLLM virtual and master keys, OpenAI,
/// DeepSeek): the prefix, then 16 or more characters of `[A-Za-z0-9_-]` with a digit or
/// an uppercase letter. A LiteLLM virtual key (`sk-` and 22 base64url characters) splits
/// into segments too short for the opaque rule.
fn is_openai_style_key(word: &str) -> bool {
    let Some(rest) = word
        .strip_prefix("sk-")
        .or_else(|| word.strip_prefix("sk_"))
    else {
        return false;
    };
    rest.len() >= SHORT_OPAQUE_MIN_LEN
        && rest
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        && rest
            .bytes()
            .any(|byte| byte.is_ascii_digit() || byte.is_ascii_uppercase())
}

/// A name ending in `_key` or `-key` (`LITELLM_KEY`, `master-key`), whatever its case.
fn is_key_name(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    lower.ends_with("_key") || lower.ends_with("-key")
}

/// 16 or more characters of `[A-Za-z0-9+/=_-]` with a digit and a letter (no `.`, so
/// host names and dotted names stay); paths are kept.
fn is_short_opaque(value: &str) -> bool {
    value.len() >= SHORT_OPAQUE_MIN_LEN
        && !value.starts_with('/')
        && value.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'=' | b'_' | b'-')
        })
        && value.bytes().any(|byte| byte.is_ascii_digit())
        && value.bytes().any(|byte| byte.is_ascii_alphabetic())
}

/// With the name-friendly rule, whether the value of a `*_key` name is hidden: 16 or
/// more opaque characters.
fn is_key_value(key: &str, value: &str, rule: OpaqueRule) -> bool {
    rule == OpaqueRule::Segments && is_key_name(key) && is_short_opaque(value)
}

/// `AKIA…`, `ASIA…` and the other AWS key id prefixes, followed by 16 characters.
pub(crate) fn is_aws_key_id(word: &str) -> bool {
    let prefixes = ["AKIA", "ASIA", "AGPA", "AIDA", "AROA", "ANPA", "AIPA"];
    word.len() >= 20
        && prefixes.iter().any(|prefix| word.starts_with(prefix))
        && word
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
}

/// A long run of base64 or hex characters with both letters and digits: a token, a
/// key or a PEM body line. Paths (starting with `/` or `~`) are kept.
fn is_opaque(word: &str) -> bool {
    if word.len() < OPAQUE_MIN_LEN || word.starts_with('/') || word.starts_with('~') {
        return false;
    }
    let allowed = word.bytes().all(|byte| {
        byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'=' | b'_' | b'-' | b'.')
    });
    let has_digit = word.bytes().any(|byte| byte.is_ascii_digit());
    let has_letter = word.bytes().any(|byte| byte.is_ascii_alphabetic());
    allowed && has_digit && has_letter
}

/// Keeps a URL, but redacts its userinfo (`user:password@`) and the values of its secret
/// parameters, after a `?` or a `#` (the redirect of an implicit login).
fn redact_url(url: &str, rule: OpaqueRule) -> String {
    let url = redact_userinfo(url);
    let (base, mut rest) = url.split_at(url.find(['?', '#']).unwrap_or(url.len()));
    let mut out = base.to_string();
    while !rest.is_empty() {
        // `?`, `#` or `&`: one byte.
        let (mark, after) = rest.split_at(1);
        out.push_str(mark);
        let whole = &after[..after.find('&').unwrap_or(after.len())];
        let pair = &whole[..whole.find(['?', '#']).unwrap_or(whole.len())];
        let secret = pair.split_once('=').filter(|(key, value)| {
            whole.len() > key.len() + 1 && is_secret_parameter(key, value, rule)
        });
        let read = if let Some((key, _)) = secret {
            out.push_str(&format!("{key}={REDACTED}"));
            // A `?` or a `#` that was not escaped may be a part of the secret.
            whole
        } else {
            out.push_str(pair);
            pair
        };
        rest = &after[read.len()..];
    }
    out
}

/// Whether the parameter `key` of a URL holds a secret, or the `code` of an OAuth redirect
/// (the device `user_code` stays).
fn is_secret_parameter(key: &str, value: &str, rule: OpaqueRule) -> bool {
    let lower = key.to_ascii_lowercase();
    lower == "code"
        || lower == "sig"
        || lower.starts_with("x-amz-")
        || is_secret_key(&lower)
        || is_secret_like(value, rule)
}

/// Replaces the userinfo of a URL (`https://alice:hunter2@proxy.test` becomes
/// `https://[REDACTED]@proxy.test`).
fn redact_userinfo(url: &str) -> String {
    let Some(separator) = url.find("://") else {
        return url.to_string();
    };
    let authority_start = separator + 3;
    let authority_len = url[authority_start..]
        .find(['/', '?', '#'])
        .unwrap_or(url.len() - authority_start);
    let authority = &url[authority_start..authority_start + authority_len];
    match authority.rfind('@') {
        Some(at) => format!(
            "{}{REDACTED}{}",
            &url[..authority_start],
            &url[authority_start + at..]
        ),
        None => url.to_string(),
    }
}

/// The first `http(s)://` word of a sanitized line, without trailing punctuation.
fn find_url(line: &str) -> Option<String> {
    line.split_whitespace()
        .map(|word| word.trim_start_matches(is_wrapping))
        .find(|word| word.starts_with("https://") || word.starts_with("http://"))
        .map(|word| {
            word.trim_end_matches(['.', ',', ';', ')', '"', '\''])
                .to_string()
        })
}

/// A device code on a sanitized line: the word after `code` (`enter the code
/// WDJB-MJHT`), or a line made of the code alone right after a line that mentions a
/// code.
fn find_device_code(line: &str, previous_mentions_code: bool) -> Option<String> {
    let words: Vec<&str> = line.split_whitespace().collect();
    for pair in words.windows(2) {
        let keyword = pair[0].trim_matches(is_wrapping).to_ascii_lowercase();
        if keyword == "code" || keyword.ends_with("_code") || keyword.ends_with("-code") {
            let candidate = pair[1].trim_matches(is_wrapping);
            if is_device_code(candidate) {
                return Some(candidate.to_string());
            }
        }
    }
    if previous_mentions_code && words.len() == 1 {
        let candidate = words[0].trim_matches(is_wrapping);
        if is_device_code(candidate) {
            return Some(candidate.to_string());
        }
    }
    None
}

/// Upper-case letters and digits, optionally grouped with `-`, 4 to 16 characters
/// without the dashes, with at least one letter.
fn is_device_code(word: &str) -> bool {
    let characters = word.bytes().filter(|byte| *byte != b'-').count();
    (4..=16).contains(&characters)
        && !word.starts_with('-')
        && !word.ends_with('-')
        && word
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'-')
        && word.bytes().any(|byte| byte.is_ascii_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_like_words_are_redacted() {
        let jwt = "eyJhbGciOiJSUzI1NiJ9.eyJzdWIiOiJ3aXRuZXNzIn0.c2lnbmF0dXJl";
        let line = format!(
            "got Bearer witness-bearer and {jwt}, google ya29.witness, key AKIAWITNESSWITNESS12 \
             token=witness-kv secret: witness-colon {}",
            "Zm9vYmFyd2l0bmVzczEyMzQ1Njc4OTBhYmNkZWZnaGlq"
        );
        let out = sanitize_stderr_line(&line);
        assert!(!out.contains("witness"), "{out}");
        assert!(!out.contains("eyJ"), "{out}");
        assert!(!out.contains("AKIA"), "{out}");
        assert!(!out.contains("Zm9v"), "{out}");
        assert!(
            out.starts_with("got Bearer [REDACTED] and [REDACTED], google"),
            "{out}"
        );
        assert!(out.contains("token=[REDACTED]"), "{out}");
    }

    /// The incident report hides its log, then the whole of its text.
    #[test]
    fn a_text_already_redacted_stays_the_same() {
        for (line, hidden) in [
            ("password=witness", "password=[REDACTED]"),
            ("password: witness", "password: [REDACTED]"),
            ("(password=witness)", "(password=[REDACTED])"),
            ("[password=witness]", "[password=[REDACTED]]"),
            (
                "Authorization: Bearer witness",
                "Authorization: Bearer [REDACTED]",
            ),
            (r#"{"token":"witness"}"#, r#"{"token":"[REDACTED]"}"#),
            (
                "https://user:witness@host.example/path",
                "https://[REDACTED]@host.example/path",
            ),
            (
                "https://host.example/path?token=witness",
                "https://host.example/path?token=[REDACTED]",
            ),
        ] {
            for rule in [OpaqueRule::Words, OpaqueRule::Segments] {
                let redact = |line: &str| {
                    (StderrScanner::with_rule(rule).redact_line(line)).expect("a line")
                };
                assert_eq!(redact(line), hidden);
                assert_eq!(redact(hidden), hidden, "a second time");
            }
        }
        // The messages of the cluster have their own marker.
        for (line, once) in [
            ("password=[redacted],", "password=[REDACTED],"),
            ("sent Bearer [redacted].", "sent Bearer [redacted]."),
            ("password: [redacted]", "password: [redacted]"),
        ] {
            for rule in [OpaqueRule::Words, OpaqueRule::Segments] {
                let read = StderrScanner::with_rule(rule).redact_line(line);
                assert_eq!(read.expect("a line"), once);
            }
        }
        // A marker does not open a way for what is glued to it.
        for glued in [
            "password=witness[REDACTED]",
            "password=[REDACTED]witness",
            "password=witness[redacted]",
            "password: witness[redacted]",
            "password: [redacted]witness",
        ] {
            assert!(!sanitize_stderr_line(glued).contains("witness"));
        }
    }

    #[test]
    fn compact_json_values_are_redacted() {
        let eks = r#"{"kind":"ExecCredential","status":{"token":"k8s-aws-v1.aHR0cHM6Ly9zdHMud2l0bmVzcw"}}"#;
        assert_eq!(
            sanitize_stderr_line(eks),
            r#"{"kind":"ExecCredential","status":{"token":"[REDACTED]"}}"#
        );
        let oauth = r#"{"access_token":"gho_witness","expires_in":3600,"id":'ghp_witness2'}"#;
        let out = sanitize_stderr_line(oauth);
        assert!(!out.contains("witness"), "{out}");
        assert!(out.contains(r#""expires_in":3600"#), "{out}");
        let spaced = r#"{ "password" : "hunter2-witness", "user": "alice" }"#;
        assert_eq!(
            sanitize_stderr_line(spaced),
            r#"{ "password" : "[REDACTED]", "user": "alice" }"#
        );
        let escaped = r#"{"secret":"a\"witness\"b","ok":"yes"}"#;
        let out = sanitize_stderr_line(escaped);
        assert!(!out.contains("witness"), "{out}");
        assert!(out.contains(r#""ok":"yes""#), "{out}");
        // An apostrophe in the text does not hide a later pair.
        let prose = "can't parse 'token': 'witness-quoted'";
        assert!(!sanitize_stderr_line(prose).contains("witness"));
    }

    #[test]
    fn authorization_headers_lose_their_credential() {
        assert_eq!(
            sanitize_stderr_line("Authorization: Basic d2l0bmVzczpodW50ZXIy"),
            "Authorization: Basic [REDACTED]"
        );
        assert_eq!(
            sanitize_stderr_line("Authorization: witness-raw-token next"),
            "Authorization: [REDACTED] next"
        );
        assert_eq!(
            sanitize_stderr_line("Proxy-Authorization: Negotiate YIIwitness= sent"),
            "Proxy-Authorization: Negotiate [REDACTED] sent"
        );
        assert_eq!(
            sanitize_stderr_line("sent Basic d2l0bmVzczpodW50ZXIy"),
            "sent Basic [REDACTED]"
        );
        assert_eq!(
            sanitize_stderr_line("basic auth is not supported"),
            "basic auth is not supported"
        );
    }

    #[test]
    fn url_userinfo_is_redacted() {
        assert_eq!(
            sanitize_stderr_line(
                "proxyconnect tcp: dial https://alice:hunter2@proxy.test:3128 failed"
            ),
            "proxyconnect tcp: dial https://[REDACTED]@proxy.test:3128 failed"
        );
        assert_eq!(
            sanitize_stderr_line("HTTPS_PROXY=http://bob:witness@proxy.test/path@x"),
            "HTTPS_PROXY=http://[REDACTED]@proxy.test/path@x"
        );
        assert_eq!(
            sanitize_stderr_line("proxy socks5://witness@proxy.test:1080"),
            "proxy socks5://[REDACTED]@proxy.test:1080"
        );
    }

    #[test]
    fn colon_pairs_and_short_vendor_tokens_are_redacted() {
        assert_eq!(
            sanitize_stderr_line("password:hunter2 user:alice"),
            "password:[REDACTED] user:alice"
        );
        for token in [
            "hvs.CAESwitness",
            "hvb.witness",
            "ghp_witness",
            "gho_witness",
            "ghs_witness",
            "glpat-witness",
            "xoxb-witness",
            "k8s-aws-v1.witness",
        ] {
            let out = sanitize_stderr_line(&format!("got {token} back"));
            assert_eq!(out, "got [REDACTED] back", "{token}");
        }
        assert_eq!(sanitize_stderr_line("at 10:30:45 ok"), "at 10:30:45 ok");
    }

    #[test]
    fn urls_device_codes_and_plain_text_stay() {
        let line =
            "Open https://microsoft.com/devicelogin and enter the code F7XK2LPQM to sign in.";
        assert_eq!(sanitize_stderr_line(line), line);
        let aws = "https://device.sso.eu-west-1.amazonaws.com/?user_code=WDJB-MJHT";
        assert_eq!(sanitize_stderr_line(aws), aws);
        let path = "/Users/someone/.aws/sso/cache/0123456789abcdef0123456789abcdef.json";
        assert_eq!(sanitize_stderr_line(path), path);
    }

    #[test]
    fn secret_query_values_are_redacted() {
        let out = sanitize_stderr_line(
            "http://localhost:8000/callback?code=witness123&state=abc&access_token=witness",
        );
        assert_eq!(
            out,
            "http://localhost:8000/callback?code=[REDACTED]&state=abc&access_token=[REDACTED]"
        );
    }

    /// The redirect of an implicit or a hybrid login has its token after a `#`.
    #[test]
    fn secret_fragment_values_are_redacted() {
        for (line, expected) in [
            (
                "http://localhost:8000/callback#access_token=witness&expires_in=3600",
                "http://localhost:8000/callback#access_token=[REDACTED]&expires_in=3600",
            ),
            (
                "http://localhost:8000/callback?state=x#id_token=eyJwitness",
                "http://localhost:8000/callback?state=x#id_token=[REDACTED]",
            ),
            (
                "https://login.test/?next=https://x.test/cb?token=witness",
                "https://login.test/?next=https://x.test/cb?token=[REDACTED]",
            ),
            // A value that was not escaped goes whole.
            (
                "https://x.test/login?password=one#witness?two&user=alice",
                "https://x.test/login?password=[REDACTED]&user=alice",
            ),
            (
                "see https://docs.test/guide?lang=en#step-2",
                "see https://docs.test/guide?lang=en#step-2",
            ),
        ] {
            assert_eq!(sanitize_stderr_line(line), expected);
        }
    }

    #[test]
    fn controls_escapes_and_bidi_are_removed() {
        let out = sanitize_stderr_line("\u{1b}[31mred\u{1b}[0m\tok\u{202e}evil\u{7}\u{9b}");
        assert_eq!(out, "red okevil");
        assert_eq!(sanitize_stderr_line("\u{1b}]0;title\u{7}after"), "after");
    }

    #[test]
    fn pem_blocks_are_hidden_whole() {
        let mut scanner = StderrScanner::default();
        let lines = [
            "before",
            "-----BEGIN PRIVATE KEY-----",
            "MIIEvQIBADANBgkqhkiG9w0BAQEFAASC",
            "witness",
            "-----END PRIVATE KEY-----",
            "after",
        ];
        let texts: Vec<Option<String>> = lines.iter().map(|line| scanner.scan(line).text).collect();
        assert_eq!(
            texts,
            vec![
                Some("before".to_string()),
                Some(REDACTED_PEM.to_string()),
                None,
                None,
                None,
                Some("after".to_string()),
            ]
        );
        assert_eq!(
            sanitize_stderr_line("-----BEGIN CERTIFICATE-----"),
            REDACTED_PEM
        );
    }

    #[test]
    fn device_codes_are_found_inline_and_on_the_next_line() {
        let mut scanner = StderrScanner::default();
        let inline = scanner.scan(
            "To sign in, open https://microsoft.com/devicelogin and enter the code F7XK2LPQM.",
        );
        assert_eq!(inline.device_code.as_deref(), Some("F7XK2LPQM"));
        assert_eq!(
            inline.url.as_deref(),
            Some("https://microsoft.com/devicelogin")
        );

        let mut scanner = StderrScanner::default();
        assert_eq!(scanner.scan("Then enter the code:").device_code, None);
        assert_eq!(scanner.scan("").device_code, None);
        assert_eq!(
            scanner.scan("WDJB-MJHT").device_code.as_deref(),
            Some("WDJB-MJHT")
        );
        let mut scanner = StderrScanner::default();
        assert_eq!(scanner.scan("ERROR").device_code, None);
        assert_eq!(scanner.scan("exit code 1").device_code, None);
    }
}
