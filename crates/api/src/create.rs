//! The creation of objects from a text of YAML manifests: checked by a dry run each, listed
//! in one popup, then created one after the other.
//!
//! # What the UI sends and receives
//!
//! 1. "Vérifier…" sends [`crate::Command::ReviewCreate`] with the text, an
//!    [`crate::edit::EditDraft`]. The host reads every manifest (documents separated by
//!    `---`, the items of a `List`), finds its kind among the ones the cluster serves and
//!    its namespace (its own, else the one of the context, else `default`). When one
//!    cannot be created as written, nothing is sent and [`crate::Event::CreateRejected`]
//!    lists every problem.
//! 2. Otherwise the host sends each object once as a dry run
//!    (`POST …?dryRun=All&fieldValidation=Strict`), one at a time: the API server checks
//!    it and changes nothing. What it refuses comes back as
//!    [`crate::Event::CreateRejected`]; the text stays in the editor. An object whose
//!    Namespace is created by the same text cannot be checked: the popup says so.
//! 3. When all of them pass, [`crate::Event::CreateConfirmationRequired`] opens the popup
//!    with the objects ([`CreateConfirmation`]).
//! 4. "Créer" sends [`crate::Command::ConfirmCreate`]. The host sends one `POST` per
//!    object, one at a time, in the order of the popup, and stops at the first refusal.
//!    [`crate::Event::CreateFinished`] says what was created, what stopped it and what was
//!    not sent ([`CreateReport`]).
//!
//! [`crate::Command::CancelCreate`] forgets the check or the popup; while objects are
//! created, it stops before the next one. What is created stays.
//!
//! An object that exists already is refused (`create.exists`), never changed: only a `POST`
//! is sent.
//!
//! The gates are those of every protected action (`protected.identity_unconfirmed`,
//! `protected.offline`), also checked before each request.
//!
//! # Secrets
//!
//! The text may hold the values of a Secret: it is never logged, stored, put in the
//! diagnostic report nor given to the assistant, and the popup shows names only. The
//! messages of the server about a Secret are dropped (it may quote a value).

use serde::{Deserialize, Serialize};

use crate::edit::EditCause;
use crate::{Code, Params};

/// Most objects one text creates (`create.too_many`).
pub const MAX_CREATE_OBJECTS: usize = 100;

/// One object to create, as the popup lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateObject {
    /// The Kubernetes kind (`Deployment`), never translated.
    pub kind_name: String,
    /// Its `apiVersion` (`apps/v1`).
    pub api_version: String,
    /// The namespace it goes to, `None` for a cluster-scoped kind.
    pub namespace: Option<String>,
    /// Its name; the start of it when the server ends it ([`CreateObject::generated`]).
    pub name: String,
    /// `metadata.generateName`: the server adds the end of the name.
    #[serde(default)]
    pub generated: bool,
    /// The line of the text its manifest starts at, from 1.
    pub line: u32,
    /// The dry run could not check it: its Namespace is created by the same text.
    #[serde(default)]
    pub unchecked: bool,
}

/// The objects of a text that name no namespace, and where they go.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DefaultedNamespace {
    /// The namespace of the context, or `default`.
    pub namespace: String,
    /// How many objects go there without naming it.
    pub objects: u32,
}

/// What the popup shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateConfirmation {
    /// Number of the request ([`crate::Command::ConfirmCreate`]).
    pub request: u64,
    /// The context they are created on.
    pub context: String,
    /// The identity they are created as.
    pub identity: String,
    /// The objects, in the order they are created: the Namespaces, the
    /// CustomResourceDefinitions, then the order of the text.
    pub objects: Vec<CreateObject>,
    /// The objects that name no namespace.
    pub defaulted: Option<DefaultedNamespace>,
}

/// What the host does with the objects of a text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CreateStep {
    /// The dry runs.
    Check,
    /// The creations.
    Create,
}

/// Where a check or a creation is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateProgress {
    /// Which one.
    pub step: CreateStep,
    /// The objects answered.
    pub done: u32,
    /// The objects to send.
    pub total: u32,
}

/// Why an object cannot be created, or was not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateProblem {
    /// The object, `None` when the text could not be read that far, or when the reason is
    /// not one of an object (the connection, the identity).
    pub object: Option<CreateObject>,
    /// The line of the text, from 1, when it is known.
    pub line: Option<u32>,
    /// Why (`create.*`, `edit.invalid_yaml`, `detail.too_large`, `protected.*`).
    pub code: Code,
    /// Its parameters: never a value of the text.
    pub params: Params,
    /// The causes the server gave.
    pub causes: Vec<EditCause>,
}

/// What became of every object of a confirmed text. An object is created, or the one that
/// stopped the rest, or not sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateReport {
    /// [`CreateConfirmation::request`].
    pub request: u64,
    /// The objects created, in order.
    pub created: Vec<CreateObject>,
    /// Why the rest was not created; `None` when everything was, or when the user stopped.
    pub stopped: Option<CreateProblem>,
    /// The objects not sent.
    pub not_sent: Vec<CreateObject>,
}

impl CreateReport {
    /// Whether every object was created.
    pub fn is_complete(&self) -> bool {
        self.stopped.is_none() && self.not_sent.is_empty()
    }
}
