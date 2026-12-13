//! The values of one Secret, shown to the user on request ("Afficher les valeurs").
//!
//! # What the UI sends and receives
//!
//! 1. The UI sends [`crate::Command::ShowSecretValues`] for the Secret open in the
//!    detail. There is no confirmation: the host checks that the Secret is the one open
//!    in the detail ([`is_readable`] and the open detail, else
//!    `protected.invalid_target`) and that it is connected (else `protected.offline`),
//!    then sends ONE `GET` of that Secret in full (`Accept: application/json`).
//! 2. The host answers [`crate::Event::SecretValuesShown`] with every key of `data`,
//!    sorted by key, each a [`SecretValue`], or [`crate::Event::SecretValuesFailed`]
//!    (`reveal.forbidden` with the `kubectl auth can-i get secrets` command and the
//!    user, `reveal.secret_absent`, `reveal.too_large`, `reveal.invalid_answer`,
//!    `protected.offline`, `protected.invalid_target`, or a transport code).
//! 3. The values go away with [`crate::Event::SecretValuesHidden`] and its
//!    [`HideReason`]: [`crate::Command::HideSecretValues`] ("Masquer"), another object
//!    or no object in the detail, a new `resourceVersion` or a delete of the Secret,
//!    the end of the connection.
//!
//! # The values
//!
//! A [`RevealedValue`] is held in a zeroizing [`secrecy::SecretString`], its `Debug`
//! form never shows it, and its JSON form carries only its encoding (an event written
//! to disk never holds the value; read back, it holds an empty value). The values go
//! only to the UI: never to an engine state, the store, a log, the diagnostic report or
//! the assistant. On macOS, "Copier" in the UI marks the copy
//! [`MACOS_CONCEALED_PASTEBOARD_TYPE`] and clears the clipboard after
//! [`CLIPBOARD_CLEAR_MS`] when the clipboard change count did not move, and when the app
//! quits. Elsewhere the copy is a plain one inside the webview, and nothing clears it.

use std::fmt;
use std::sync::Arc;

use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::key::{Kind, ObjectKey};

/// How long a copied value stays in the clipboard before the UI clears it.
pub const CLIPBOARD_CLEAR_MS: i64 = 30_000;

/// The macOS pasteboard type that asks clipboard history managers to ignore a copied
/// value.
pub const MACOS_CONCEALED_PASTEBOARD_TYPE: &str = "org.nspasteboard.ConcealedType";

/// How a Secret value is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RevealedEncoding {
    /// The value is UTF-8 text, shown as is.
    Text,
    /// The value is not UTF-8: it is shown as its base64 form, labelled "base64".
    Base64,
}

/// A Secret value, held while it is shown.
///
/// The text sits in one zeroizing [`SecretString`] shared by every clone (an `Arc`): it
/// is wiped when the last clone is dropped. `Debug` shows the encoding only. The JSON
/// form carries the encoding only, never the value; a value read back from JSON is
/// empty.
#[derive(Clone)]
pub struct RevealedValue {
    encoding: RevealedEncoding,
    secret: Arc<SecretString>,
}

impl RevealedValue {
    /// Wraps a value read by the core.
    pub fn new(encoding: RevealedEncoding, secret: SecretString) -> Self {
        RevealedValue {
            encoding,
            secret: Arc::new(secret),
        }
    }

    /// How to show it.
    pub fn encoding(&self) -> RevealedEncoding {
        self.encoding
    }

    /// The text to show: the value, or its base64 form for
    /// [`RevealedEncoding::Base64`]. Only for the values view and the "Copier" action.
    pub fn expose(&self) -> &str {
        self.secret.expose_secret()
    }

    /// Whether the value is empty (also a value read back from JSON).
    pub fn is_empty(&self) -> bool {
        self.expose().is_empty()
    }
}

impl fmt::Debug for RevealedValue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RevealedValue")
            .field("encoding", &self.encoding)
            .field("value", &"[hidden]")
            .finish()
    }
}

impl PartialEq for RevealedValue {
    fn eq(&self, other: &Self) -> bool {
        self.encoding == other.encoding && self.expose() == other.expose()
    }
}

impl Eq for RevealedValue {}

/// The JSON form: the encoding only.
#[derive(Serialize, Deserialize)]
struct RevealedValueJson {
    encoding: RevealedEncoding,
}

impl Serialize for RevealedValue {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        RevealedValueJson {
            encoding: self.encoding,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for RevealedValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let json = RevealedValueJson::deserialize(deserializer)?;
        Ok(RevealedValue::new(json.encoding, SecretString::from("")))
    }
}

/// One key of a Secret and its value. `Debug`: `SecretValue { key: "password", value:
/// RevealedValue { encoding: Text, value: "[hidden]" } }`; JSON:
/// `{"key":"password","value":{"encoding":"text"}}` (read back, the value is empty).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretValue {
    /// The key name (not secret: the key list already shows it).
    pub key: String,
    /// The value.
    pub value: RevealedValue,
}

/// Why the values shown went away.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HideReason {
    /// The UI asked ([`crate::Command::HideSecretValues`]: "Masquer").
    Asked,
    /// The detail was closed or another object was opened.
    Navigation,
    /// The Secret changed (another `resourceVersion`) or was deleted.
    Changed,
    /// The connection ended (lost, or the state was rebuilt).
    SessionEnded,
}

/// Whether the values of `key` can be asked for: kind Secret, and a namespace and a
/// name that are both Kubernetes names (lower-case letters, digits, `-` and `.`, 1 to
/// 253 bytes, not `.` nor `..`). Anything else could turn the `GET` of one Secret into
/// another request (an empty name would list every Secret of the namespace).
pub fn is_readable(key: &ObjectKey) -> bool {
    key.kind == Kind::Secret
        && key.namespace.as_deref().is_some_and(is_kubernetes_name)
        && is_kubernetes_name(&key.name)
}

/// A Kubernetes object name or namespace that can go in a URL path as is.
fn is_kubernetes_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 253
        && name != "."
        && name != ".."
        && name.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-' || byte == b'.'
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const WITNESS: &str = "kd-witness-revealed";

    #[test]
    fn a_revealed_value_never_reaches_debug_or_json() {
        let value = RevealedValue::new(RevealedEncoding::Text, SecretString::from(WITNESS));
        assert_eq!(value.expose(), WITNESS);
        assert!(!format!("{value:?}").contains(WITNESS));
        let json = serde_json::to_string(&value).unwrap_or_default();
        assert_eq!(json, r#"{"encoding":"text"}"#);
        let back: RevealedValue = serde_json::from_str(&json).unwrap_or_else(|_| value.clone());
        assert!(back.is_empty());
        assert_eq!(back.encoding(), RevealedEncoding::Text);
        let clone = value.clone();
        assert_eq!(clone, value);
        let pair = SecretValue {
            key: "password".to_string(),
            value,
        };
        let debug = format!("{pair:?}");
        assert!(
            debug.contains("password") && debug.contains("[hidden]"),
            "{debug}"
        );
        assert!(!debug.contains(WITNESS), "{debug}");
        let json = serde_json::to_string(&pair).unwrap_or_default();
        assert_eq!(json, r#"{"key":"password","value":{"encoding":"text"}}"#);
    }

    #[test]
    fn only_a_secret_with_two_kubernetes_names_is_readable() {
        assert!(is_readable(&ObjectKey::namespaced(
            Kind::Secret,
            "payments",
            "db-creds.v2"
        )));
        let long = "a".repeat(253);
        assert!(is_readable(&ObjectKey::namespaced(
            Kind::Secret,
            "ns",
            &long
        )));
        for (namespace, name) in [
            ("payments", ""),
            ("", "db"),
            ("payments", "."),
            ("payments", ".."),
            ("..", "db"),
            ("payments", "a/b"),
            ("payments", "A"),
            ("payments", "x?watch=1"),
            ("payments", "db%2F"),
            ("payments", "db "),
        ] {
            assert!(
                !is_readable(&ObjectKey::namespaced(Kind::Secret, namespace, name)),
                "{namespace}/{name}"
            );
        }
        let too_long = "a".repeat(254);
        assert!(!is_readable(&ObjectKey::namespaced(
            Kind::Secret,
            "ns",
            &too_long
        )));
        assert!(!is_readable(&ObjectKey::cluster(Kind::Secret, "db")));
        assert!(!is_readable(&ObjectKey::namespaced(
            Kind::ConfigMap,
            "payments",
            "db"
        )));
    }
}
