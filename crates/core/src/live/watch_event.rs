//! What a watch produces: the events the `watch` module emits and the engine consumes
//! (through [`WatchEvent::into_delta`]).
//!
//! The events follow the kube-runtime `watcher` (`Init`, `InitApply`, `InitDone`,
//! `Apply`, `Delete`), extended with `Heartbeat` and with an
//! explicit `Error` carrying a [`kd_api::Code`]. Objects stay raw JSON: the engine
//! decodes them at once with its own decoders.

use std::fmt;
use std::time::Duration;

use kd_api::{Code, Kind, UnixMillis};
use serde_json::value::RawValue;

use crate::model::{Delta, DeltaOp};

/// The raw JSON of one object, as the API server sent it (for Secrets and ConfigMaps,
/// always the `PartialObjectMetadata` form).
///
/// A transient input: decoded by the engine, never stored or logged. The `Debug` form
/// shows only its length.
#[derive(Clone)]
pub struct RawObject(Box<RawValue>);

impl RawObject {
    /// Wraps already-parsed raw JSON.
    pub fn new(raw: Box<RawValue>) -> Self {
        RawObject(raw)
    }

    /// Checks that `json` is one JSON value and wraps it.
    pub fn from_json(json: impl Into<String>) -> Result<Self, serde_json::Error> {
        RawValue::from_string(json.into()).map(RawObject)
    }

    /// The JSON text.
    pub fn json(&self) -> &str {
        self.0.get()
    }

    /// The boxed raw value (for [`Delta::object`]).
    pub fn into_raw(self) -> Box<RawValue> {
        self.0
    }
}

impl PartialEq for RawObject {
    fn eq(&self, other: &Self) -> bool {
        self.json() == other.json()
    }
}

impl Eq for RawObject {}

impl fmt::Debug for RawObject {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RawObject")
            .field("len", &self.json().len())
            .finish()
    }
}

/// Why a watch failed, and what the watcher does next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchFailure {
    /// The code: `rbac.forbidden` (403), `watch.relist` (410), `watch.throttled` (429),
    /// `watch.metadata_unsupported` (permanent), `watch.unreachable`, `auth.*` from
    /// the credentials, or `watch.error`.
    pub code: Code,
    /// The HTTP status, when the failure came from a response.
    pub http_status: Option<u16>,
    /// When the watcher tries again (backoff with jitter, at least `Retry-After`).
    /// `None` with `permanent`.
    pub retry_in: Option<Duration>,
    /// The watch stopped for good (metadata form refused): the stream ends
    /// after this event and is never retried with a full read.
    pub permanent: bool,
}

/// One event of one watch (one [`crate::live::ResourceSpec`] in one namespace, or
/// cluster-wide).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchEvent {
    /// An initial list (or a relist after a 410) starts.
    InitStarted,
    /// One object of the initial list (a page item of a paginated LIST, or a synthetic
    /// `ADDED` of a streaming list with `sendInitialEvents`).
    InitApplied(RawObject),
    /// The initial list is complete: the scope becomes live.
    InitDone,
    /// `ADDED` after the initial list.
    Added(RawObject),
    /// `MODIFIED`.
    Modified(RawObject),
    /// `DELETED` (the last known state of the object).
    Deleted(RawObject),
    /// `BOOKMARK`: a proof of life (the watcher keeps its `resourceVersion`).
    Bookmark,
    /// A proof of life without an event: a watch resumed from the last
    /// `resourceVersion` after its `timeoutSeconds`.
    Heartbeat,
    /// The watch failed; see [`WatchFailure`].
    Error(WatchFailure),
}

impl WatchEvent {
    /// The engine delta of this event, for the watch of `kind` in `namespace` (`None`
    /// for a cluster-wide watch).
    ///
    /// `seq` is the local monotonic sequence of the live host and `at_ms` the reception
    /// time; `resourceVersion` is never an order. `Added` and
    /// `Modified` both become [`DeltaOp::Applied`]; `Bookmark` and `Heartbeat` become
    /// [`DeltaOp::Heartbeat`].
    pub fn into_delta(
        self,
        seq: u64,
        at_ms: UnixMillis,
        kind: Kind,
        namespace: Option<String>,
    ) -> Delta {
        let (op, object, error) = match self {
            WatchEvent::InitStarted => (DeltaOp::InitStarted, None, None),
            WatchEvent::InitApplied(object) => (DeltaOp::InitApplied, Some(object), None),
            WatchEvent::InitDone => (DeltaOp::InitDone, None, None),
            WatchEvent::Added(object) | WatchEvent::Modified(object) => {
                (DeltaOp::Applied, Some(object), None)
            }
            WatchEvent::Deleted(object) => (DeltaOp::Deleted, Some(object), None),
            WatchEvent::Bookmark | WatchEvent::Heartbeat => (DeltaOp::Heartbeat, None, None),
            WatchEvent::Error(failure) => (DeltaOp::WatchError, None, Some(failure.code)),
        };
        Delta {
            seq,
            at_ms,
            kind,
            namespace,
            op,
            object: object.map(RawObject::into_raw),
            error,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_become_engine_deltas() {
        let object = RawObject::from_json(r#"{"metadata":{"name":"witness-value"}}"#).unwrap();
        assert!(!format!("{object:?}").contains("witness"));
        let delta = WatchEvent::Modified(object).into_delta(3, 10, Kind::Pod, None);
        assert_eq!(delta.op, DeltaOp::Applied);
        assert!(
            delta
                .object_json()
                .is_some_and(|json| json.contains("witness"))
        );

        let failure = WatchFailure {
            code: Code::RbacForbidden,
            http_status: Some(403),
            retry_in: None,
            permanent: false,
        };
        let delta =
            WatchEvent::Error(failure).into_delta(4, 11, Kind::Secret, Some("ns".to_string()));
        assert_eq!(delta.op, DeltaOp::WatchError);
        assert_eq!(delta.error, Some(Code::RbacForbidden));
        assert_eq!(
            WatchEvent::Bookmark.into_delta(5, 12, Kind::Pod, None).op,
            DeltaOp::Heartbeat
        );
    }
}
