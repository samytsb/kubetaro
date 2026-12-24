//! The versions of a Deployment and its rollback, as `kubectl rollout history` and
//! `kubectl rollout undo` know them.
//!
//! A Deployment keeps one ReplicaSet for each version of its Pod template, numbered by the
//! `deployment.kubernetes.io/revision` annotation (`revisionHistoryLimit` of them, 10 when
//! it is not set).
//!
//! # What the UI receives
//!
//! While the detail of a Deployment is open, the host reads its ReplicaSets and sends
//! [`crate::Event::RolloutUpdated`] with a [`RolloutState`]: being read, the
//! [`RolloutHistory`], or why it cannot be read. It reads them again when the Deployment
//! changes. The UI asks for nothing.
//!
//! "Revenir à cette version…" sends [`crate::Command::RequestProtectedAction`] with
//! [`crate::ProtectedAction::Rollback`]. Its popup opens at once, then comes again with the
//! [`RollbackFacts`] the host has just read: the version, its images, and what changes in
//! the Pod template. The confirmed rollback puts back the Pod template of that version,
//! which makes a new version of it.

use serde::{Deserialize, Serialize};

use crate::codes::{Code, Params};
use crate::edit::EditChange;
use crate::time::UnixMillis;

/// Most versions a [`RolloutHistory`] lists; its `more` counts the older ones.
pub const MAX_REVISIONS: usize = 50;

/// The versions of the Deployment open in the detail.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum RolloutState {
    /// Its ReplicaSets are being read for the first time.
    Reading,
    /// They were read.
    Read {
        /// Its versions.
        history: RolloutHistory,
    },
    /// They cannot be read.
    Failed {
        /// Why (`write.forbidden` with the `kubectl auth can-i` command, a connection code).
        code: Code,
        /// Its parameters.
        #[serde(default)]
        params: Params,
    },
}

/// Every version a Deployment keeps.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RolloutHistory {
    /// The uid of the Deployment read.
    pub uid: String,
    /// `spec.paused`: a paused rollout cannot be rolled back.
    #[serde(default)]
    pub paused: bool,
    /// The versions, the newest first, at most [`MAX_REVISIONS`].
    pub revisions: Vec<RolloutRevision>,
    /// How many older versions are not listed.
    #[serde(default)]
    pub more: u32,
    /// Argo CD, when it manages the Deployment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub argo_cd: Option<ArgoTracking>,
}

/// Argo CD manages the object: it puts back what Git says.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ArgoTracking {
    /// The Application, when the object names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub application: Option<String>,
}

/// One version of a Deployment: one of its ReplicaSets.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RolloutRevision {
    /// Its number (`deployment.kubernetes.io/revision`).
    pub revision: u64,
    /// The name of its ReplicaSet.
    pub replica_set: String,
    /// When its ReplicaSet was created: when the version was first rolled out.
    pub created_at: UnixMillis,
    /// The images of its containers, in the order of the template, init containers last.
    pub images: Vec<String>,
    /// `kubernetes.io/change-cause`, when somebody wrote one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change_cause: Option<String>,
    /// Its Pods now.
    pub pods: u32,
    /// The ones that are ready.
    pub ready: u32,
    /// Whether it is the version the Deployment asks for now.
    #[serde(default)]
    pub current: bool,
    /// What going back to it changes in the Pod template: from the current version to this
    /// one. A path is the one of the template (`spec.containers[api].image`: an entry of a
    /// list is named by its `name`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<EditChange>,
    /// How many changes are not listed.
    #[serde(default)]
    pub more: u32,
}

/// What a rollback does, as the cluster said it when the popup opened.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RollbackFacts {
    /// The current version, when a ReplicaSet of the Deployment is it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<u64>,
    /// The version it goes back to.
    pub to: u64,
    /// The name of the ReplicaSet of that version.
    pub replica_set: String,
    /// When that ReplicaSet was created.
    pub created_at: UnixMillis,
    /// The images of that version.
    pub images: Vec<String>,
    /// What changes in the Pod template.
    pub changes: Vec<EditChange>,
    /// How many changes are not listed.
    #[serde(default)]
    pub more: u32,
    /// Argo CD, when it manages the Deployment: it would undo the rollback.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub argo_cd: Option<ArgoTracking>,
}
