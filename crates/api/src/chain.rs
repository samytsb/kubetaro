//! The "Why?" chain document: the versioned JSON API of the core.
//!
//! The document carries codes, parameters, raw messages and timestamps only, never a
//! sentence and never a Secret value. Additions are minor and backward
//! compatible; consumers ignore unknown fields and map unknown codes to
//! [`Code::Unknown`]. The producer emits no field outside this schema.
//!
//! Reading order in the panel: the cause on top, the starting point at the bottom.
//! Each [`ChainTrack::nodes`] list is already in that order.

use serde::{Deserialize, Serialize};

use crate::codes::{Code, Params};
use crate::freshness::Freshness;
use crate::key::ObjectKey;
use crate::time::UnixMillis;

/// Version of the chain JSON schema (`schema/why.v1.json`).
pub const CHAIN_SCHEMA_VERSION: u32 = 1;

/// Identifier of a node inside one document (its index in [`ChainDocument::nodes`]).
pub type NodeId = u32;

/// Identifier of a track inside one document (its index in [`ChainDocument::tracks`]).
pub type TrackId = u32;

/// The whole chain computed from one starting object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChainDocument {
    /// Always [`CHAIN_SCHEMA_VERSION`] for this build.
    pub schema_version: u32,
    /// The starting object (a Pod: "Why is this Pod not Ready?", or an ExternalSecret).
    pub start: ObjectKey,
    /// When the chain was computed (core clock).
    pub computed_at: UnixMillis,
    /// The overall result.
    pub outcome: ChainOutcome,
    /// All nodes. A node appears once even when several tracks cross it.
    pub nodes: Vec<ChainNode>,
    /// All edges, from the referencing object to the referenced one.
    pub edges: Vec<ChainEdge>,
    /// Tracks, `tracks[0]` being the main track and the others "Other leads (n)".
    ///
    /// Order: error tracks first, then warning tracks; inside each severity, by
    /// [`crate::codes::RULE_PRIORITY`]; then by path. So a warning (a stale Secret) never
    /// outranks an error (a missing ConfigMap).
    ///
    /// Empty when the outcome is [`ChainOutcome::NoAnomaly`],
    /// [`ChainOutcome::IncompleteDecode`] or [`ChainOutcome::StartNotFound`]. A
    /// [`ChainOutcome::StartDeleted`] document keeps the tracks of the last chain computed
    /// before the deletion, so that it stays readable (greyed).
    pub tracks: Vec<ChainTrack>,
    /// Sibling groups ("50 Pods · 3 CreateContainerConfigError, 47 Running").
    pub groups: Vec<SiblingGroup>,
    /// Fixes proposed by the tracks, rendered as copyable text by the catalog.
    pub fixes: Vec<Fix>,
    /// The global label ("based on the state of HH:MM").
    pub label: GlobalLabel,
}

/// The overall result of a chain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum ChainOutcome {
    /// At least one rule fired; see the tracks.
    Anomaly,
    /// "No anomaly in the tracked objects" ([`Code::RuleNoAnomaly`]).
    NoAnomaly,
    /// A kind crossed by the chain has undecoded objects, so the chain cannot say
    /// "no anomaly" ([`Code::IncompleteDecode`]).
    IncompleteDecode,
    /// The starting object does not exist in the state.
    StartNotFound,
    /// The starting object was deleted at `at`; the last chain stays readable, greyed.
    StartDeleted {
        /// When the deletion was observed.
        at: UnixMillis,
    },
}

/// The role of a node in the chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeRole {
    /// The cause of a track. Shown as "Root cause" only when its certainty is
    /// [`Certainty::Certain`], as "probable lead" otherwise.
    Cause,
    /// An intermediate link.
    Link,
    /// The starting object, at the bottom ("starting point").
    Start,
}

/// How sure a verdict is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Certainty {
    /// Proven by live data, a kubelet message or an Event.
    Certain,
    /// Not proven: 403 link, "absent ?", or a key absence seen without a live Secret watch.
    Probable,
}

/// One object in the chain. Anatomy: kind and label, ns/name, a catalog sentence
/// from `rule` (or `reason`), the raw message, and a freshness badge when not live.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChainNode {
    /// Index of this node in [`ChainDocument::nodes`].
    pub id: NodeId,
    /// The object. For a Pod owner, `object.kind` is [`crate::Kind::Owner`].
    pub object: ObjectKey,
    /// Real Kubernetes kind of an owner node (`ReplicaSet`, `Job`); `None` otherwise.
    pub owner_kind: Option<String>,
    /// Role of the node.
    pub role: NodeRole,
    /// Certainty of the node verdict.
    pub certainty: Certainty,
    /// State of the node (a `reason.*` code).
    pub reason: Code,
    /// The rule whose sentence describes this node, for cause nodes (a `rule.*` code).
    pub rule: Option<Code>,
    /// Parameters of the sentence (key name, container name).
    pub params: Params,
    /// Raw message copied from the cluster (kubelet `state.waiting.message`, condition
    /// message, Event message), sanitized by the core. Never a Secret value.
    pub raw_message: Option<String>,
    /// Time attached to the raw message (`lastTransitionTime`, Event time), if any.
    pub message_at: Option<UnixMillis>,
    /// The raw reason behind the node state, as the cluster spells it: the `reason` of
    /// the `Ready` condition (`SecretSyncedError`, `InvalidProviderConfig`), the kubelet
    /// waiting reason of the failing container (`CreateContainerConfigError`), or the
    /// reason of the Event the node quotes (`FailedMount`). The first line of the raw
    /// message box. `None` when the cluster gives none.
    ///
    /// Added after the first release of schema version 1: missing in old documents and
    /// left out when `None`, so old consumers keep reading new documents.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition_reason: Option<String>,
    /// Freshness of the data behind this node.
    pub freshness: Freshness,
    /// API version of an undecoded object ("undecoded (vX)"), `None` when decoded.
    pub undecoded_version: Option<String>,
    /// Sibling group this node belongs to, if any.
    pub group: Option<u32>,
}

/// One edge of the chain, from the referencing object to the referenced one
/// (Pod to Secret, ExternalSecret to Secret, ExternalSecret to store, Pod to owner).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChainEdge {
    /// Referencing node.
    pub from: NodeId,
    /// Referenced node.
    pub to: NodeId,
    /// Edge label (an `edge.*` code).
    pub code: Code,
    /// Key named by the reference (`secretKeyRef.key`, volume `items[].key`), if any.
    pub key: Option<String>,
    /// Container that holds the reference, if any.
    pub container: Option<String>,
    /// The reference is `optional: true`.
    pub optional: bool,
}

/// Severity of a track.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackSeverity {
    /// An error (the Pod fails because of it).
    Error,
    /// A warning (stale Secret, imagePullSecret without access denied).
    Warning,
}

/// One lead: the nodes from the cause (first) to the starting point (last).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChainTrack {
    /// Index of this track in [`ChainDocument::tracks`].
    pub id: TrackId,
    /// The rule that fired (a `rule.*` code).
    pub rule: Code,
    /// Severity of the track.
    pub severity: TrackSeverity,
    /// Certainty of the whole track (the weakest certainty of its cause).
    pub certainty: Certainty,
    /// The track is probable only because what proves it was read a while ago (a list that is
    /// not live): it was certain then, and is as serious.
    ///
    /// Added after the first release of schema version 1: missing in old documents and left out
    /// when `false`, so old consumers keep reading new documents.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dated: bool,
    /// Nodes, cause first, starting point last.
    pub nodes: Vec<NodeId>,
}

/// A group of sibling objects ("50 Pods · 3 CreateContainerConfigError, 47 Running").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiblingGroup {
    /// Index of this group in [`ChainDocument::groups`].
    pub id: u32,
    /// Members of the group.
    pub members: Vec<NodeId>,
    /// Counts by status, largest first; the status words are Kubernetes reasons.
    pub counts: Vec<StatusCount>,
}

/// How many members of a group have a status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusCount {
    /// The status as `kubectl get pods` shows it.
    pub status: String,
    /// Number of members.
    pub count: u32,
}

/// A fix proposed by a track: a `fix.*` code and its parameters,
/// rendered as copyable text. The app never runs it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fix {
    /// Track that proposes the fix.
    pub track: TrackId,
    /// The fix (a `fix.*` code).
    pub code: Code,
    /// Parameters, names from [`crate::codes::param`].
    pub params: Params,
}

/// The global label of a chain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlobalLabel {
    /// Every input is live: the panel shows a single "live" indicator.
    pub all_live: bool,
    /// Time of the oldest snapshot among the inputs, as soon as one input is not live
    /// ("based on the state of HH:MM"). A possibly stale input counts with its last proof
    /// of life.
    pub based_on: Option<UnixMillis>,
    /// Set when the conclusion changed while the panel was open (cached data became live):
    /// "Conclusion updated at HH:MM".
    pub conclusion_updated_at: Option<UnixMillis>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::key::Kind;

    fn sample() -> ChainDocument {
        let pod = ObjectKey::namespaced(Kind::Pod, "payments", "api-0");
        let secret = ObjectKey::namespaced(Kind::Secret, "payments", "db");
        ChainDocument {
            schema_version: CHAIN_SCHEMA_VERSION,
            start: pod.clone(),
            computed_at: 1_000,
            outcome: ChainOutcome::Anomaly,
            nodes: vec![
                ChainNode {
                    id: 0,
                    object: secret,
                    owner_kind: None,
                    role: NodeRole::Cause,
                    certainty: Certainty::Certain,
                    reason: Code::ReasonObjectAbsent,
                    rule: Some(Code::RuleSecretMissing),
                    params: Params::new(),
                    raw_message: None,
                    message_at: None,
                    condition_reason: None,
                    freshness: Freshness::Live,
                    undecoded_version: None,
                    group: None,
                },
                ChainNode {
                    id: 1,
                    object: pod,
                    owner_kind: None,
                    role: NodeRole::Start,
                    certainty: Certainty::Certain,
                    reason: Code::ReasonCreateContainerConfigError,
                    rule: None,
                    params: Params::new(),
                    raw_message: Some("secret \"db\" not found".to_string()),
                    message_at: None,
                    condition_reason: Some("CreateContainerConfigError".to_string()),
                    freshness: Freshness::Live,
                    undecoded_version: None,
                    group: None,
                },
            ],
            edges: vec![ChainEdge {
                from: 1,
                to: 0,
                code: Code::EdgeSecretKeyRef,
                key: Some("password".to_string()),
                container: Some("api".to_string()),
                optional: false,
            }],
            tracks: vec![ChainTrack {
                id: 0,
                rule: Code::RuleSecretMissing,
                severity: TrackSeverity::Error,
                certainty: Certainty::Certain,
                dated: false,
                nodes: vec![0, 1],
            }],
            groups: Vec::new(),
            fixes: vec![Fix {
                track: 0,
                code: Code::FixCreateSecret,
                params: Params::new(),
            }],
            label: GlobalLabel {
                all_live: true,
                based_on: None,
                conclusion_updated_at: None,
            },
        }
    }

    #[test]
    fn document_round_trips_through_json() {
        let document = sample();
        let json = serde_json::to_string(&document).unwrap();
        let back: ChainDocument = serde_json::from_str(&json).unwrap();
        assert_eq!(back, document);
    }

    #[test]
    fn condition_reason_is_optional_on_both_sides() {
        // A document from before the field reads as `None`.
        let mut value = serde_json::to_value(sample()).unwrap();
        value["nodes"][1]
            .as_object_mut()
            .unwrap()
            .remove("condition_reason");
        let back: ChainDocument = serde_json::from_value(value).unwrap();
        assert_eq!(back.nodes[1].condition_reason, None);
        // `None` is left out, `Some` is written.
        let json = serde_json::to_value(sample()).unwrap();
        assert!(json["nodes"][0].get("condition_reason").is_none());
        assert_eq!(
            json["nodes"][1]["condition_reason"],
            serde_json::json!("CreateContainerConfigError")
        );
    }

    #[test]
    fn consumer_ignores_unknown_fields_and_codes() {
        let mut value = serde_json::to_value(sample()).unwrap();
        value["field_from_the_future"] = serde_json::json!(true);
        value["tracks"][0]["rule"] = serde_json::json!("rule.from_the_future");
        let back: ChainDocument = serde_json::from_value(value).unwrap();
        assert_eq!(back.tracks[0].rule, Code::Unknown);
    }
}
