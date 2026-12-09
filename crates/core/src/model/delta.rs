//! Deltas: the input of the engine, from the live watchers (and from recorded deltas in
//! the tests).

use std::fmt;

use kd_api::{Code, Kind, Scope, UnixMillis};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

/// What happened on a watch, after kube-runtime `watcher` events extended with
/// `Heartbeat`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeltaOp {
    /// The initial list (or a relist) starts.
    InitStarted,
    /// One object of the initial list.
    InitApplied,
    /// The initial list completed: the scope becomes live.
    InitDone,
    /// An object was added or modified.
    Applied,
    /// An object was deleted (its last known state is in `object`).
    Deleted,
    /// A sign of life without change (bookmark, resumed watch).
    Heartbeat,
    /// The watch failed; `error` carries the code.
    WatchError,
}

/// One delta from a watch.
///
/// `object` is the raw JSON of the object as the API server sent it. It is a transient
/// input: the engine decodes it at once into a compact model type and drops it. It is
/// never stored, never logged, and the `Debug` form shows only its length. For Secrets
/// and ConfigMaps it is always the metadata-only form (`PartialObjectMetadata`).
///
/// Recorded deltas are JSON Lines (one `Delta` per line), because the raw object needs
/// `serde_json` (YAML cannot carry a `RawValue`).
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Delta {
    /// Local monotonic sequence number: the only order (never `resourceVersion`).
    pub seq: u64,
    /// Reception time, wall clock.
    pub at_ms: UnixMillis,
    /// Kind of the watch.
    pub kind: Kind,
    /// Namespace of a per-namespace watch, `None` for a cluster-wide watch.
    #[serde(default)]
    pub namespace: Option<String>,
    /// What happened.
    pub op: DeltaOp,
    /// Raw object for `InitApplied`, `Applied` and `Deleted`.
    #[serde(default)]
    pub object: Option<Box<RawValue>>,
    /// Error code for `WatchError` (`watch.error`, `rbac.forbidden`).
    #[serde(default)]
    pub error: Option<Code>,
}

impl Delta {
    /// The scope of the watch that produced this delta.
    pub fn scope(&self) -> Scope {
        Scope {
            kind: self.kind,
            namespace: self.namespace.clone(),
        }
    }

    /// The raw object text, if any.
    pub fn object_json(&self) -> Option<&str> {
        self.object.as_deref().map(RawValue::get)
    }
}

impl PartialEq for Delta {
    fn eq(&self, other: &Self) -> bool {
        self.seq == other.seq
            && self.at_ms == other.at_ms
            && self.kind == other.kind
            && self.namespace == other.namespace
            && self.op == other.op
            && self.object_json() == other.object_json()
            && self.error == other.error
    }
}

impl fmt::Debug for Delta {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Delta")
            .field("seq", &self.seq)
            .field("at_ms", &self.at_ms)
            .field("kind", &self.kind)
            .field("namespace", &self.namespace)
            .field("op", &self.op)
            .field("object_len", &self.object_json().map(str::len))
            .field("error", &self.error)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_never_prints_the_object() {
        let line = r#"{"seq":1,"at_ms":5,"kind":"Secret","op":"applied","object":{"metadata":{"name":"witness-value"}}}"#;
        let delta: Delta = serde_json::from_str(line).unwrap();
        assert_eq!(delta.op, DeltaOp::Applied);
        let debug = format!("{delta:?}");
        assert!(!debug.contains("witness-value"));
        assert!(delta.object_json().unwrap().contains("witness-value"));
    }
}
