//! Table rows published by the core.
//!
//! Rows carry data only. Formatting (relative ages, middle truncation, `1/2`) is done by
//! the UI.

use serde::{Deserialize, Serialize};

use crate::key::ObjectKey;
use crate::time::UnixMillis;

/// How bad the state of a row is. Used by the default sort (severity, then namespace,
/// then name): the default sort puts the highest severity first.
///
/// The derived order is the severity order: `Healthy < Unknown < Progressing < Warning < Failing`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// Everything is fine (Running and ready, Completed, Synced).
    Healthy,
    /// No status yet.
    Unknown,
    /// Starting or terminating (Pending, ContainerCreating, Init:0/1, Terminating).
    Progressing,
    /// Works, but needs attention (not ready, late sync).
    Warning,
    /// Failing (CrashLoopBackOff, Error, CreateContainerConfigError, Ready=False).
    Failing,
}

/// A ready count, shown as `ready/total`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ReadyCount {
    /// Number of ready containers.
    pub ready: u32,
    /// Number of containers counted (regular containers plus restartable init containers).
    pub total: u32,
}

/// One row of the Pods table: Name, Namespace, Ready, Status, Restarts, Node, Age.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PodRow {
    /// Key of the Pod.
    pub key: ObjectKey,
    /// Ready containers, shown as `1/2`.
    pub ready: ReadyCount,
    /// Status computed with the display logic of `kubectl get pods` (for example
    /// `Running`, `Init:1/2`, `CrashLoopBackOff`, `Terminating`). These words are
    /// Kubernetes reasons, shown as is and never translated.
    pub status: String,
    /// Severity derived from the status, used by the default sort.
    pub severity: Severity,
    /// Total restarts, as `kubectl get pods` counts them.
    pub restarts: u32,
    /// Time of the last restart (`lastState.terminated.finishedAt`), if any.
    pub last_restart_at: Option<UnixMillis>,
    /// Node name, if scheduled.
    pub node: Option<String>,
    /// `metadata.creationTimestamp`, the UI computes the Age from it.
    pub created_at: UnixMillis,
    /// The Pod was deleted while the order is frozen: the row stays, greyed, until reorder.
    pub deleted: bool,
}

/// Sync state of an ExternalSecret, the segments of the "ExternalSecrets state" bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EsoSyncState {
    /// `Ready=False`.
    Failing,
    /// `Ready=True` and now minus `refreshTime` is more than twice `refreshInterval`.
    /// Never used without an expected cadence (`refreshInterval: 0`).
    Late,
    /// Otherwise.
    Synced,
    /// No status yet.
    Unknown,
}

/// Reference from an ExternalSecret to its store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreRefRow {
    /// `SecretStore` or `ClusterSecretStore` (raw `kind` of `spec.secretStoreRef`).
    pub kind: String,
    /// Name of the store.
    pub name: String,
}

/// One row of the ExternalSecrets table: Name, Namespace, Store, State, Last success.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalSecretRow {
    /// Key of the ExternalSecret.
    pub key: ObjectKey,
    /// The store it reads from.
    pub store: StoreRefRow,
    /// Sync state.
    pub state: EsoSyncState,
    /// Severity derived from the state, used by the default sort.
    pub severity: Severity,
    /// `status.refreshTime`, the last successful sync; `None` shows "never".
    pub last_success_at: Option<UnixMillis>,
    /// `lastTransitionTime` of the `Ready` condition, when it is `False`: failing since.
    pub failing_since: Option<UnixMillis>,
    /// The ExternalSecret was deleted while the order is frozen.
    pub deleted: bool,
}
