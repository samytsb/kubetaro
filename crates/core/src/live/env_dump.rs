//! The login-shell environment dump: the format shared by the writer (`kd-shell`,
//! `--print-env`) and the reader (the `auth` module, which runs
//! `$SHELL -i -l -c '<app> --print-env <marker>'` in the background).
//!
//! # Format
//!
//! The app is run as `<app> --print-env <marker>`, where `<marker>` is 32 random hex
//! characters chosen by the reader. It writes on stdout, and nothing else:
//!
//! ```text
//! <marker>:begin\0NAME=VALUE\0NAME=VALUE\0...<marker>:end\0
//! ```
//!
//! Entries are separated by NUL, so values may hold newlines. Anything the rc files
//! print before the begin token or after the end token is ignored. Variables whose name
//! or value is not UTF-8 are skipped by the writer. The writer answers before any UI and
//! without taking the instance lock.
//!
//! The content is sensitive: [`ResolvedEnv`] keeps the values as secrets and its `Debug`
//! form shows only the number of variables.

use std::collections::BTreeMap;
use std::fmt;
use std::io::{self, Write};

use secrecy::{ExposeSecret, SecretString};
use thiserror::Error;

use super::target::ProxyEnv;

/// The command-line flag of the writer.
pub const ENV_DUMP_FLAG: &str = "--print-env";

/// Exported as `1` by the reader for the login shell, so that rc files can skip slow or
/// interactive parts while the app resolves the environment.
pub const RESOLVING_ENV_VAR: &str = "KUBETARO_RESOLVING_ENV";

/// The variables of the resolved environment that change the identity of an exec
/// plugin, besides its own `env` (they feed the environment fingerprint).
pub const IDENTITY_ENV_VARS: [&str; 4] = [
    "AWS_PROFILE",
    "AWS_REGION",
    "CLOUDSDK_ACTIVE_CONFIG_NAME",
    "AZURE_CONFIG_DIR",
];

/// A dump that cannot be read.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum EnvDumpError {
    /// The marker is not 16 to 64 ASCII letters or digits.
    #[error("invalid environment dump marker")]
    InvalidMarker,
    /// No begin token in the output (the shell did not run the app).
    #[error("environment dump begin token not found")]
    BeginNotFound,
    /// No end token after the begin token (output cut).
    #[error("environment dump end token not found")]
    EndNotFound,
}

/// Whether `marker` is a valid dump marker.
pub fn is_valid_marker(marker: &str) -> bool {
    (16..=64).contains(&marker.len()) && marker.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

/// Writes the dump of `vars` between the tokens of `marker` (the `--print-env` side).
pub fn write_env_dump(
    out: &mut impl Write,
    marker: &str,
    vars: impl IntoIterator<Item = (String, String)>,
) -> io::Result<()> {
    if !is_valid_marker(marker) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid marker",
        ));
    }
    write!(out, "{marker}:begin\0")?;
    for (name, value) in vars {
        if name.is_empty() || name.contains('=') || name.contains('\0') || value.contains('\0') {
            continue;
        }
        write!(out, "{name}={value}\0")?;
    }
    write!(out, "{marker}:end\0")?;
    out.flush()
}

/// Reads a dump from the whole stdout of the login shell (the reader side).
pub fn parse_env_dump(stdout: &[u8], marker: &str) -> Result<ResolvedEnv, EnvDumpError> {
    if !is_valid_marker(marker) {
        return Err(EnvDumpError::InvalidMarker);
    }
    let begin = format!("{marker}:begin\0");
    let end = format!("{marker}:end\0");
    let start = find(stdout, begin.as_bytes()).ok_or(EnvDumpError::BeginNotFound)? + begin.len();
    let length = find(&stdout[start..], end.as_bytes()).ok_or(EnvDumpError::EndNotFound)?;
    let mut vars = BTreeMap::new();
    for entry in stdout[start..start + length].split(|byte| *byte == 0) {
        let Ok(entry) = std::str::from_utf8(entry) else {
            continue;
        };
        if let Some((name, value)) = entry.split_once('=')
            && !name.is_empty()
        {
            vars.insert(name.to_string(), SecretString::from(value.to_string()));
        }
    }
    Ok(ResolvedEnv { vars })
}

/// The first position of `needle` in `haystack`.
fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// The environment read from the login shell (or, on Windows and in tests, given
/// directly). Every value is a secret.
#[derive(Clone, Default)]
pub struct ResolvedEnv {
    vars: BTreeMap<String, SecretString>,
}

impl ResolvedEnv {
    /// An empty environment.
    pub fn empty() -> Self {
        ResolvedEnv::default()
    }

    /// An environment from `(name, value)` pairs (tests, Windows user environment). On
    /// Windows, where `Path` and `PATH` are one variable, the names are kept in capitals.
    pub fn from_pairs(pairs: impl IntoIterator<Item = (String, String)>) -> Self {
        ResolvedEnv {
            vars: pairs
                .into_iter()
                .map(|(name, value)| (known_name(name, cfg!(windows)), value.into()))
                .collect(),
        }
    }

    /// The value of `name`.
    pub fn get(&self, name: &str) -> Option<&SecretString> {
        self.vars.get(name)
    }

    /// The value of `name`, exposed: for building a child process environment or a
    /// fingerprint only, never for a log.
    pub fn expose(&self, name: &str) -> Option<&str> {
        self.get(name).map(|value| value.expose_secret())
    }

    /// Every `(name, value)` pair, exposed, for the environment of a child process.
    pub fn iter_exposed(&self) -> impl Iterator<Item = (&str, &str)> {
        self.vars
            .iter()
            .map(|(name, value)| (name.as_str(), value.expose_secret()))
    }

    /// The variable names (not secret).
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.vars.keys().map(String::as_str)
    }

    /// The number of variables.
    pub fn len(&self) -> usize {
        self.vars.len()
    }

    /// Whether there is no variable.
    pub fn is_empty(&self) -> bool {
        self.vars.is_empty()
    }

    /// The proxy variables.
    pub fn proxy_env(&self) -> ProxyEnv {
        ProxyEnv::from_lookup(|name| self.expose(name).map(str::to_string))
    }
}

/// The name a variable is kept under: in capitals where the system ignores the case.
fn known_name(name: String, any_case: bool) -> String {
    if any_case {
        name.to_ascii_uppercase()
    } else {
        name
    }
}

impl fmt::Debug for ResolvedEnv {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ResolvedEnv")
            .field("vars", &self.vars.len())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MARKER: &str = "0123456789abcdef0123456789abcdef";

    /// Windows calls it `Path`: a lookup of `PATH` finds it there, and only there.
    #[test]
    fn names_are_in_capitals_where_the_system_ignores_the_case() {
        assert_eq!(known_name("Path".to_string(), true), "PATH");
        assert_eq!(known_name("Path".to_string(), false), "Path");
        let env = ResolvedEnv::from_pairs([("Path".to_string(), "x".to_string())]);
        assert_eq!(env.expose("PATH").is_some(), cfg!(windows));
    }

    #[test]
    fn dump_round_trips_through_rc_noise() {
        let mut out = b"Welcome to zsh\n".to_vec();
        write_env_dump(
            &mut out,
            MARKER,
            [
                ("PATH".to_string(), "/opt/bin:/usr/bin".to_string()),
                ("MULTI".to_string(), "line one\nline two".to_string()),
                (
                    "AWS_SECRET_ACCESS_KEY".to_string(),
                    "witness-secret".to_string(),
                ),
            ],
        )
        .unwrap();
        out.extend_from_slice(b"bye\n");
        let env = parse_env_dump(&out, MARKER).unwrap();
        assert_eq!(env.len(), 3);
        assert_eq!(env.expose("PATH"), Some("/opt/bin:/usr/bin"));
        assert_eq!(env.expose("MULTI"), Some("line one\nline two"));
        assert!(!format!("{env:?}").contains("witness"));
    }

    #[test]
    fn a_cut_dump_is_refused() {
        let mut out = Vec::new();
        write_env_dump(&mut out, MARKER, [("A".to_string(), "1".to_string())]).unwrap();
        out.truncate(out.len() - 3);
        assert_eq!(
            parse_env_dump(&out, MARKER).err(),
            Some(EnvDumpError::EndNotFound)
        );
        assert_eq!(
            parse_env_dump(b"noise", MARKER).err(),
            Some(EnvDumpError::BeginNotFound)
        );
        assert_eq!(
            parse_env_dump(b"", "short").err(),
            Some(EnvDumpError::InvalidMarker)
        );
    }
}
