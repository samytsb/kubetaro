//! Local logs.
//!
//! `tracing` at `info` by default, set by `--log-level` only (no raw `RUST_LOG`). A
//! second filter, applied after the level and in every build, caps [`CAPPED_TARGETS`]
//! at `warn`: no level can raise it, so that no `Authorization` header or response body
//! of the HTTP crates is ever logged. Every line then goes through [`redact`], which
//! masks JWT-like words (also base64-encoded, `ZXlK…`, and percent-encoded inside a
//! URL), AWS access key ids (`AKIA…`, `ASIA…`), Google tokens (`ya29.`), EKS tokens
//! (`k8s-aws-v1.`), OpenShift OAuth tokens (`sha256~…`), kubeadm bootstrap tokens, the
//! word after `Bearer` or `Basic`, PEM blocks and base64-encoded PEM blocks
//! (`LS0tLS1CRUdJTi…`, the form of kubeconfig `client-key-data`).
//!
//! Files rotate by size and count with `file-rotate` ([`MAX_FILE_BYTES`],
//! [`MAX_FILES`] files in all), and log files and panic reports older than
//! [`MAX_AGE_DAYS`] are deleted at startup. Folder:
//! [`crate::settings::AppDirs::logs`]; files are created with mode 0600 on Unix.
//!
//! Names (context, namespace, object, user) are allowed; the canonical sensitive list
//! (Secret values, bearer tokens, client keys and certificates, basic-auth credentials,
//! exec plugin arguments, environment and stderr, the login-shell environment dump,
//! `last-applied-configuration`, the report HMAC key) never is. The types that hold
//! those values hide them in `Debug`; [`redact`] is the safety net for the rest. Records
//! of the `log` crate are not bridged, so they are never written.

use std::borrow::Cow;
use std::cell::Cell;
use std::fmt;
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use file_rotate::compression::Compression;
use file_rotate::suffix::AppendCount;
use file_rotate::{ContentLimit, FileRotate};
use thiserror::Error;
use tracing::Metadata;
use tracing_subscriber::Layer;
use tracing_subscriber::filter::{LevelFilter, filter_fn};
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::SubscriberExt;

/// Log targets capped at `warn` whatever the level. A target is capped when its crate
/// (the part before the first `::`) is one of these names, or starts with one of them
/// followed by `_` (`kube_client`, `tower_http`, `rustls_native_certs`...).
pub const CAPPED_TARGETS: [&str; 8] = [
    "kube",
    "hyper",
    "hyper_util",
    "h2",
    "tower",
    "reqwest",
    "rustls",
    "hyper_rustls",
];

/// Size of one log file before rotation (10 MB).
pub const MAX_FILE_BYTES: usize = 10 * 1024 * 1024;

/// Log files kept in all: the current one and the rotated ones.
pub const MAX_FILES: usize = 5;

/// Age after which log files are deleted at startup (7 days).
pub const MAX_AGE_DAYS: u32 = 7;

/// Name of the current log file; rotated files get `.1`, `.2`... (`.1` the newest).
pub const LOG_FILE_NAME: &str = "kubetaro.log";

/// What replaces a masked word.
const MASK: &str = "[redacted]";

/// What replaces a PEM block.
const PEM_MASK: &str = "[redacted PEM block]";

/// The `--log-level` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum LogLevel {
    /// `error`.
    Error,
    /// `warn`.
    Warn,
    /// `info` (default).
    #[default]
    Info,
    /// `debug`.
    Debug,
    /// `trace`.
    Trace,
}

impl LogLevel {
    /// The flag value (`info`).
    pub fn as_str(self) -> &'static str {
        match self {
            LogLevel::Error => "error",
            LogLevel::Warn => "warn",
            LogLevel::Info => "info",
            LogLevel::Debug => "debug",
            LogLevel::Trace => "trace",
        }
    }

    /// The `tracing` filter of this level.
    fn filter(self) -> LevelFilter {
        match self {
            LogLevel::Error => LevelFilter::ERROR,
            LogLevel::Warn => LevelFilter::WARN,
            LogLevel::Info => LevelFilter::INFO,
            LogLevel::Debug => LevelFilter::DEBUG,
            LogLevel::Trace => LevelFilter::TRACE,
        }
    }
}

impl fmt::Display for LogLevel {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// An unknown `--log-level` value.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("unknown log level")]
pub struct UnknownLogLevel;

impl FromStr for LogLevel {
    type Err = UnknownLogLevel;

    /// Reads `error`, `warn`, `info`, `debug` or `trace`, in any case.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        [
            LogLevel::Error,
            LogLevel::Warn,
            LogLevel::Info,
            LogLevel::Debug,
            LogLevel::Trace,
        ]
        .into_iter()
        .find(|level| level.as_str().eq_ignore_ascii_case(text))
        .ok_or(UnknownLogLevel)
    }
}

/// Where and how to log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogConfig {
    /// The logs folder.
    pub dir: PathBuf,
    /// The level.
    pub level: LogLevel,
}

/// The rotating log file, shared by the subscriber and the guard.
type SharedRotate = Arc<Mutex<FileRotate<AppendCount>>>;

/// Keeps the log writer alive; logs are flushed when it drops.
pub struct LogGuard {
    file: SharedRotate,
}

impl fmt::Debug for LogGuard {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("LogGuard").finish_non_exhaustive()
    }
}

impl Drop for LogGuard {
    fn drop(&mut self) {
        let mut file = self.file.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = file.flush();
    }
}

/// Logging could not start (the app runs on without file logs).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("log folder {dir} cannot be used")]
pub struct LoggingError {
    /// The folder.
    pub dir: PathBuf,
}

/// Starts logging (once per process; a second call fails).
pub fn init(config: &LogConfig) -> Result<LogGuard, LoggingError> {
    let (subscriber, guard) = build_subscriber(config)?;
    tracing::subscriber::set_global_default(subscriber).map_err(|_| LoggingError {
        dir: config.dir.clone(),
    })?;
    tracing::info!(level = %config.level, "logging started");
    Ok(guard)
}

/// The subscriber [`init`] installs, without installing it (tests use it with
/// `tracing::subscriber::with_default`). Also deletes the old files of the folder.
pub fn build_subscriber(
    config: &LogConfig,
) -> Result<(impl tracing::Subscriber + Send + Sync + 'static, LogGuard), LoggingError> {
    let error = |_| LoggingError {
        dir: config.dir.clone(),
    };
    crate::settings::create_private_dir(&config.dir).map_err(error)?;
    prune_old_logs(&config.dir, SystemTime::now());
    let path = config.dir.join(LOG_FILE_NAME);
    // Open once here, so that an unusable folder is an error now (file-rotate would
    // drop every line silently).
    log_file_options().open(&path).map_err(error)?;
    let rotate = FileRotate::new(
        &path,
        AppendCount::new(MAX_FILES - 1),
        ContentLimit::BytesSurpassed(MAX_FILE_BYTES),
        Compression::None,
        Some(log_file_options()),
    );
    let file: SharedRotate = Arc::new(Mutex::new(rotate));

    let level = config.level.filter();
    let layer = tracing_subscriber::fmt::layer()
        .with_writer(RedactingFile(file.clone()))
        .with_ansi(false)
        .with_target(true)
        .with_filter(
            filter_fn(move |metadata| is_enabled(metadata, level)).with_max_level_hint(level),
        );
    let subscriber = tracing_subscriber::registry().with(layer);
    Ok((subscriber, LogGuard { file }))
}

/// Whether an event or span of `metadata` is written at `level`: the level first, then
/// the cap of [`CAPPED_TARGETS`], which nothing raises.
fn is_enabled(metadata: &Metadata<'_>, level: LevelFilter) -> bool {
    let limit = if is_capped(metadata.target()) {
        level.min(LevelFilter::WARN)
    } else {
        level
    };
    *metadata.level() <= limit
}

/// Whether `target` belongs to a crate of [`CAPPED_TARGETS`].
pub fn is_capped(target: &str) -> bool {
    let krate = target.split("::").next().unwrap_or(target);
    CAPPED_TARGETS.iter().any(|capped| {
        krate == *capped
            || krate
                .strip_prefix(capped)
                .is_some_and(|rest| rest.starts_with('_'))
    })
}

/// How log files are opened (file-rotate needs read, create and append).
fn log_file_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.read(true).create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
}

/// Deletes the log files and panic reports of `dir` last written more than
/// [`MAX_AGE_DAYS`] before `now`, and returns how many were deleted. Other files are
/// never touched; errors are skipped.
pub fn prune_old_logs(dir: &Path, now: SystemTime) -> usize {
    let max_age = Duration::from_secs(u64::from(MAX_AGE_DAYS) * 24 * 60 * 60);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut deleted = 0;
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !name.starts_with(LOG_FILE_NAME) && !crate::panic::is_report_name(name) {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        let old = metadata
            .modified()
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .is_some_and(|age| age > max_age);
        if metadata.is_file() && old && std::fs::remove_file(entry.path()).is_ok() {
            deleted += 1;
        }
    }
    deleted
}

thread_local! {
    /// Set while this thread writes a log line (the panic hook does not log then).
    static WRITING: Cell<bool> = const { Cell::new(false) };
}

/// Whether this thread is inside the log writer (a panic there must not log again).
pub(crate) fn is_writing_on_this_thread() -> bool {
    WRITING.with(Cell::get)
}

/// The `MakeWriter` of the fmt layer: one [`EventWriter`] per event.
struct RedactingFile(SharedRotate);

impl<'a> MakeWriter<'a> for RedactingFile {
    type Writer = EventWriter;

    fn make_writer(&'a self) -> Self::Writer {
        EventWriter {
            buffer: Vec::new(),
            file: self.0.clone(),
        }
    }
}

/// Collects one formatted event, then writes it redacted when dropped.
struct EventWriter {
    buffer: Vec<u8>,
    file: SharedRotate,
}

impl Write for EventWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.buffer.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for EventWriter {
    fn drop(&mut self) {
        if self.buffer.is_empty() {
            return;
        }
        let text = String::from_utf8_lossy(&self.buffer);
        let clean = redact(&text);
        WRITING.with(|writing| writing.set(true));
        {
            let mut file = self.file.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = file.write_all(clean.as_bytes());
        }
        WRITING.with(|writing| writing.set(false));
    }
}

/// Masks secret-looking words in one log line (or several).
///
/// Returns the line unchanged (borrowed) when nothing looks secret. Masking too much is
/// accepted: a word after `Bearer` is always masked, even in a sentence.
pub fn redact(line: &str) -> Cow<'_, str> {
    let without_pem = redact_pem(line);
    match redact_words(&without_pem) {
        Cow::Borrowed(_) => without_pem,
        Cow::Owned(text) => Cow::Owned(text),
    }
}

/// Replaces every PEM block (`-----BEGIN ...` to the end of its `-----END ...-----`
/// line, or to the end of the text when the end is missing).
fn redact_pem(text: &str) -> Cow<'_, str> {
    const BEGIN: &str = "-----BEGIN ";
    const END: &str = "-----END ";
    if !text.contains(BEGIN) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(BEGIN) {
        out.push_str(&rest[..start]);
        out.push_str(PEM_MASK);
        let block = &rest[start + BEGIN.len()..];
        let Some(end) = block.find(END) else {
            return Cow::Owned(out);
        };
        let after_end = &block[end + END.len()..];
        // The closing dashes of the END line.
        rest = match after_end.find("-----") {
            Some(close) => &after_end[close + "-----".len()..],
            None => "",
        };
    }
    out.push_str(rest);
    Cow::Owned(out)
}

/// Whether `byte` can be part of a token word.
fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"-_.+/=~".contains(&byte)
}

/// Whether `bytes` starts with a `%XX` escape (percent-encoding, as in a URL).
fn is_percent_escape(bytes: &[u8]) -> bool {
    matches!(bytes, [b'%', high, low, ..] if high.is_ascii_hexdigit() && low.is_ascii_hexdigit())
}

/// Whether `gap`, the text between two words, is only blanks: spaces, tabs and `%20`.
fn is_blank_gap(gap: &[u8]) -> bool {
    let mut rest = gap;
    if rest.is_empty() {
        return false;
    }
    while !rest.is_empty() {
        rest = match rest {
            [b' ' | b'\t', tail @ ..] => tail,
            [b'%', b'2', b'0', tail @ ..] => tail,
            _ => return false,
        };
    }
    true
}

/// Masks the secret-looking words of `text` (see [`redact`]).
///
/// A word is a run of [`is_word_byte`] bytes; a `%XX` escape separates words, so that
/// `id_token%3DeyJ…` gives the word `eyJ…`.
fn redact_words(text: &str) -> Cow<'_, str> {
    let bytes = text.as_bytes();
    let mut out: Option<String> = None;
    // End of the text already copied to `out`.
    let mut copied = 0;
    // The previous word and where it ended.
    let mut previous: Option<(usize, usize)> = None;
    let mut index = 0;
    while index < bytes.len() {
        if is_percent_escape(&bytes[index..]) {
            index += 3;
            continue;
        }
        if !is_word_byte(bytes[index]) {
            index += 1;
            continue;
        }
        let start = index;
        while index < bytes.len() && is_word_byte(bytes[index]) {
            index += 1;
        }
        // Word boundaries are ASCII bytes, so these slices are on char boundaries.
        let word = &text[start..index];
        let after_scheme = previous.is_some_and(|(word_start, word_end)| {
            let gap = &bytes[word_end..start];
            let scheme = &text[word_start..word_end];
            (scheme.eq_ignore_ascii_case("bearer") || scheme.eq_ignore_ascii_case("basic"))
                && is_blank_gap(gap)
        });
        if after_scheme || is_secret_word(word) {
            let buffer = out.get_or_insert_with(|| String::with_capacity(text.len()));
            buffer.push_str(&text[copied..start]);
            buffer.push_str(MASK);
            copied = index;
        }
        previous = Some((start, index));
    }
    match out {
        None => Cow::Borrowed(text),
        Some(mut buffer) => {
            buffer.push_str(&text[copied..]);
            Cow::Owned(buffer)
        }
    }
}

/// Whether a word, or one of its parts between `/`, `=` and `+`, looks like a token.
fn is_secret_word(word: &str) -> bool {
    if word.split(['/', '=', '+']).any(is_secret_piece) {
        return true;
    }
    // Base64 runs over `/`, `=` and `+`: look at the rest of the word from the start of
    // each part.
    let starts = std::iter::once(0).chain(
        word.bytes()
            .enumerate()
            .filter(|(_, byte)| b"/=+".contains(byte))
            .map(|(index, _)| index + 1),
    );
    starts
        .filter_map(|start| word.get(start..))
        .any(is_base64_jwt)
}

/// The token shapes of [`redact`].
fn is_secret_piece(piece: &str) -> bool {
    is_jwt_like(piece)
        || is_aws_access_key(piece)
        || piece.starts_with("ya29.")
        || piece.starts_with("k8s-aws-v1.")
        || is_openshift_token(piece)
        || piece.starts_with(BASE64_PEM_BEGIN)
        || is_bootstrap_token(piece)
}

/// `-----BEGIN` in base64: the start of a base64-encoded PEM block (kubeconfig
/// `client-key-data`, `client-certificate-data`).
const BASE64_PEM_BEGIN: &str = "LS0tLS1CRUdJTi";

/// `eyJ` in base64 (`ZXlK`): the start of a base64-encoded JWT (ServiceAccount token
/// Secret data).
const BASE64_JWT_BEGIN: &str = "ZXlK";

/// Base64 characters a base64-encoded JWT has at least after [`BASE64_JWT_BEGIN`].
const BASE64_JWT_MIN_REST: usize = 30;

/// `ZXlK` then at least [`BASE64_JWT_MIN_REST`] base64 characters.
fn is_base64_jwt(text: &str) -> bool {
    let Some(rest) = text.strip_prefix(BASE64_JWT_BEGIN) else {
        return false;
    };
    let length = rest
        .bytes()
        .take_while(|byte| byte.is_ascii_alphanumeric() || b"+/=".contains(byte))
        .count();
    length >= BASE64_JWT_MIN_REST
}

/// An OpenShift OAuth token: `sha256~` then at least 20 characters.
fn is_openshift_token(piece: &str) -> bool {
    piece
        .strip_prefix("sha256~")
        .is_some_and(|rest| rest.len() >= 20)
}

/// `eyJ…` with at least three dot-separated parts, the first two non-empty.
fn is_jwt_like(piece: &str) -> bool {
    if !piece.starts_with("eyJ") {
        return false;
    }
    let mut parts = piece.split('.');
    let header = parts.next().unwrap_or_default();
    let payload = parts.next().unwrap_or_default();
    !header.is_empty() && !payload.is_empty() && parts.next().is_some()
}

/// `AKIA` or `ASIA` then 16 or more upper-case letters or digits.
fn is_aws_access_key(piece: &str) -> bool {
    let Some(rest) = piece
        .strip_prefix("AKIA")
        .or_else(|| piece.strip_prefix("ASIA"))
    else {
        return false;
    };
    let id_length = rest
        .bytes()
        .take_while(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
        .count();
    id_length >= 16
}

/// A kubeadm bootstrap token: `[a-z0-9]{6}.[a-z0-9]{16}`.
fn is_bootstrap_token(piece: &str) -> bool {
    let lower_alnum = |part: &str| {
        part.bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
    };
    match piece.split_once('.') {
        Some((id, secret)) => {
            id.len() == 6 && secret.len() == 16 && lower_alnum(id) && lower_alnum(secret)
        }
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const JWT: &str = "eyJhbGciOiJSUzI1NiJ9.eyJzdWIiOiJ3aXRuZXNzIn0.c2lnbmF0dXJl";

    #[test]
    fn log_levels_parse_in_any_case() {
        assert_eq!("info".parse(), Ok(LogLevel::Info));
        assert_eq!("TRACE".parse(), Ok(LogLevel::Trace));
        assert_eq!("Warn".parse(), Ok(LogLevel::Warn));
        assert_eq!("verbose".parse::<LogLevel>(), Err(UnknownLogLevel));
        assert_eq!(LogLevel::Debug.to_string(), "debug");
        assert_eq!(LogLevel::default(), LogLevel::Info);
    }

    #[test]
    fn plain_lines_are_borrowed() {
        let line = "watch started kind=Pod namespace=payments context=prod-eu-1 rv=12345";
        assert!(matches!(redact(line), Cow::Borrowed(_)));
        assert!(matches!(redact("é ü 漢字 eyJ"), Cow::Borrowed(_)));
    }

    #[test]
    fn token_shapes_are_masked() {
        let cases = [
            (format!("token {JWT} done"), "token [redacted] done"),
            (format!("url=/api?token={JWT}"), "url=/api?[redacted]"),
            (
                "key AKIAIOSFODNN7EXAMPLE used".to_string(),
                "key [redacted] used",
            ),
            ("temp ASIAIOSFODNN7EXAMPLE".to_string(), "temp [redacted]"),
            ("gcp ya29.a0AfH6SMBwitness".to_string(), "gcp [redacted]"),
            (
                "eks k8s-aws-v1.aHR0cHM6Ly9zdHM".to_string(),
                "eks [redacted]",
            ),
            (
                "join abcdef.0123456789abcdef".to_string(),
                "join [redacted]",
            ),
            (
                "Authorization: Bearer opaque-witness-token".to_string(),
                "Authorization: Bearer [redacted]",
            ),
            (
                "authorization: \"basic dXNlcjpwYXNz\"".to_string(),
                "authorization: \"basic [redacted]\"",
            ),
            (
                format!("callback /cb?state=x&id_token%3D{JWT}&next"),
                "callback /cb?state=x&id_token%3D[redacted]&next",
            ),
            (
                "header Bearer%20opaque-witness".to_string(),
                "header Bearer%20[redacted]",
            ),
            (
                "oc sha256~AbCdEfGhIjKlMnOpQrStUvWxYz0123".to_string(),
                "oc [redacted]",
            ),
            (
                "client-key-data: LS0tLS1CRUdJTiBQUklWQVRFIEtFWS0tLS0tCk1JSUV2".to_string(),
                "client-key-data: [redacted]",
            ),
            (
                "token: ZXlKaGJHY2lPaUpTVXpJMU5pSjkuZXlKemRXSWlPaUozYVhSdVpYTnpJbjA".to_string(), // gitleaks:allow (fake test value)
                "token: [redacted]",
            ),
            (
                "data token=ab/ZXlKaGJHY2lPaUpTVXpJ+MU5pSjkuZXlKemRXSWlPaUozYVhS".to_string(),
                "data [redacted]",
            ),
        ];
        for (line, expected) in cases {
            assert_eq!(redact(&line), expected, "{line}");
        }
    }

    #[test]
    fn short_or_ordinary_words_are_kept() {
        for line in [
            "AKIA alone",
            "eyJ.only-one-dot",
            "Bearer\nnext line",
            "version 1.29.3 node ip-10-0-0-1.ec2.internal",
            "abcdef.0123",
            "image@sha256~short",
            "ZXlK short",
            "progress 100%",
            "name%2Dwith%2Descapes",
        ] {
            assert_eq!(redact(line), line, "{line}");
        }
    }

    #[test]
    fn pem_blocks_are_masked() {
        let line = "key -----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASC\n-----END PRIVATE KEY----- then"; // gitleaks:allow (fake test value)
        assert_eq!(redact(line), "key [redacted PEM block] then");
        let two = "-----BEGIN CERTIFICATE-----\nAAA\n-----END CERTIFICATE-----,-----BEGIN EC PRIVATE KEY-----\nBBB";
        assert_eq!(redact(two), "[redacted PEM block],[redacted PEM block]");
    }

    #[test]
    fn capped_targets_include_the_sub_crates() {
        for target in [
            "hyper",
            "hyper::proto::h1",
            "hyper_util::client",
            "kube_client::client",
            "tower_http::trace",
            "rustls::client",
            "rustls_native_certs",
            "h2::codec",
            "reqwest::connect",
        ] {
            assert!(is_capped(target), "{target}");
        }
        for target in [
            "kd_live::transport",
            "kd_shell::lock",
            "hyperlocal_x",
            "towers",
        ] {
            assert!(!is_capped(target), "{target}");
        }
    }
}
