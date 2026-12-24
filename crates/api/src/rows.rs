//! Table rows published by the core.
//!
//! Rows carry data only. Formatting (relative ages, middle truncation, `1/2`) is done by
//! the UI.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::key::ObjectKey;
use crate::time::UnixMillis;
use crate::usage::Meters;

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

/// One row of the Pods table: Name, Namespace, Ready, Status, Restarts, CPU, Memory, Node,
/// Age.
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
    /// `metadata.labels`, read by the search ([`crate::search`]).
    #[serde(default, skip_serializing_if = "RowLabels::is_empty")]
    pub labels: RowLabels,
    /// The CPU and memory of its containers: used, asked for, allowed.
    #[serde(default, skip_serializing_if = "Meters::is_empty")]
    pub meters: Meters,
    /// The Pod was deleted while the order is frozen: the row stays, greyed, until reorder.
    pub deleted: bool,
}

/// The labels of a row (`metadata.labels`), sorted by key: metadata only, read by the
/// search of the lists ([`crate::search`]).
///
/// The pairs are shared: a copy of the row (the orders of a table, a published view)
/// copies a pointer, and the core hands its interned strings over without copying them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RowLabels(Arc<[(Arc<str>, Arc<str>)]>);

impl RowLabels {
    /// Labels from shared strings, sorted by key here.
    pub fn new(mut pairs: Vec<(Arc<str>, Arc<str>)>) -> RowLabels {
        pairs.sort();
        RowLabels(Arc::from(pairs))
    }

    /// Labels from `(key, value)` texts (tests and fixtures).
    pub fn from_pairs<'a>(pairs: impl IntoIterator<Item = (&'a str, &'a str)>) -> RowLabels {
        RowLabels::new(
            pairs
                .into_iter()
                .map(|(key, value)| (Arc::from(key), Arc::from(value)))
                .collect(),
        )
    }

    /// Whether there is no label.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The labels, in key order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.iter().map(|(key, value)| (&**key, &**value))
    }
}

impl Default for RowLabels {
    fn default() -> Self {
        RowLabels(Arc::from(Vec::new()))
    }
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

impl EsoSyncState {
    /// Every state.
    pub const ALL: [EsoSyncState; 4] = [
        EsoSyncState::Failing,
        EsoSyncState::Late,
        EsoSyncState::Synced,
        EsoSyncState::Unknown,
    ];

    /// The catalog-free name of the state (its serde form), read by the search of the
    /// ExternalSecrets table ([`crate::search`]).
    pub fn name(self) -> &'static str {
        match self {
            EsoSyncState::Failing => "failing",
            EsoSyncState::Late => "late",
            EsoSyncState::Synced => "synced",
            EsoSyncState::Unknown => "unknown",
        }
    }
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
    /// `metadata.labels`, read by the search ([`crate::search`]).
    #[serde(default, skip_serializing_if = "RowLabels::is_empty")]
    pub labels: RowLabels,
    /// The ExternalSecret was deleted while the order is frozen.
    pub deleted: bool,
}
