//! The kubeconfig file format, as read by serde-saphyr (one file, before merging).
//!
//! Every field is optional here: kubectl accepts files with missing sections, and the
//! checks (a context needs a cluster and a user, a server URL, ...) happen when a
//! context is resolved, with a precise location. Unknown fields (`extensions`,
//! `preferences`, future fields) are ignored, like kubectl.
//!
//! Values that may be secrets are read straight into [`SecretField`]; `password` and the
//! `auth-provider` configuration are skipped with [`IgnoredAny`] so that they are never
//! kept in memory.

use std::fmt;

use secrecy::SecretString;
use secrecy::zeroize::Zeroizing;
use serde::de::{Deserializer, IgnoredAny, Visitor};
use serde::{Deserialize, de};

/// One kubeconfig file.
#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub(super) struct RawFile {
    /// `current-context`.
    #[serde(rename = "current-context")]
    pub(super) current_context: Option<String>,
    /// `clusters`.
    pub(super) clusters: Option<Vec<RawNamedCluster>>,
    /// `contexts`.
    pub(super) contexts: Option<Vec<RawNamedContext>>,
    /// `users`.
    pub(super) users: Option<Vec<RawNamedUser>>,
}

/// An item of `clusters`.
#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub(super) struct RawNamedCluster {
    pub(super) name: Option<String>,
    pub(super) cluster: Option<RawCluster>,
}

/// An item of `contexts`.
#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub(super) struct RawNamedContext {
    pub(super) name: Option<String>,
    pub(super) context: Option<RawContext>,
}

/// An item of `users`.
#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub(super) struct RawNamedUser {
    pub(super) name: Option<String>,
    pub(super) user: Option<RawUser>,
}

/// The `cluster` object.
#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub(super) struct RawCluster {
    /// The server URL. It may hold user information (refused at resolution), so it is
    /// never printed: the raw types have no `Debug`.
    pub(super) server: Option<String>,
    pub(super) certificate_authority: Option<String>,
    pub(super) certificate_authority_data: Option<String>,
    pub(super) insecure_skip_tls_verify: Option<bool>,
    pub(super) tls_server_name: Option<String>,
    /// May hold proxy credentials.
    pub(super) proxy_url: Option<SecretField>,
}

/// The `context` object.
#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub(super) struct RawContext {
    pub(super) cluster: Option<String>,
    pub(super) user: Option<String>,
    pub(super) namespace: Option<String>,
}

/// The `user` object.
#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub(super) struct RawUser {
    pub(super) client_certificate: Option<String>,
    pub(super) client_certificate_data: Option<SecretField>,
    pub(super) client_key: Option<String>,
    pub(super) client_key_data: Option<SecretField>,
    pub(super) token: Option<SecretField>,
    #[serde(rename = "tokenFile")]
    pub(super) token_file: Option<String>,
    pub(super) username: Option<IgnoredAny>,
    /// Skipped without being allocated: only its presence matters.
    pub(super) password: Option<IgnoredAny>,
    pub(super) auth_provider: Option<RawAuthProvider>,
    pub(super) exec: Option<RawExec>,
    /// Impersonation (`as`, `as-uid`, `as-groups`, `as-user-extra`): only the presence.
    #[serde(rename = "as")]
    pub(super) impersonate: Option<IgnoredAny>,
    pub(super) as_uid: Option<IgnoredAny>,
    pub(super) as_groups: Option<IgnoredAny>,
    pub(super) as_user_extra: Option<IgnoredAny>,
}

impl RawUser {
    /// Whether any impersonation field is set.
    pub(super) fn impersonates(&self) -> bool {
        self.impersonate.is_some()
            || self.as_uid.is_some()
            || self.as_groups.is_some()
            || self.as_user_extra.is_some()
    }
}

/// The `auth-provider` object. Its `config` holds tokens and is skipped.
#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub(super) struct RawAuthProvider {
    pub(super) name: Option<String>,
    pub(super) config: Option<IgnoredAny>,
}

/// The `exec` object.
#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct RawExec {
    pub(super) api_version: Option<String>,
    pub(super) command: Option<String>,
    pub(super) args: Option<Vec<SecretField>>,
    pub(super) env: Option<Vec<RawExecEnv>>,
    pub(super) install_hint: Option<String>,
    pub(super) provide_cluster_info: Option<bool>,
    pub(super) interactive_mode: Option<String>,
}

/// An item of `exec.env`.
#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub(super) struct RawExecEnv {
    pub(super) name: Option<String>,
    pub(super) value: Option<SecretField>,
}

/// A string value that may be a secret: deserialized straight into a [`SecretString`].
#[derive(Clone)]
pub(super) struct SecretField(pub(super) SecretString);

impl<'de> Deserialize<'de> for SecretField {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_str(SecretVisitor)
    }
}

/// Builds a [`SecretField`] from a YAML string scalar.
struct SecretVisitor;

impl<'de> Visitor<'de> for SecretVisitor {
    type Value = SecretField;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a string")
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<SecretField, E> {
        Ok(SecretField(SecretString::from(value)))
    }

    fn visit_string<E: de::Error>(self, value: String) -> Result<SecretField, E> {
        // The owned copy is wiped once the secret holds its own copy.
        let value = Zeroizing::new(value);
        Ok(SecretField(SecretString::from(value.as_str())))
    }
}

/// Parses one kubeconfig file. On failure, returns where the error is (a path such as
/// `users[2].user.exec`, or a line and column), never the error message itself: the
/// messages of serde and serde-saphyr can quote the input.
///
/// The parse is as lenient as kubectl (which reads files with a non-strict YAML parser):
/// a key written twice in one mapping keeps its last value, only the first YAML document
/// is read (anything after a second `---` or after `...` is ignored), and an empty or
/// `null` document is an empty config.
pub(super) fn parse(bytes: &[u8]) -> Result<RawFile, Option<String>> {
    let bytes = first_document(bytes);
    if is_blank(bytes) {
        // kubectl accepts an empty file as an empty config.
        return Ok(RawFile::default());
    }
    // `Options` is non-exhaustive: start from the defaults and change one field.
    let mut options = serde_saphyr::Options::default();
    options.duplicate_keys = serde_saphyr::DuplicateKeyPolicy::LastWins;
    let mut failed_at: Option<String> = None;
    let result =
        serde_saphyr::with_deserializer_from_slice_with_options(bytes, options, |deserializer| {
            // `Option` so that a `null` (or `~`, or a bare `---`) document is accepted.
            serde_path_to_error::deserialize::<_, Option<RawFile>>(deserializer).map_err(|error| {
                failed_at = Some(error.path().to_string());
                error.into_inner()
            })
        });
    match result {
        Ok(file) => Ok(file.unwrap_or_default()),
        Err(error) => {
            let path = failed_at.filter(|path| path != ".");
            Err(path.or_else(|| {
                error
                    .location()
                    .map(|at| format!("line {}, column {}", at.line(), at.column()))
            }))
        }
    }
}

/// The first YAML document of `bytes`: the input cut before the second document start
/// marker (`---`) or before the first document end marker (`...`).
///
/// A marker only counts at the start of a line, followed by a space, a tab or the end
/// of the line. YAML forbids such a line inside any scalar, so cutting the text there
/// never splits a value.
fn first_document(bytes: &[u8]) -> &[u8] {
    const BYTE_ORDER_MARK: &[u8] = "\u{feff}".as_bytes();
    // Whether a `---` already opened the first document.
    let mut started = false;
    // Whether the first document already has content (a value, not only comments).
    let mut has_content = false;
    let mut line_start = 0;
    for line in bytes.split_inclusive(|byte| *byte == b'\n') {
        let start = line_start;
        line_start += line.len();
        let text = if start == 0 {
            line.strip_prefix(BYTE_ORDER_MARK).unwrap_or(line)
        } else {
            line
        };
        if let Some(rest) = after_marker(text, b"---") {
            if started || has_content {
                return &bytes[..start];
            }
            started = true;
            // `--- {clusters: []}` holds content on the marker line itself.
            has_content = !is_blank(rest);
            continue;
        }
        if after_marker(text, b"...").is_some() {
            return &bytes[..start];
        }
        // A `%YAML` or `%TAG` directive before the first `---` is not content.
        let directive = !started && text.starts_with(b"%");
        if !directive && !is_blank(text) {
            has_content = true;
        }
    }
    bytes
}

/// The rest of `line` when it starts with the document `marker` (`---` or `...`).
fn after_marker<'a>(line: &'a [u8], marker: &[u8]) -> Option<&'a [u8]> {
    let rest = line.strip_prefix(marker)?;
    match rest.first() {
        None | Some(b' ' | b'\t' | b'\r' | b'\n') => Some(rest),
        Some(_) => None,
    }
}

/// Whether a file holds only blank lines and comments.
fn is_blank(bytes: &[u8]) -> bool {
    bytes.split(|byte| *byte == b'\n').all(|line| {
        let line = line.trim_ascii();
        line.is_empty() || line.starts_with(b"#")
    })
}

#[cfg(test)]
mod tests {
    use secrecy::ExposeSecret;

    use super::*;

    #[test]
    fn blank_and_comment_only_files_are_empty_configs() {
        for input in ["", "\n  \n", "# only a comment\n\n# another\n"] {
            let file = parse(input.as_bytes())
                .ok()
                .unwrap_or_else(|| panic!("{input:?}"));
            assert!(file.clusters.is_none() && file.current_context.is_none());
        }
    }

    #[test]
    fn unknown_fields_and_null_sections_are_accepted() {
        let input = "apiVersion: v1\nkind: Config\npreferences: {}\nclusters: null\nusers:\n- name: u\n  user:\n    token: abc\n    extensions: [{name: x, extension: {a: 1}}]\n";
        let file = parse(input.as_bytes()).ok().unwrap_or_default();
        assert!(file.clusters.is_none());
        let users = file.users.unwrap_or_default();
        let token = users[0].user.as_ref().and_then(|user| user.token.clone());
        assert_eq!(
            token.map(|t| t.0.expose_secret().to_string()).as_deref(),
            Some("abc")
        );
    }

    #[test]
    fn numeric_looking_tokens_stay_strings() {
        let input = "users:\n- name: u\n  user:\n    token: 012345\n";
        let file = parse(input.as_bytes()).ok().unwrap_or_default();
        let users = file.users.unwrap_or_default();
        let token = users[0].user.as_ref().and_then(|user| user.token.clone());
        assert_eq!(
            token.map(|t| t.0.expose_secret().to_string()).as_deref(),
            Some("012345")
        );
    }

    #[test]
    fn errors_give_a_location_and_no_text() {
        let input = "users:\n- name: u\n  user:\n    exec:\n      args: {witness-secret: 1}\n";
        let location = parse(input.as_bytes()).err().flatten();
        assert_eq!(location.as_deref(), Some("users[0].user.exec.args"));

        let syntax = "clusters: [witness-secret\n";
        let location = parse(syntax.as_bytes()).err().flatten().unwrap_or_default();
        assert!(!location.contains("witness"), "{location}");
    }

    /// The token of the first user, as plain text.
    fn first_token(file: &RawFile) -> Option<String> {
        let users = file.users.as_ref()?;
        let token = users.first()?.user.as_ref()?.token.as_ref()?;
        Some(token.0.expose_secret().to_string())
    }

    #[test]
    fn a_key_written_twice_keeps_its_last_value() {
        let input = "users:\n- name: u\n  user:\n    token: first\n    token: last\n";
        let file = parse(input.as_bytes()).ok().unwrap_or_default();
        assert_eq!(first_token(&file).as_deref(), Some("last"));
    }

    #[test]
    fn only_the_first_document_is_read() {
        for input in [
            "users:\n- name: u\n  user: {token: abc}\n---\n",
            "---\nusers:\n- name: u\n  user: {token: abc}\n---\nnot: [valid\n",
            "%YAML 1.2\n---\nusers:\n- name: u\n  user: {token: abc}\n...\n---\nx: 1\n",
            "--- {users: [{name: u, user: {token: abc}}]}\n--- other\n",
        ] {
            let file = parse(input.as_bytes())
                .ok()
                .unwrap_or_else(|| panic!("{input:?}"));
            assert_eq!(first_token(&file).as_deref(), Some("abc"), "{input:?}");
        }
    }

    #[test]
    fn empty_and_null_documents_are_empty_configs() {
        for input in [
            "---\n",
            "---",
            "--- # comment\n",
            "null\n",
            "~\n",
            "---\nnull\n",
            "...\n",
            "---\n---\nusers: []\n",
        ] {
            let file = parse(input.as_bytes())
                .ok()
                .unwrap_or_else(|| panic!("{input:?}"));
            assert!(file.users.is_none() && file.clusters.is_none(), "{input:?}");
        }
    }

    #[test]
    fn a_marker_needs_a_line_start_and_a_separator() {
        assert!(after_marker(b"---\n", b"---").is_some());
        assert!(after_marker(b"--- x", b"---").is_some());
        assert!(after_marker(b"----", b"---").is_none());
        assert!(after_marker(b"---x", b"---").is_none());
        assert!(after_marker(b" ---", b"---").is_none());
        let input = b"users:\n- name: u\n  user:\n    token: |\n      ----\n";
        assert_eq!(first_document(input), input);
    }
}
