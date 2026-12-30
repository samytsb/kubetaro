//! Compact core/v1 Events.

use std::cmp::Ordering;

use kd_api::{Kind, ObjectKey, UnixMillis};
use serde::{Deserialize, Serialize};

use super::interner::Sym;
use super::meta::Meta;
use super::text::RawMessage;
use super::uid::Uid;

/// Maximum number of Events kept per tracked object.
pub const EVENTS_PER_OBJECT: usize = 20;

/// `type` of an Event.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum EventType {
    /// `Normal`.
    #[default]
    Normal,
    /// `Warning`.
    Warning,
    /// Any other value.
    #[serde(untagged)]
    Other(Sym),
}

/// `involvedObject` of an Event.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct InvolvedObject {
    /// Kubernetes kind (`Pod`, `ExternalSecret`).
    pub kind: Sym,
    /// Namespace.
    pub namespace: Option<Sym>,
    /// Name.
    pub name: Sym,
    /// UID, when set.
    pub uid: Option<Uid>,
}

/// A compact Event.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EventCompact {
    /// Metadata of the Event itself (deduplication by uid).
    pub meta: Meta,
    /// The object the Event is about.
    pub involved: InvolvedObject,
    /// `type`.
    pub event_type: EventType,
    /// `reason` (`FailedMount`, `UpdateFailed`).
    pub reason: Option<Sym>,
    /// `message`, sanitized.
    pub message: Option<RawMessage>,
    /// `count` (or `series.count`); 1 when absent.
    pub count: u32,
    /// `firstTimestamp` (or `eventTime`).
    pub first_at: Option<UnixMillis>,
    /// `lastTimestamp` (or `series.lastObservedTime`, or `eventTime`).
    pub last_at: Option<UnixMillis>,
    /// `metadata.resourceVersion`, which grows at each write; `None` when it is not a number,
    /// and for an Event of a snapshot written before this field.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<u64>,
}

impl EventCompact {
    /// The key of the involved object, when its kind is tracked by the core.
    pub fn involved_key(&self) -> Option<ObjectKey> {
        let kind = kind_from_name(self.involved.kind.as_str())?;
        Some(ObjectKey {
            kind,
            namespace: self
                .involved
                .namespace
                .as_ref()
                .map(|namespace| namespace.to_string()),
            name: self.involved.name.to_string(),
        })
    }

    /// The time used to order Events: `last_at`, else `first_at`, else creation.
    pub fn sort_time(&self) -> UnixMillis {
        self.last_at
            .or(self.first_at)
            .unwrap_or(self.meta.created_at)
    }

    /// The order of a list of Events, the newest first. The kubelet writes whole seconds and
    /// the scheduler a fraction: within one second the last one written comes first. The name,
    /// which ends with the time the Event was made at, in hexadecimal, decides only without a
    /// version: an Event that happens again keeps it.
    pub fn newest_first(&self, other: &Self) -> Ordering {
        fn place(event: &EventCompact) -> (i64, Option<u64>, &str) {
            let second = event.sort_time().div_euclid(1_000);
            (second, event.version, event.meta.name.as_str())
        }
        place(other).cmp(&place(self))
    }
}

/// The [`Kind`] of a Kubernetes kind name, `None` when not tracked
/// (owners such as ReplicaSet are not tracked as objects).
pub fn kind_from_name(name: &str) -> Option<Kind> {
    Kind::ALL
        .into_iter()
        .filter(|kind| *kind != Kind::Owner)
        .find(|kind| kind.as_str() == name)
}
