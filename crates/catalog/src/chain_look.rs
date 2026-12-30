//! The tone and the tags of a chain node.
//!
//! The UI draws a node with a colored dot, a body border and tags next to its kind
//! ("Cause racine", "piste probable", "point de départ"). These rules decide which ones,
//! so that every chain is drawn the same way (`docs/behaviour.md`). The UI only maps a
//! [`Tone`] to its colors.
//!
//! The rules, in order:
//! 1. A node the core is not sure about is [`Tone::Probable`]: its certainty is
//!    `Probable`, or its data was refused (403) or its absence is not confirmed.
//! 2. A cause takes the worse of its own state and the severity of the track it heads:
//!    S2 (a synced ExternalSecret heading an error track) and S4 (a failing store
//!    heading a warning track) are both red.
//! 3. A node that carries the rule of a track takes the severity of that track (S4: the
//!    stale Secret is amber).
//! 4. Otherwise, the state of the node ([`reason_tone`]).

use kd_api::chain::{Certainty, ChainNode, ChainOutcome, ChainTrack, NodeRole, TrackSeverity};
use kd_api::{ChainDocument, Code, Freshness};

/// The color family of a node dot and border.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// Red: an error.
    Critical,
    /// Amber: a warning.
    Warning,
    /// Green: healthy.
    Good,
    /// A dashed neutral ring: the core is not sure (403, "absent ?", probable).
    Probable,
    /// Grey: nothing to say.
    Neutral,
}

/// A tag next to the kind of a node, in drawing order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeTag {
    /// "Cause racine": a certain cause of an anomaly.
    RootCause,
    /// "piste probable": a node the core is not sure about.
    ProbableLead,
    /// "point de départ": the starting object.
    StartingPoint,
}

/// The data behind the node was refused (403) or its absence is not confirmed.
pub fn is_unreadable(node: &ChainNode) -> bool {
    matches!(
        node.freshness,
        Freshness::Forbidden { .. } | Freshness::AbsentUnconfirmed { .. }
    )
}

/// The core is not sure about this node: probable, refused (403) or "absent ?".
pub fn is_probable(node: &ChainNode) -> bool {
    node.certainty == Certainty::Probable || is_unreadable(node)
}

/// The tone of a state (`reason.*`) code alone.
pub fn reason_tone(reason: Code) -> Tone {
    match reason {
        Code::ReasonHealthy | Code::ReasonSynced | Code::ReasonStoreReady => Tone::Good,
        // A Pod that is not ready, or waits for a volume, is not failing yet (S2: the
        // Pod in FailedMount is amber).
        Code::ReasonSyncLate | Code::ReasonFailedMount | Code::ReasonPodNotReady => Tone::Warning,
        Code::ReasonObjectForbidden => Tone::Probable,
        // Nothing is known to be wrong: not decoded, not managed by ESO, unknown.
        Code::ReasonSyncUnknown
        | Code::ReasonObjectUndecoded
        | Code::ReasonNotManagedByEso
        | Code::ReasonStartingPoint
        | Code::Unknown => Tone::Neutral,
        _ => Tone::Critical,
    }
}

/// The tone of a track severity: red for an error, amber for a warning.
pub fn severity_tone(severity: TrackSeverity) -> Tone {
    match severity {
        TrackSeverity::Error => Tone::Critical,
        TrackSeverity::Warning => Tone::Warning,
    }
}

/// The tone of a node in its chain (the rules of this module).
pub fn node_tone(document: &ChainDocument, node: &ChainNode) -> Tone {
    if is_probable(node) {
        return Tone::Probable;
    }
    let own = reason_tone(node.reason);
    let headed = headed_track(document, node).filter(|_| node.role == NodeRole::Cause);
    if let Some(track) = headed {
        return worse(severity_tone(track.severity), own);
    }
    let rule_track = node
        .rule
        .and_then(|rule| document.tracks.iter().find(|track| track.rule == rule));
    match rule_track {
        Some(track) => severity_tone(track.severity),
        None => own,
    }
}

/// The tags of a node, in drawing order. `stands_in`: the start is a Pod shown for its
/// workload, and that workload is what is named as the cause.
pub fn node_tags(document: &ChainDocument, node: &ChainNode, stands_in: bool) -> Vec<NodeTag> {
    let mut tags = Vec::new();
    let anomaly = matches!(
        document.outcome,
        ChainOutcome::Anomaly | ChainOutcome::StartDeleted { .. }
    );
    let probable = is_probable(node);
    let is_cause = match node.role {
        NodeRole::Cause => true,
        NodeRole::Start => {
            let main = document.tracks.first();
            !stands_in && main.is_some_and(|track| track.nodes.first() == Some(&node.id))
        }
        NodeRole::Link => false,
    };
    if anomaly && is_cause && !probable {
        tags.push(NodeTag::RootCause);
    }
    if probable {
        tags.push(NodeTag::ProbableLead);
    }
    if node.role == NodeRole::Start {
        tags.push(NodeTag::StartingPoint);
    }
    tags
}

/// The track whose first node is `node`.
fn headed_track<'a>(document: &'a ChainDocument, node: &ChainNode) -> Option<&'a ChainTrack> {
    document
        .tracks
        .iter()
        .find(|track| track.nodes.first() == Some(&node.id))
}

/// The worse of two tones: red, then amber, then `severity` (the track always has one
/// of the two).
fn worse(severity: Tone, own: Tone) -> Tone {
    if own == Tone::Critical || severity == Tone::Critical {
        Tone::Critical
    } else if own == Tone::Warning || severity == Tone::Warning {
        Tone::Warning
    } else {
        severity
    }
}

#[cfg(test)]
mod tests {
    //! One test per chain scenario, S1 to S5: the documents are the core outputs of the
    //! matching chain fixtures (`crates/core/tests/fixtures/chain`), and each test checks
    //! the tone and the tags of every node, in document order.

    use super::*;
    use kd_api::chain::{CHAIN_SCHEMA_VERSION, GlobalLabel, NodeId};
    use kd_api::freshness::AbsenceProof;
    use kd_api::{Kind, ObjectKey, Params};

    fn node(id: NodeId, kind: Kind, role: NodeRole, reason: Code) -> ChainNode {
        ChainNode {
            id,
            object: ObjectKey::namespaced(kind, "payments", "db"),
            owner_kind: None,
            role,
            certainty: Certainty::Certain,
            reason,
            rule: None,
            params: Params::new(),
            raw_message: None,
            message_at: None,
            condition_reason: None,
            freshness: Freshness::Live,
            undecoded_version: None,
            group: None,
        }
    }

    fn track(rule: Code, severity: TrackSeverity, certainty: Certainty) -> ChainTrack {
        ChainTrack {
            id: 0,
            rule,
            severity,
            certainty,
            dated: false,
            nodes: vec![0, 1, 2, 3],
        }
    }

    fn document(nodes: Vec<ChainNode>, tracks: Vec<ChainTrack>) -> ChainDocument {
        ChainDocument {
            schema_version: CHAIN_SCHEMA_VERSION,
            start: ObjectKey::namespaced(Kind::Pod, "payments", "api-0"),
            computed_at: 0,
            outcome: ChainOutcome::Anomaly,
            nodes,
            edges: Vec::new(),
            tracks,
            groups: Vec::new(),
            fixes: Vec::new(),
            label: GlobalLabel {
                all_live: true,
                based_on: None,
                conclusion_updated_at: None,
            },
        }
    }

    fn look(document: &ChainDocument) -> Vec<(Tone, Vec<NodeTag>)> {
        document
            .nodes
            .iter()
            .map(|node| (node_tone(document, node), node_tags(document, node, false)))
            .collect()
    }

    use NodeTag::{ProbableLead, RootCause, StartingPoint};
    use Tone::{Critical, Good, Probable, Warning};

    #[test]
    fn a_start_that_is_its_own_cause_has_both_tags() {
        let alone = |reason, severity, certainty| {
            let mut pod = node(0, Kind::Pod, NodeRole::Start, reason);
            pod.rule = Some(Code::RuleCauseUntracked);
            pod.certainty = certainty;
            let mut own = track(Code::RuleCauseUntracked, severity, certainty);
            own.nodes = vec![0];
            document(vec![pod], vec![own])
        };
        let both = vec![RootCause, StartingPoint];
        let failing = alone(
            Code::ReasonPodFailing,
            TrackSeverity::Error,
            Certainty::Certain,
        );
        assert_eq!(look(&failing), vec![(Critical, both.clone())]);
        assert_eq!(reason_tone(Code::ReasonPodFailing), Critical);
        // The workload it stands for is the cause.
        let pod = &failing.nodes[0];
        assert_eq!(node_tags(&failing, pod, true), vec![StartingPoint]);
        let waits = alone(
            Code::ReasonPodNotReady,
            TrackSeverity::Warning,
            Certainty::Certain,
        );
        assert_eq!(look(&waits), vec![(Warning, both)]);
        let lead = alone(
            Code::ReasonPodFailing,
            TrackSeverity::Error,
            Certainty::Probable,
        );
        assert_eq!(
            look(&lead),
            vec![(Probable, vec![ProbableLead, StartingPoint])]
        );
    }

    #[test]
    fn s1_store_denied_is_red_from_the_store_to_the_pod() {
        let mut store = node(
            0,
            Kind::SecretStore,
            NodeRole::Cause,
            Code::ReasonStoreNotReady,
        );
        store.rule = Some(Code::RuleStoreNotReady);
        let external_secret = node(
            1,
            Kind::ExternalSecret,
            NodeRole::Link,
            Code::ReasonSyncFailed,
        );
        let mut secret = node(2, Kind::Secret, NodeRole::Link, Code::ReasonKeyAbsent);
        secret.rule = Some(Code::RuleKeyMissingSyncFailed);
        let pod = node(
            3,
            Kind::Pod,
            NodeRole::Start,
            Code::ReasonCreateContainerConfigError,
        );
        let document = document(
            vec![store, external_secret, secret, pod],
            vec![track(
                Code::RuleKeyMissingSyncFailed,
                TrackSeverity::Error,
                Certainty::Certain,
            )],
        );
        assert_eq!(
            look(&document),
            vec![
                (Critical, vec![RootCause]),
                (Critical, vec![]),
                (Critical, vec![]),
                (Critical, vec![StartingPoint]),
            ]
        );
    }

    #[test]
    fn s2_a_synced_cause_is_red_and_a_failed_mount_member_is_amber() {
        let external_secret = node(0, Kind::ExternalSecret, NodeRole::Cause, Code::ReasonSynced);
        let mut secret = node(1, Kind::Secret, NodeRole::Link, Code::ReasonKeyAbsent);
        secret.rule = Some(Code::RuleKeyUnmapped);
        let member = node(2, Kind::Pod, NodeRole::Link, Code::ReasonFailedMount);
        let pod = node(
            3,
            Kind::Pod,
            NodeRole::Start,
            Code::ReasonCreateContainerConfigError,
        );
        let document = document(
            vec![external_secret, secret, member, pod],
            vec![track(
                Code::RuleKeyUnmapped,
                TrackSeverity::Error,
                Certainty::Certain,
            )],
        );
        assert_eq!(
            look(&document),
            vec![
                (Critical, vec![RootCause]),
                (Critical, vec![]),
                (Warning, vec![]),
                (Critical, vec![StartingPoint]),
            ]
        );
    }

    #[test]
    fn s3_an_absent_store_is_a_red_root_cause() {
        let mut store = node(
            0,
            Kind::SecretStore,
            NodeRole::Cause,
            Code::ReasonObjectAbsent,
        );
        store.rule = Some(Code::RuleStoreNotReady);
        store.freshness = Freshness::Absent {
            proof: AbsenceProof::Get { verified_at: 0 },
        };
        let external_secret = node(
            1,
            Kind::ExternalSecret,
            NodeRole::Link,
            Code::ReasonSyncFailed,
        );
        let mut secret = node(2, Kind::Secret, NodeRole::Link, Code::ReasonObjectAbsent);
        secret.rule = Some(Code::RuleSecretMissing);
        secret.freshness = Freshness::Absent {
            proof: AbsenceProof::Get { verified_at: 0 },
        };
        let pod = node(
            3,
            Kind::Pod,
            NodeRole::Start,
            Code::ReasonCreateContainerConfigError,
        );
        let document = document(
            vec![store, external_secret, secret, pod],
            vec![track(
                Code::RuleSecretMissing,
                TrackSeverity::Error,
                Certainty::Certain,
            )],
        );
        assert_eq!(
            look(&document),
            vec![
                (Critical, vec![RootCause]),
                (Critical, vec![]),
                (Critical, vec![]),
                (Critical, vec![StartingPoint]),
            ]
        );
    }

    #[test]
    fn s4_a_failing_store_heading_a_warning_is_red_and_the_stale_secret_amber() {
        let mut store = node(
            0,
            Kind::SecretStore,
            NodeRole::Cause,
            Code::ReasonStoreNotReady,
        );
        store.rule = Some(Code::RuleStoreNotReady);
        let external_secret = node(
            1,
            Kind::ExternalSecret,
            NodeRole::Link,
            Code::ReasonSyncFailed,
        );
        let mut secret = node(2, Kind::Secret, NodeRole::Link, Code::ReasonHealthy);
        secret.rule = Some(Code::RuleSecretStale);
        let pod = node(3, Kind::Pod, NodeRole::Start, Code::ReasonHealthy);
        let document = document(
            vec![store, external_secret, secret, pod],
            vec![track(
                Code::RuleSecretStale,
                TrackSeverity::Warning,
                Certainty::Certain,
            )],
        );
        assert_eq!(
            look(&document),
            vec![
                (Critical, vec![RootCause]),
                (Critical, vec![]),
                (Warning, vec![]),
                (Good, vec![StartingPoint]),
            ]
        );
    }

    #[test]
    fn s5_forbidden_nodes_are_probable_leads() {
        let mut store = node(
            0,
            Kind::ClusterSecretStore,
            NodeRole::Cause,
            Code::ReasonObjectForbidden,
        );
        store.rule = Some(Code::RuleLinkForbidden);
        store.certainty = Certainty::Probable;
        store.freshness = Freshness::Forbidden { at: 0 };
        let external_secret = node(
            1,
            Kind::ExternalSecret,
            NodeRole::Link,
            Code::ReasonSyncFailed,
        );
        let mut secret = node(2, Kind::Secret, NodeRole::Link, Code::ReasonObjectForbidden);
        secret.rule = Some(Code::RuleLinkForbidden);
        secret.certainty = Certainty::Probable;
        secret.freshness = Freshness::Forbidden { at: 0 };
        let pod = node(
            3,
            Kind::Pod,
            NodeRole::Start,
            Code::ReasonCreateContainerConfigError,
        );
        let document = document(
            vec![store, external_secret, secret, pod],
            vec![track(
                Code::RuleLinkForbidden,
                TrackSeverity::Error,
                Certainty::Probable,
            )],
        );
        assert_eq!(
            look(&document),
            vec![
                (Probable, vec![ProbableLead]),
                (Critical, vec![]),
                (Probable, vec![ProbableLead]),
                (Critical, vec![StartingPoint]),
            ]
        );
    }

    #[test]
    fn no_root_cause_without_an_anomaly() {
        let mut document = document(
            vec![node(0, Kind::Secret, NodeRole::Cause, Code::ReasonSynced)],
            Vec::new(),
        );
        document.outcome = ChainOutcome::NoAnomaly;
        assert_eq!(node_tags(&document, &document.nodes[0], false), vec![]);
        assert_eq!(reason_tone(Code::ReasonObjectUndecoded), Tone::Neutral);
        assert_eq!(reason_tone(Code::ReasonNotManagedByEso), Tone::Neutral);
    }
}
