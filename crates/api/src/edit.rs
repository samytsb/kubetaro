//! The edit of one object from its YAML tab: a JSON merge patch, checked by a dry run,
//! then sent once after the confirmation popup.
//!
//! # What the UI sends and receives
//!
//! 1. The YAML tab of the detail shows the object as the host read it
//!    ([`crate::Command::RequestYaml`], [`crate::Event::YamlReady`]). The host keeps
//!    that read (the object with its strings as the server sent them) until the tab is
//!    read again, another object opens or the detail closes; the UI keeps only the
//!    text. A draft must come from the last read: its resourceVersion is checked.
//! 2. "Vérifier…" sends [`crate::Command::ReviewEdit`] with the edited text, an
//!    [`EditDraft`]. The host parses it, refuses a changed `apiVersion`, `kind`,
//!    `metadata.name`, `metadata.namespace`, `metadata.uid` or
//!    `metadata.resourceVersion`, and computes the JSON merge patch between the object
//!    as the tab showed it and the draft. A draft that changes nothing, or that cannot
//!    be sent as it is, is answered with [`crate::Event::EditRejected`] and nothing is
//!    sent: `edit.no_change`, `edit.invalid_yaml` (with `line` and `column` when
//!    known), `edit.identity_changed` (`json_path`), `edit.lossy_list` (`json_path`: a
//!    list that holds text the tab shows cleaned), `edit.not_read` (the host holds no
//!    read of the object), `detail.too_large`.
//! 3. Otherwise the host sends the patch once as a dry run
//!    (`PATCH …?dryRun=All&fieldValidation=Strict`): the API server validates it and
//!    changes nothing. A refusal comes back as [`crate::Event::EditRejected`] with the
//!    server causes ([`EditCause`]); the draft stays in the editor.
//! 4. A dry run the server accepts opens the popup:
//!    [`crate::Event::ConfirmationRequired`] with [`crate::ProtectedAction::Edit`] and
//!    [`EditFacts`] (the real kind, the uid and resourceVersion the patch carries, and
//!    the changed paths with their values before and after, masked under `data` and
//!    `stringData` of a Secret).
//! 5. "Appliquer" sends [`crate::Command::ConfirmProtectedAction`]: the host sends the
//!    one `PATCH` (`fieldValidation=Strict`) and answers [`crate::Event::EditApplied`]
//!    or [`crate::Event::EditFailed`] (`edit.conflict`: the object changed since it was
//!    read, keep the draft and reload; `edit.forbidden` with the `kubectl auth can-i
//!    patch` command; `edit.not_found`; `edit.invalid` with the causes; `edit.failed`;
//!    `edit.no_answer`: it may have been applied).
//!
//! The gates of a review are those of a delete, answered with
//! [`crate::Event::ActionUnavailable`]: `protected.identity_unconfirmed`,
//! `protected.offline`, `protected.invalid_target`. A new review, a request or
//! [`crate::Command::CancelProtectedAction`] forgets a dry run in flight: its answer
//! opens no popup.
//!
//! # Secrets
//!
//! A Secret can be edited like any object: its YAML tab holds its `data` (base64) once
//! read in full. The draft, the patch and the server messages of a Secret edit are
//! never logged, stored, recorded, put in the diagnostic report or the engine state,
//! nor given to the assistant: [`EditDraft`] shows its length only in `Debug`, the
//! changes under `data` and `stringData` carry no value, and the server messages of a
//! Secret edit are dropped (its causes keep their field and reason).

use std::fmt;

use serde::{Deserialize, Serialize};

/// Largest draft the host reads, in bytes (an object is at most about 1.5 MiB in etcd;
/// a larger draft is refused with `detail.too_large`).
pub const MAX_DRAFT_BYTES: usize = 3 * 1024 * 1024;

/// Most changed paths an [`EditFacts`] lists ([`EditFacts::more`] counts the others).
pub const MAX_EDIT_CHANGES: usize = 50;

/// Longest value shown before or after a change, in characters (then "…"). Two longer ones
/// that begin the same start with "…", shortly before what differs.
pub const MAX_CHANGE_VALUE_CHARS: usize = 120;

/// Most server causes an answer keeps.
pub const MAX_EDIT_CAUSES: usize = 20;

/// The edited YAML of one object, as the user typed it. It may hold the values of a
/// Secret: its `Debug` form shows its length only, so that a log line never carries the
/// text. Never stored, never given to the assistant.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EditDraft(String);

impl EditDraft {
    /// Wraps the text of the editor.
    pub fn new(text: String) -> Self {
        EditDraft(text)
    }

    /// The text.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The length of the text in bytes.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether the text is empty.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for EditDraft {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "EditDraft({} bytes)", self.0.len())
    }
}

/// What the popup of an edit shows besides the common recap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditFacts {
    /// The real Kubernetes kind name (`Deployment`), never [`crate::Kind::as_str`].
    pub kind_name: String,
    /// The uid the patch carries: a newer object of the same name is never changed (the
    /// API server refuses an update whose uid differs).
    pub uid: String,
    /// The `metadata.resourceVersion` the patch carries: the object read. Someone who
    /// changed it since makes the PATCH fail with 409 (`edit.conflict`).
    pub resource_version: String,
    /// The changed paths, in the order of the object, at most [`MAX_EDIT_CHANGES`].
    pub changes: Vec<EditChange>,
    /// How many changed paths are not listed.
    #[serde(default)]
    pub more: u32,
}

/// One changed path of an edit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditChange {
    /// The path in the object: `spec.replicas`,
    /// `metadata.labels["app.kubernetes.io/name"]`; a list is one path (a merge patch
    /// replaces whole lists).
    pub path: String,
    /// Added, removed or changed.
    pub kind: EditChangeKind,
    /// The value before, as compact JSON on one line, display-safe, cut at
    /// [`MAX_CHANGE_VALUE_CHARS`] characters; `None` when added, or masked.
    pub before: Option<String>,
    /// The value after, the same way; `None` when removed, or masked.
    pub after: Option<String>,
    /// A path under `data` or `stringData` of a Secret: its values are never shown.
    #[serde(default)]
    pub masked: bool,
}

/// What a change does to its path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EditChangeKind {
    /// The path is new.
    Added,
    /// The path goes.
    Removed,
    /// The value changes.
    Changed,
}

/// One cause of a refused edit, from `details.causes` of the server's `Status` (a 400
/// or a 422): display-safe, each text cut at 300 characters. The message of a cause of
/// a Secret edit is dropped (it may quote a value).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditCause {
    /// The field, as the server names it (`spec.replicas`).
    #[serde(default)]
    pub field: Option<String>,
    /// The reason (`FieldValueInvalid`).
    #[serde(default)]
    pub reason: Option<String>,
    /// The message; `None` for a Secret edit.
    #[serde(default)]
    pub message: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_draft_never_shows_its_text_in_debug() {
        let text = "data:\n  password: aHVudGVyMg==\n";
        let draft = EditDraft::new(text.to_string());
        let debug = format!("{draft:?}");
        assert_eq!(debug, format!("EditDraft({} bytes)", text.len()));
        assert!(!debug.contains("aHVudGVyMg"));
        assert_eq!(draft.len(), text.len());
        assert!(!draft.is_empty());
        // The wire form is the plain text (the UI sends it to the host).
        let json = serde_json::to_string(&draft).unwrap_or_default();
        assert!(json.contains("aHVudGVyMg=="), "{json}");
        let back: EditDraft = serde_json::from_str(&json).unwrap_or_default();
        assert_eq!(back, draft);
    }
}
