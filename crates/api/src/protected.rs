//! Protected actions: "Révéler la clé X" of a Secret, exec into a container, and the
//! delete of one object.
//!
//! # What the UI sends and receives
//!
//! 1. The UI sends [`crate::Command::RequestProtectedAction`] with a
//!    [`ProtectedAction`]: "Reveal key X" in the key list of a Secret detail, `s`
//!    (exec, like k9s) on a Pod and one of its containers, with the language of the UI
//!    (for the lines the exec script prints), or "Supprimer…" (⌘⌫) on one object.
//! 2. The host answers either [`crate::Event::ConfirmationRequired`] with a
//!    [`ConfirmationRequest`] (the dialog: context, namespace, object, action, the
//!    confirmed identity, the name to type and the full name; for a delete, the uid
//!    and the consequences in [`ConfirmationRequest::delete`]), or
//!    [`crate::Event::ActionUnavailable`] with the reason to show on the disabled
//!    action: `protected.identity_unconfirmed`, `protected.offline`,
//!    `protected.invalid_target`, `exec.kubectl_not_found` (with the command to copy),
//!    `delete.uid_unknown`.
//! 3. The UI sends [`crate::Command::ConfirmProtectedAction`] with the text typed (the
//!    field refuses paste) or [`crate::Command::CancelProtectedAction`]. The host checks
//!    the text: an exact match of [`ConfirmationRequest::expected`]. A mismatch answers
//!    [`crate::Event::ConfirmationRejected`] and the dialog stays; the UI never decides.
//! 4. Then:
//!    - reveal: [`crate::Event::KeyRevealed`] with a [`RevealedValue`] and its
//!      `expires_at` (now + [`REVEAL_LIFETIME_MS`]), or [`crate::Event::RevealFailed`]
//!      (`reveal.forbidden` with the `kubectl auth can-i get secrets` command,
//!      `reveal.key_absent`, `reveal.secret_absent`, a transport code). The value is
//!      masked again by [`crate::Event::RevealHidden`]: after 30 s, on
//!      [`crate::Command::HideRevealed`], on any navigation of the detail, and when the
//!      UI says the window lost its focus (it sends `HideRevealed`);
//!    - exec: [`crate::Event::ExecLaunched`] (a terminal opened),
//!      [`crate::Event::ExecCopied`] (no terminal could be opened: the command went to
//!      the clipboard, or must be copied by the UI when `copied` is false),
//!      [`crate::Event::ExecUnavailable`] (`exec.kubectl_not_found`,
//!      `exec.invalid_argument`) or [`crate::Event::ExecFailed`] (`exec.script_failed`,
//!      `exec.launch_failed`);
//!    - delete: [`crate::Event::DeleteRequested`] (the API server accepted the one
//!      `DELETE`; the object then goes away through the watch, after its finalizers),
//!      or [`crate::Event::DeleteFailed`] (`delete.forbidden` with the `kubectl auth
//!      can-i delete` command, `delete.not_found`, `delete.conflict`: the uid shown is
//!      no longer the object's, `delete.failed`, `delete.no_answer`, a transport code).
//!      A delete sent cannot be cancelled.
//!
//! # The revealed value
//!
//! A [`RevealedValue`] lives only in the reveal view, for its lifetime: it is held in a
//! zeroizing [`secrecy::SecretString`], its `Debug` form never shows it, and
//! its JSON form carries only its encoding (an event written to disk never holds the
//! value; read back, it holds an empty value). It never goes into a tooltip, the chain,
//! the store, a log or the diagnostic report. "Copier" in the UI clears the clipboard
//! after [`CLIPBOARD_CLEAR_MS`] when the clipboard change count did not move, and when
//! the app quits; on macOS the copy is marked `org.nspasteboard.ConcealedType`.

use std::fmt;
use std::sync::Arc;

use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::key::{Kind, ObjectKey};

/// How long a revealed value stays shown (masked again after 30 s).
pub const REVEAL_LIFETIME_MS: i64 = 30_000;

/// How long a copied value stays in the clipboard before the UI clears it.
pub const CLIPBOARD_CLEAR_MS: i64 = 30_000;

/// The macOS pasteboard type that asks clipboard history managers to ignore a copied
/// value.
pub const MACOS_CONCEALED_PASTEBOARD_TYPE: &str = "org.nspasteboard.ConcealedType";

/// A dangerous action of v0.1: it always asks for the confirmation.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ProtectedAction {
    /// "Révéler la clé X" of a Secret (only from the key list of its detail).
    RevealKey {
        /// The Secret.
        secret: ObjectKey,
        /// The key name.
        key: String,
    },
    /// Delete one object ("Supprimer…", ⌘⌫): after the typed object name, one
    /// `DELETE` of that object on its own path, with `propagationPolicy: Background`
    /// and the uid the dialog showed as precondition.
    Delete {
        /// The object.
        object: ObjectKey,
    },
    /// Open a shell in a container, in the system terminal (`s`).
    Exec {
        /// The Pod.
        pod: ObjectKey,
        /// The container.
        container: String,
        /// Which shell.
        shell: ExecShellChoice,
        /// The language the UI shows when it asks, as a language code (`"en"`, `"fr"`,
        /// `"es"`, `"de"`, `"pt"`): the lines the exec script prints in the terminal
        /// (its header, the "no shell" hint, the prompt before it closes) are in this
        /// language. Empty or unknown (also absent from a JSON form): English. It
        /// changes nothing else: the command, its quoting and the confirmation are the
        /// same in every language.
        #[serde(default)]
        language: String,
    },
}

impl ProtectedAction {
    /// The object the action is about (the Secret, the Pod, the object to delete).
    pub fn object(&self) -> &ObjectKey {
        match self {
            ProtectedAction::RevealKey { secret, .. } => secret,
            ProtectedAction::Exec { pod, .. } => pod,
            ProtectedAction::Delete { object } => object,
        }
    }

    /// The namespace of that object.
    pub fn namespace(&self) -> Option<&str> {
        self.object().namespace.as_deref()
    }

    /// Whether the action targets the kind it needs (a Secret for a reveal, a Pod for
    /// an exec, any object but an owner known by its name only for a delete) and has a
    /// non-empty key, container or object name.
    pub fn has_valid_target(&self) -> bool {
        match self {
            ProtectedAction::RevealKey { secret, key } => {
                secret.kind == Kind::Secret && secret.namespace.is_some() && !key.is_empty()
            }
            ProtectedAction::Exec { pod, container, .. } => {
                pod.kind == Kind::Pod && pod.namespace.is_some() && !container.is_empty()
            }
            ProtectedAction::Delete { object } => {
                object.kind != Kind::Owner && !object.name.is_empty()
            }
        }
    }
}

/// The shell of an exec: `sh` by default, `bash`, or a `kubectl debug` template.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecShellChoice {
    /// The shell of the settings (`sh` when nothing is set).
    #[default]
    Settings,
    /// `sh`.
    Sh,
    /// `bash`.
    Bash,
    /// `kubectl debug` with the template of the settings, or
    /// `kubectl debug -it <pod> --image=busybox:1.36 --target=<container>` without one.
    KubectlDebug,
}

/// What the confirmation dialog shows: the context, the namespace, the object and the
/// action, the confirmed identity, the name to type and the full name (for a delete,
/// the uid and the consequences too).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfirmationRequest {
    /// Number of the request: send it back in
    /// [`crate::Command::ConfirmProtectedAction`].
    pub request: u64,
    /// The full context name.
    pub context: String,
    /// The short cluster name extracted by format (EKS: the segment after `cluster/`;
    /// GKE: the last field of `gke_<project>_<zone>_<cluster>`; eksctl: the part between
    /// `@` and the region; otherwise the cluster name of the kubeconfig).
    pub short_name: String,
    /// The name to type: [`ConfirmationRequest::short_name`], or the full context name
    /// when [`ConfirmationRequest::ambiguous`]; for a delete, the object name
    /// (`metadata.name`, never `ns/name`).
    pub expected: String,
    /// Another context of the kubeconfig has the same short name: the full name must be
    /// typed (without a known format and without a cluster name, the short name is
    /// already the full name). Always `false` for a delete.
    pub ambiguous: bool,
    /// The namespace of the object.
    pub namespace: Option<String>,
    /// The object (the Secret, the Pod, the object to delete).
    pub object: ObjectKey,
    /// The action.
    pub action: ProtectedAction,
    /// The user confirmed by SelfSubjectReview (the dialog shows it).
    pub identity: String,
    /// What the dialog of a delete adds: the real kind name, the uid sent as
    /// precondition, and the consequences. `None` for a reveal and an exec (their
    /// JSON form is unchanged).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delete: Option<DeleteFacts>,
}

/// What the dialog of a delete shows besides the common recap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteFacts {
    /// The real Kubernetes kind name (`Deployment`, `Namespace`), never
    /// [`Kind::as_str`] (which is `Resource` for a generic kind).
    pub kind_name: String,
    /// The uid the app showed: the `DELETE` carries it as precondition, so a newer
    /// object of the same name is never deleted (the API server answers 409).
    pub uid: String,
    /// What else goes with the object, in display order.
    pub consequences: Vec<DeleteConsequence>,
}

/// One consequence of a delete the dialog states plainly, in this display order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "consequence", rename_all = "snake_case")]
pub enum DeleteConsequence {
    /// The object is a core/v1 Namespace: everything in it goes.
    Namespace {
        /// The namespace.
        name: String,
    },
    /// The object is a CustomResourceDefinition: every object of its kind goes.
    Definition {
        /// The kind it defines (the CRD name when the kind is not discovered).
        kind: String,
    },
    /// The object has a controller ownerReference: its owner will probably create a
    /// new one in its place.
    Recreated {
        /// The kind of the controller.
        owner_kind: String,
        /// Its name.
        owner_name: String,
    },
    /// The object owns objects: they are deleted too, in the background.
    Dependents {
        /// How many the app holds, when it knows some; `None` for a controller kind
        /// whose dependents the app does not hold.
        known: Option<u32>,
    },
}

/// Why a revealed value was masked again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HideReason {
    /// [`REVEAL_LIFETIME_MS`] went by.
    Expired,
    /// The UI asked ([`crate::Command::HideRevealed`]: "Masquer", the window lost its
    /// focus).
    Asked,
    /// The detail was closed or another object was opened.
    Navigation,
}

/// How a revealed value is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RevealedEncoding {
    /// The value is UTF-8 text, shown as is.
    Text,
    /// The value is not UTF-8: it is shown as its base64 form, labelled "base64".
    Base64,
}

/// A revealed Secret value, held for the short time it is shown.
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
    /// [`RevealedEncoding::Base64`]. Only for the reveal view and the "Copier" action.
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
    }

    #[test]
    fn actions_name_their_object_and_check_their_target() {
        let secret = ObjectKey::namespaced(Kind::Secret, "payments", "db");
        let reveal = ProtectedAction::RevealKey {
            secret: secret.clone(),
            key: "password".to_string(),
        };
        assert_eq!(reveal.object(), &secret);
        assert_eq!(reveal.namespace(), Some("payments"));
        assert!(reveal.has_valid_target());
        let wrong = ProtectedAction::RevealKey {
            secret: ObjectKey::namespaced(Kind::ConfigMap, "payments", "db"),
            key: "password".to_string(),
        };
        assert!(!wrong.has_valid_target());
        let exec = ProtectedAction::Exec {
            pod: ObjectKey::namespaced(Kind::Pod, "payments", "api-0"),
            container: String::new(),
            shell: ExecShellChoice::Settings,
            language: "en".to_string(),
        };
        assert!(!exec.has_valid_target());
        let json = serde_json::to_string(&reveal).unwrap_or_default();
        assert!(json.contains(r#""action":"reveal_key""#), "{json}");
        let namespace = ObjectKey::cluster(
            Kind::Resource(crate::ResourceId::of("", "namespaces")),
            "payments",
        );
        let delete = ProtectedAction::Delete {
            object: namespace.clone(),
        };
        assert_eq!(delete.object(), &namespace);
        assert_eq!(delete.namespace(), None);
        assert!(delete.has_valid_target());
        let json = serde_json::to_string(&delete).unwrap_or_default();
        assert!(json.contains(r#""action":"delete""#), "{json}");
        for invalid in [
            ObjectKey::namespaced(Kind::Owner, "payments", "api-7d9f8b6c5"),
            ObjectKey::namespaced(Kind::Pod, "payments", ""),
        ] {
            assert!(
                !ProtectedAction::Delete { object: invalid }.has_valid_target(),
                "an owner known by its name only, or no name"
            );
        }
    }
}
