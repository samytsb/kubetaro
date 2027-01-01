//! Turns a [`ChainDraft`] into the final [`ChainDocument`]: tracks in priority order,
//! node ids, roles and rules, edges, groups, fixes, outcome and global label.
//!
//! Everything is sorted, so that the same state gives byte-identical JSON whatever the
//! order of the deltas that built it.

use std::collections::{BTreeMap, BTreeSet};

use kd_api::chain::{
    CHAIN_SCHEMA_VERSION, ChainEdge, ChainNode, ChainOutcome, ChainTrack, Fix, GlobalLabel, NodeId,
    NodeRole, SiblingGroup, TrackSeverity,
};
use kd_api::{ChainDocument, Code, Freshness, Kind, ObjectKey, Params, Scope, UnixMillis};

use crate::model::State;

use super::draft::{ChainDraft, Finding, FixDraft, NodeDraft};
use super::lookup::{Sureness, is_certain, sureness_of};

/// One track before node ids are assigned.
#[derive(Debug, Clone, PartialEq, Eq)]
struct TrackDraft {
    rule: Code,
    severity: TrackSeverity,
    sureness: Sureness,
    path: Vec<ObjectKey>,
    fixes: Vec<FixDraft>,
}

/// The rule shown on one node, with its parameters and how sure it is.
#[derive(Debug, Clone, PartialEq, Eq)]
struct NodeRule {
    rule: Code,
    params: Params,
    sureness: Sureness,
}

/// Builds the document of a draft.
pub(crate) fn assemble(state: &State, draft: ChainDraft, now: UnixMillis) -> ChainDocument {
    let ids = node_ids(&draft);
    let (tracks, node_rules) = fold_findings(sorted_findings(draft.findings));
    let groups_of = group_membership(&draft.groups, &ids);
    let causes: BTreeSet<&ObjectKey> = tracks
        .iter()
        .filter_map(|track| track.path.first())
        .filter(|cause| **cause != draft.start)
        .collect();

    let nodes: Vec<ChainNode> = draft
        .nodes
        .values()
        .map(|node| {
            let role = if node.object == draft.start {
                NodeRole::Start
            } else if causes.contains(&node.object) {
                NodeRole::Cause
            } else {
                NodeRole::Link
            };
            build_node(node, &ids, role, node_rules.get(&node.object), &groups_of)
        })
        .collect();

    let outcome = outcome_of(state, &draft.crossed, !tracks.is_empty());
    let label = label_of(state, &draft.crossed, &nodes);
    let edges = draft
        .edges
        .iter()
        .filter_map(|edge| {
            Some(ChainEdge {
                from: *ids.get(&edge.from)?,
                to: *ids.get(&edge.to)?,
                code: edge.code,
                key: edge.key.clone(),
                container: edge.container.clone(),
                optional: edge.optional,
            })
        })
        .collect();
    let groups = draft
        .groups
        .iter()
        .enumerate()
        .map(|(index, group)| SiblingGroup {
            id: to_u32(index),
            members: sorted_ids(&group.members, &ids),
            counts: group.counts.clone(),
        })
        .collect();
    let sureness_at = |object: &ObjectKey| {
        let node = draft.nodes.get(object);
        node.map_or(Sureness::Probable, |node| {
            sureness_of_node(node, node_rules.get(object))
        })
    };
    let (chain_tracks, fixes) = build_tracks(&tracks, &ids, sureness_at);

    ChainDocument {
        schema_version: CHAIN_SCHEMA_VERSION,
        start: draft.start,
        computed_at: now,
        outcome,
        nodes,
        edges,
        tracks: chain_tracks,
        groups,
        fixes,
        label,
    }
}

/// Node ids follow the key order of the nodes.
fn node_ids(draft: &ChainDraft) -> BTreeMap<ObjectKey, NodeId> {
    draft
        .nodes
        .keys()
        .enumerate()
        .map(|(index, key)| (key.clone(), to_u32(index)))
        .collect()
}

fn to_u32(index: usize) -> u32 {
    u32::try_from(index).unwrap_or(u32::MAX)
}

fn sorted_ids(keys: &[ObjectKey], ids: &BTreeMap<ObjectKey, NodeId>) -> Vec<NodeId> {
    let mut members: Vec<NodeId> = keys
        .iter()
        .filter_map(|key| ids.get(key).copied())
        .collect();
    members.sort_unstable();
    members
}

/// Errors before warnings, then by rule priority ([`kd_api::codes::RULE_PRIORITY`]),
/// then by path, so that the order never depends on the order of the input. The state of the
/// Pod itself goes with the errors: a warning about one of its Secrets does not explain it.
fn sorted_findings(mut findings: Vec<Finding>) -> Vec<Finding> {
    findings.sort_by(|first, second| {
        finding_rank(first)
            .cmp(&finding_rank(second))
            .then_with(|| priority(first.rule).cmp(&priority(second.rule)))
            .then_with(|| first.path.cmp(&second.path))
            .then_with(|| first.blamed.cmp(&second.blamed))
            .then_with(|| first.params.cmp(&second.params))
    });
    findings.dedup_by(|second, first| {
        first.rule == second.rule
            && first.blamed == second.blamed
            && first.path == second.path
            && first.params == second.params
    });
    findings
}

fn finding_rank(finding: &Finding) -> u8 {
    match finding.severity {
        TrackSeverity::Error => 0,
        TrackSeverity::Warning if finding.rule == Code::RuleCauseUntracked => 0,
        TrackSeverity::Warning => 1,
    }
}

fn priority(rule: Code) -> usize {
    rule.rule_priority().unwrap_or(usize::MAX)
}

/// Turns sorted findings into tracks and node rules.
///
/// The first finding gives the main track. A later finding is folded into an earlier
/// track when that track already crosses all its nodes and its node has no rule yet: the
/// node then shows its rule (for example "store not ready" on the store of a "key absent,
/// sync failed" track), and its fixes join the track. Otherwise it gives another track,
/// listed under "Other leads (n)".
fn fold_findings(findings: Vec<Finding>) -> (Vec<TrackDraft>, BTreeMap<ObjectKey, NodeRule>) {
    let mut tracks: Vec<TrackDraft> = Vec::new();
    let mut node_rules: BTreeMap<ObjectKey, NodeRule> = BTreeMap::new();
    for finding in findings {
        let blamed_is_free = !node_rules.contains_key(&finding.blamed);
        if blamed_is_free {
            node_rules.insert(
                finding.blamed.clone(),
                NodeRule {
                    rule: finding.rule,
                    params: finding.params.clone(),
                    sureness: finding.sureness,
                },
            );
        }
        let host = tracks
            .iter_mut()
            .find(|track| finding.path.iter().all(|key| track.path.contains(key)));
        match host {
            Some(track) if blamed_is_free => add_fixes(&mut track.fixes, finding.fixes),
            _ => tracks.push(TrackDraft {
                rule: finding.rule,
                severity: finding.severity,
                sureness: finding.sureness,
                path: finding.path,
                fixes: dedup_fixes(finding.fixes),
            }),
        }
    }
    (tracks, node_rules)
}

fn add_fixes(fixes: &mut Vec<FixDraft>, more: Vec<FixDraft>) {
    for candidate in more {
        if !fixes.contains(&candidate) {
            fixes.push(candidate);
        }
    }
}

fn dedup_fixes(fixes: Vec<FixDraft>) -> Vec<FixDraft> {
    let mut unique = Vec::new();
    add_fixes(&mut unique, fixes);
    unique
}

/// The group of each node that belongs to one.
fn group_membership(
    groups: &[super::draft::GroupDraft],
    ids: &BTreeMap<ObjectKey, NodeId>,
) -> BTreeMap<ObjectKey, u32> {
    let mut membership = BTreeMap::new();
    for (index, group) in groups.iter().enumerate() {
        for member in &group.members {
            if ids.contains_key(member) {
                membership.entry(member.clone()).or_insert(to_u32(index));
            }
        }
    }
    membership
}

/// How sure `node` is: the weaker of what was read of it and of its rule.
fn sureness_of_node(node: &NodeDraft, rule: Option<&NodeRule>) -> Sureness {
    let own = sureness_of(&node.freshness);
    rule.map_or(own, |rule| own.max(rule.sureness))
}

fn build_node(
    node: &NodeDraft,
    ids: &BTreeMap<ObjectKey, NodeId>,
    role: NodeRole,
    rule: Option<&NodeRule>,
    groups_of: &BTreeMap<ObjectKey, u32>,
) -> ChainNode {
    let (rule_code, params) = match rule {
        Some(rule) => (Some(rule.rule), rule.params.clone()),
        None => (None, node.params.clone()),
    };
    ChainNode {
        id: ids.get(&node.object).copied().unwrap_or(u32::MAX),
        object: node.object.clone(),
        owner_kind: node.owner_kind.clone(),
        role,
        certainty: sureness_of_node(node, rule).certainty(),
        reason: node.reason,
        rule: rule_code,
        params,
        raw_message: node.raw_message.clone(),
        message_at: node.message_at,
        condition_reason: node.condition_reason.clone(),
        freshness: node.freshness.clone(),
        undecoded_version: node.undecoded_version.clone(),
        group: groups_of.get(&node.object).copied(),
    }
}

/// Tracks with node ids, and the fixes of every track in track order.
fn build_tracks(
    tracks: &[TrackDraft],
    ids: &BTreeMap<ObjectKey, NodeId>,
    sureness_at: impl Fn(&ObjectKey) -> Sureness,
) -> (Vec<ChainTrack>, Vec<Fix>) {
    let mut chain_tracks = Vec::new();
    let mut fixes = Vec::new();
    for (index, track) in tracks.iter().enumerate() {
        let id = to_u32(index);
        let path: Vec<NodeId> = track
            .path
            .iter()
            .filter_map(|key| ids.get(key).copied())
            .collect();
        let of_its_cause = track.path.first().map_or(Sureness::Probable, &sureness_at);
        let sureness = track.sureness.max(of_its_cause);
        chain_tracks.push(ChainTrack {
            id,
            rule: track.rule,
            severity: track.severity,
            certainty: sureness.certainty(),
            dated: sureness == Sureness::Dated,
            nodes: path,
        });
        for fix in &track.fixes {
            fixes.push(Fix {
                track: id,
                code: fix.code,
                params: fix.params.clone(),
            });
        }
    }
    (chain_tracks, fixes)
}

/// Anomaly when a track exists; otherwise never "no anomaly" when a crossed scope has
/// undecoded objects.
fn outcome_of(state: &State, crossed: &BTreeSet<Scope>, has_tracks: bool) -> ChainOutcome {
    if has_tracks {
        return ChainOutcome::Anomaly;
    }
    let incomplete = crossed
        .iter()
        .any(|scope| state.undecoded_count(scope.kind, scope.namespace.as_deref()) > 0);
    if incomplete {
        ChainOutcome::IncompleteDecode
    } else {
        ChainOutcome::NoAnomaly
    }
}

/// The global label: "live" when every input proves what it shows,
/// else the time of the oldest snapshot among the inputs. Owner nodes are not inputs:
/// they are not watched in v0.1.
///
/// A crossed scope that cannot be read (403) is an input too, even when no node comes
/// from it: the chain cannot be "live" while a part of it is hidden.
pub(crate) fn label_of(
    state: &State,
    crossed: &BTreeSet<Scope>,
    nodes: &[ChainNode],
) -> GlobalLabel {
    let inputs: Vec<&Freshness> = nodes
        .iter()
        .filter(|node| node.object.kind != Kind::Owner)
        .map(|node| &node.freshness)
        .collect();
    let nodes_are_live = inputs.iter().all(|freshness| is_certain(freshness));
    let all_live = nodes_are_live && !crosses_forbidden_scope(state, crossed);
    let based_on = if all_live {
        None
    } else {
        inputs
            .iter()
            .filter_map(|freshness| freshness.dated_at())
            .min()
    };
    GlobalLabel {
        all_live,
        based_on,
        conclusion_updated_at: None,
    }
}

/// Whether one of the crossed scopes answered 403.
fn crosses_forbidden_scope(state: &State, crossed: &BTreeSet<Scope>) -> bool {
    crossed.iter().any(|scope| {
        matches!(
            state.freshness_for(scope.kind, scope.namespace.as_deref()),
            Freshness::Forbidden { .. }
        )
    })
}
