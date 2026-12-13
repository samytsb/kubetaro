//! Protected actions: exec into a container, and the delete of one object.
//!
//! # What the UI sends and receives
//!
//! 1. The UI sends [`crate::Command::RequestProtectedAction`] with a
//!    [`ProtectedAction`]: `s` (exec, like k9s) on a Pod and one of its containers,
//!    with the language of the UI (for the lines the exec script prints), or
//!    "Supprimer…" (⌘⌫) on one object.
//! 2. The host answers either [`crate::Event::ConfirmationRequired`] with a
//!    [`ConfirmationRequest`] (the popup: context, namespace, object, action and the
//!    confirmed identity; for a delete, the real kind, the uid and the consequences in
//!    [`ConfirmationRequest::delete`]), or [`crate::Event::ActionUnavailable`] with
//!    the reason to show on the disabled action: `protected.identity_unconfirmed`,
//!    `protected.offline`, `protected.invalid_target`, `exec.kubectl_not_found` (with
//!    the command to copy), `delete.uid_unknown`.
//! 3. The user confirms in the popup with its action button ("Supprimer", "Ouvrir le
//!    shell"; "Annuler" has the focus, so Enter alone never confirms): the UI sends
//!    [`crate::Command::ConfirmProtectedAction`] with the request number, or
//!    [`crate::Command::CancelProtectedAction`]. The host runs the action only if the
//!    request is the pending one and nothing changed since the popup showed it (the
//!    same context and identity; for a delete the same object and uid), and if the
//!    action may still run. A request that is no longer pending is answered with
//!    [`crate::Event::ConfirmationRejected`] (`protected.request_stale`, the popup
//!    closes). A context, identity or object that changed since the popup showed it
//!    is answered with [`crate::Event::ActionUnavailable`] carrying
//!    `protected.request_stale`, and an action that may no longer run with
//!    [`crate::Event::ActionUnavailable`] and its reason.
//! 4. Then:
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
//! The values of a Secret are not a protected action: see [`crate::secret_values`].

use serde::{Deserialize, Serialize};

use crate::key::{Kind, ObjectKey};

/// A dangerous action of v0.1: it always asks for a confirmation in a popup.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ProtectedAction {
    /// Delete one object ("Supprimer…", ⌘⌫): once confirmed in the popup, one
    /// `DELETE` of that object on its own path, with `propagationPolicy: Background`
    /// and the uid the popup showed as precondition.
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
    /// The object the action is about (the Pod, the object to delete).
    pub fn object(&self) -> &ObjectKey {
        match self {
            ProtectedAction::Exec { pod, .. } => pod,
            ProtectedAction::Delete { object } => object,
        }
    }

    /// The namespace of that object.
    pub fn namespace(&self) -> Option<&str> {
        self.object().namespace.as_deref()
    }

    /// Whether the action targets the kind it needs (a Pod for an exec, any object but
    /// an owner known by its name only for a delete) and has a non-empty container or
    /// object name.
    pub fn has_valid_target(&self) -> bool {
        match self {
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

/// What the confirmation popup shows: the context, the namespace, the object and the
/// action, and the confirmed identity (for a delete, the real kind, the uid and the
/// consequences too).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfirmationRequest {
    /// Number of the request: send it back in
    /// [`crate::Command::ConfirmProtectedAction`].
    pub request: u64,
    /// The full context name.
    pub context: String,
    /// The namespace of the object.
    pub namespace: Option<String>,
    /// The object (the Pod, the object to delete).
    pub object: ObjectKey,
    /// The action.
    pub action: ProtectedAction,
    /// The user confirmed by SelfSubjectReview (the popup shows it).
    pub identity: String,
    /// What the popup of a delete adds: the real kind name, the uid sent as
    /// precondition, and the consequences. `None` for an exec (its JSON form is
    /// unchanged).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delete: Option<DeleteFacts>,
}

/// What the popup of a delete shows besides the common recap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteFacts {
    /// The real Kubernetes kind name (`Deployment`, `Namespace`), never
    /// [`Kind::as_str`] (which is `Resource` for a generic kind).
    pub kind_name: String,
    /// The uid the popup showed: the `DELETE` carries it as precondition, so a newer
    /// object of the same name is never deleted (the API server answers 409).
    pub uid: String,
    /// What else goes with the object, in display order.
    pub consequences: Vec<DeleteConsequence>,
}

/// One consequence of a delete the popup states plainly, in this display order.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actions_name_their_object_and_check_their_target() {
        let pod = ObjectKey::namespaced(Kind::Pod, "payments", "api-0");
        let exec = ProtectedAction::Exec {
            pod: pod.clone(),
            container: "app".to_string(),
            shell: ExecShellChoice::Settings,
            language: "en".to_string(),
        };
        assert_eq!(exec.object(), &pod);
        assert_eq!(exec.namespace(), Some("payments"));
        assert!(exec.has_valid_target());
        let json = serde_json::to_string(&exec).unwrap_or_default();
        assert!(json.contains(r#""action":"exec""#), "{json}");
        let no_container = ProtectedAction::Exec {
            pod: pod.clone(),
            container: String::new(),
            shell: ExecShellChoice::Settings,
            language: "en".to_string(),
        };
        assert!(!no_container.has_valid_target());
        let wrong = ProtectedAction::Exec {
            pod: ObjectKey::namespaced(Kind::Secret, "payments", "db"),
            container: "app".to_string(),
            shell: ExecShellChoice::Settings,
            language: "en".to_string(),
        };
        assert!(!wrong.has_valid_target());
        // There is no reveal any more: "Afficher les valeurs" is not a protected action.
        let reveal = r#"{"action":"reveal_key","secret":{"kind":"Secret","namespace":"payments","name":"db"},"key":"password"}"#;
        assert!(serde_json::from_str::<ProtectedAction>(reveal).is_err());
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
