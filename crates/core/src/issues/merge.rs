//! Phase 2: the chain of one representative per open issue, and the merge of the issues
//! whose main track ends on the same certain cause object.
//!
//! - Chains are computed from the state only, with
//!   [`crate::chain::compute_chain_with_dependencies`]: nothing is requested, nothing
//!   changes what the host watches. [`ChainCache`] keeps each chain with its
//!   dependencies until one of them changes; at most `budget` chains are computed per
//!   call (the others keep their previous chain, or none yet: [`MergeStats::pending`],
//!   and the tracker comes back for them after its throttle). Served first: the issues
//!   the list will most likely send (the places of the Open tab in list order, Needs
//!   attention included); then the ExternalSecret issues and the Pod groups that cannot
//!   start or cannot pull their image (their chains find the causes that merge); then
//!   the others; by severity and size in each. Only the first [`CHAIN_CACHE_MAX`] in
//!   that order get a chain: the budget is never spent on a chain the cache would drop
//!   at once.
//! - The cause of an issue is the first node of the main track of its chain. It merges
//!   only when that track is an error and its certainty is certain; a probable cause
//!   never merges (the issue stays apart, its pane says "Probable cause").
//! - Issues that reach the same cause object, with the issue rooted at that object if
//!   there is one (a store not ready), become one issue when they are two or more: its
//!   root is the cause, its title the one of the issue rooted there (else the cause
//!   sentence of the chain rule), its severity the worst, its `since` the earliest, its
//!   affected objects the union of the members' objects and of the objects between the
//!   cause and the start of each member chain (the cause itself counts only when nothing
//!   else is affected). It carries the longest member chain (a Pod start on a tie).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use kd_api::chain::{Certainty, ChainNode, TrackSeverity};
use kd_api::issues::{ChainCause, IssueArea, IssueId, IssueObject, IssueReason, IssueSeverity};
use kd_api::{ChainDocument, Kind, ObjectKey, Scope, UnixMillis};

use super::{AffectedObject, Draft};
use crate::chain::{ChainDependencies, compute_chain_with_dependencies};
use crate::model::State;

/// Most chains kept between recomputes (the representatives past it get none).
pub const CHAIN_CACHE_MAX: usize = 2_048;

/// One cached chain.
#[derive(Debug, Clone)]
struct Cached {
    document: ChainDocument,
    dependencies: ChainDependencies,
    dirty: bool,
}

/// The chains of the representatives, kept until one of their dependencies changes.
#[derive(Debug, Clone, Default)]
pub struct ChainCache {
    entries: HashMap<ObjectKey, Cached>,
}

/// What one merge did (diagnostics, tests).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MergeStats {
    /// Chains computed by this call.
    pub computed: usize,
    /// Chains reused from the cache (fresh).
    pub reused: usize,
    /// Chains reused although one of their dependencies changed (budget spent): they
    /// are computed again at a later call.
    pub stale: usize,
    /// Representatives left without a chain (budget spent).
    pub waiting: usize,
    /// Representatives past `CHAIN_CACHE_MAX`: never given a chain.
    pub beyond: usize,
}

impl MergeStats {
    /// Chains a later call still has to compute (stale or missing, within the cache).
    pub fn pending(&self) -> usize {
        self.stale + self.waiting
    }
}

impl ChainCache {
    /// An empty cache.
    pub fn new() -> Self {
        ChainCache::default()
    }

    /// Marks dirty the chains that read one of `objects` or one of `scopes` (the Pods of
    /// a namespace are the siblings of a Pod chain).
    pub fn invalidate(&mut self, objects: &HashSet<ObjectKey>, scopes: &HashSet<Scope>) {
        let pod_namespaces: HashSet<Option<&str>> = objects
            .iter()
            .filter(|key| key.kind == Kind::Pod)
            .map(|key| key.namespace.as_deref())
            .collect();
        for cached in self.entries.values_mut() {
            if cached.dirty {
                continue;
            }
            let dependencies = &cached.dependencies;
            let object_changed = dependencies.objects.iter().any(|key| objects.contains(key));
            let sibling_changed = dependencies
                .siblings
                .as_ref()
                .is_some_and(|siblings| pod_namespaces.contains(&siblings.namespace.as_deref()));
            let scope_changed = scopes
                .iter()
                .any(|scope| dependencies.depends_on_scope(scope));
            cached.dirty = object_changed || sibling_changed || scope_changed;
        }
    }

    /// Marks every chain dirty (a new state was installed, too many changes to tell).
    pub fn invalidate_all(&mut self) {
        for cached in self.entries.values_mut() {
            cached.dirty = true;
        }
    }

    /// Number of chains kept.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no chain is kept.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The chain of `start`: the cached one when it is still right, else computed when
    /// `budget` allows (then decremented), else the stale cached one, else `None`.
    fn chain(
        &mut self,
        state: &State,
        start: &ObjectKey,
        now: UnixMillis,
        budget: &mut usize,
        stats: &mut MergeStats,
    ) -> Option<&ChainDocument> {
        let fresh = self.entries.get(start).is_some_and(|cached| !cached.dirty);
        if fresh {
            stats.reused += 1;
        } else if *budget > 0 {
            *budget -= 1;
            stats.computed += 1;
            let (document, dependencies) = compute_chain_with_dependencies(state, start, now);
            self.entries.insert(
                start.clone(),
                Cached {
                    document,
                    dependencies,
                    dirty: false,
                },
            );
        } else if self.entries.contains_key(start) {
            stats.stale += 1;
        } else {
            stats.waiting += 1;
        }
        self.entries.get(start).map(|cached| &cached.document)
    }

    /// Keeps the chains of `starts` only (at most [`CHAIN_CACHE_MAX`], as
    /// [`merge`] gives).
    fn retain(&mut self, starts: &HashSet<ObjectKey>) {
        self.entries.retain(|start, _| starts.contains(start));
    }
}

/// The cause of the main track of `document`, with the node of that cause.
pub fn main_cause(document: &ChainDocument) -> Option<(ChainCause, &ChainNode, TrackSeverity)> {
    let track = document.tracks.first()?;
    let first = *track.nodes.first()?;
    let node = document.nodes.iter().find(|node| node.id == first)?;
    Some((
        ChainCause {
            object: node.object.clone(),
            certainty: track.certainty,
            rule: track.rule,
        },
        node,
        track.severity,
    ))
}

/// The certain cause object an issue merges on, from its chain.
fn merge_target(draft: &Draft) -> Option<ObjectKey> {
    let document = draft.issue.chain.as_deref()?;
    let (cause, _, severity) = main_cause(document)?;
    let mergeable = cause.certainty == Certainty::Certain
        && severity == TrackSeverity::Error
        && cause.object.kind != Kind::Owner;
    mergeable.then_some(cause.object)
}

/// The order in which representatives get their chain: the issues the list will most
/// likely send (`sent`: their panes draw the chain), then those whose chain can find a
/// cause that merges (ExternalSecrets, Pods that cannot start or pull their image), then
/// the others; in each, the worst and largest first.
fn chain_priority(
    draft: &Draft,
    sent: bool,
) -> (
    u8,
    std::cmp::Reverse<IssueSeverity>,
    std::cmp::Reverse<usize>,
) {
    let merges = matches!(
        draft.issue.reason,
        IssueReason::ExternalSecretFailing | IssueReason::CannotStart | IssueReason::ImagePull
    );
    let tier = match (sent, merges) {
        (true, _) => 0,
        (false, true) => 1,
        (false, false) => 2,
    };
    (
        tier,
        std::cmp::Reverse(draft.issue.severity),
        std::cmp::Reverse(draft.objects.len()),
    )
}

/// The drafts the list will most likely send, before the merges: in list order
/// (severity, affected objects, the oldest), the places of the Open tab as the list
/// gives them ([`super::open_places`]): the first Critical ones, then the first Needs
/// attention ones, which keep their places however many Critical issues there are.
fn likely_sent(drafts: &[Draft]) -> Vec<bool> {
    let mut open: Vec<usize> = (0..drafts.len())
        .filter(|index| drafts[*index].issue.severity.is_open())
        .collect();
    open.sort_by(|a, b| {
        let (a, b) = (&drafts[*a], &drafts[*b]);
        b.issue
            .severity
            .cmp(&a.issue.severity)
            .then_with(|| b.objects.len().cmp(&a.objects.len()))
            .then_with(|| match (a.issue.since, b.issue.since) {
                (Some(a), Some(b)) => a.cmp(&b),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            })
            .then_with(|| a.issue.id.cmp(&b.issue.id))
    });
    let critical = open
        .iter()
        .filter(|index| drafts[**index].issue.severity == IssueSeverity::Critical)
        .count();
    let (mut critical_places, mut attention_places) =
        super::open_places(critical, open.len() - critical);
    let mut sent = vec![false; drafts.len()];
    for index in open {
        let places = if drafts[index].issue.severity == IssueSeverity::Critical {
            &mut critical_places
        } else {
            &mut attention_places
        };
        if *places > 0 {
            *places -= 1;
            sent[index] = true;
        }
    }
    sent
}

/// Phase 2 on the drafts of phase 1: their chains (at most `budget` computed), then the
/// merges. The drafts that merged are replaced by their merged issue.
pub fn merge(
    mut drafts: Vec<Draft>,
    state: &State,
    cache: &mut ChainCache,
    budget: usize,
    now: UnixMillis,
) -> (Vec<Draft>, MergeStats) {
    let mut stats = MergeStats::default();
    let sent = likely_sent(&drafts);
    let mut order: Vec<usize> = (0..drafts.len())
        .filter(|index| {
            let draft = &drafts[*index];
            draft.issue.severity.is_open() && draft.representative.is_some()
        })
        .collect();
    order.sort_by(|a, b| {
        chain_priority(&drafts[*a], sent[*a])
            .cmp(&chain_priority(&drafts[*b], sent[*b]))
            .then_with(|| drafts[*a].issue.id.cmp(&drafts[*b].issue.id))
    });
    let mut budget = budget;
    let mut starts: HashSet<ObjectKey> = HashSet::with_capacity(order.len().min(CHAIN_CACHE_MAX));
    for index in order {
        let Some(start) = drafts[index].representative.clone() else {
            continue;
        };
        // Past the size of the cache: no chain (it would be dropped at once).
        if starts.len() >= CHAIN_CACHE_MAX && !starts.contains(&start) {
            stats.beyond += 1;
            continue;
        }
        let chain = cache
            .chain(state, &start, now, &mut budget, &mut stats)
            .cloned();
        starts.insert(start);
        if let Some(document) = chain {
            drafts[index].issue.chain_cause = main_cause(&document).map(|(cause, _, _)| cause);
            drafts[index].issue.chain = Some(Box::new(document));
        }
    }
    cache.retain(&starts);

    // The issues reaching each certain cause, and those rooted at it.
    let targets: Vec<Option<ObjectKey>> = drafts.iter().map(merge_target).collect();
    let mut groups: BTreeMap<ObjectKey, BTreeSet<usize>> = BTreeMap::new();
    for (index, target) in targets.iter().enumerate() {
        if let Some(target) = target {
            groups.entry(target.clone()).or_default().insert(index);
        }
    }
    for (index, draft) in drafts.iter().enumerate() {
        let own = &draft.issue.cause.key;
        let rooted_here = targets[index].as_ref().is_none_or(|target| target == own);
        if rooted_here && let Some(group) = groups.get_mut(own) {
            group.insert(index);
        }
    }
    let mut merged_away: BTreeSet<usize> = BTreeSet::new();
    let mut merged: Vec<Draft> = Vec::new();
    for (cause, members) in groups {
        let members: Vec<usize> = members
            .into_iter()
            .filter(|index| !merged_away.contains(index))
            .collect();
        if members.len() < 2 {
            continue;
        }
        merged_away.extend(members.iter().copied());
        let group: Vec<&Draft> = members.iter().map(|index| &drafts[*index]).collect();
        merged.push(merged_draft(&cause, &group));
    }
    let mut kept: Vec<Draft> = drafts
        .into_iter()
        .enumerate()
        .filter(|(index, _)| !merged_away.contains(index))
        .map(|(_, draft)| draft)
        .collect();
    kept.extend(merged);
    (kept, stats)
}

/// The sidebar section of a cause kind.
fn area_of(kind: Kind) -> IssueArea {
    match kind {
        Kind::ExternalSecret | Kind::SecretStore | Kind::ClusterSecretStore => {
            IssueArea::ExternalSecrets
        }
        Kind::Secret | Kind::ConfigMap => IssueArea::Configuration,
        Kind::Pod | Kind::Owner | Kind::Event | Kind::Resource(_) => IssueArea::Workloads,
    }
}

/// The Kubernetes kind of a chain node.
fn node_kind(node: &ChainNode) -> String {
    match (&node.owner_kind, node.object.kind) {
        (Some(owner), Kind::Owner) => owner.clone(),
        (_, kind) => kind.as_str().to_string(),
    }
}

/// The merged issue of `members`, rooted at `cause`.
fn merged_draft(cause: &ObjectKey, members: &[&Draft]) -> Draft {
    // The member whose chain is drawn: the longest main track, a Pod start on a tie.
    let chosen = members
        .iter()
        .filter(|member| member.issue.chain.is_some())
        .max_by_key(|member| {
            let document = member.issue.chain.as_deref();
            let length = document
                .and_then(|document| document.tracks.first())
                .map_or(0, |track| track.nodes.len());
            let pod_start = document.is_some_and(|document| document.start.kind == Kind::Pod);
            (
                length,
                pod_start,
                std::cmp::Reverse(member.issue.id.clone()),
            )
        })
        .copied();
    let base = members
        .iter()
        .filter(|member| &member.issue.cause.key == cause)
        .max_by_key(|member| member.issue.severity)
        .copied();
    let mut draft = match base {
        Some(base) => {
            let mut draft = Draft::new(
                base.issue.reason,
                base.issue.severity,
                base.issue.area,
                base.issue.cause.clone(),
            );
            draft.issue.id = base.issue.id.clone();
            draft.issue.facts = base.issue.facts.clone();
            draft
        }
        None => {
            let node = chosen
                .and_then(|member| member.issue.chain.as_deref())
                .and_then(|document| main_cause(document).map(|(_, node, _)| node.clone()));
            let rule = chosen
                .and_then(|member| member.issue.chain_cause.as_ref())
                .map(|cause| cause.rule);
            let object = IssueObject {
                key: cause.clone(),
                kind: node
                    .as_ref()
                    .map_or_else(|| cause.kind.as_str().to_string(), node_kind),
                state: node.as_ref().and_then(|node| node.condition_reason.clone()),
                message: node
                    .as_ref()
                    .and_then(|node| node.raw_message.as_deref())
                    .and_then(super::issue_message),
                message_at: node.as_ref().and_then(|node| node.message_at),
            };
            let mut draft = Draft::new(
                IssueReason::ChainCause,
                members
                    .iter()
                    .map(|member| member.issue.severity)
                    .max()
                    .unwrap_or_default(),
                area_of(cause.kind),
                object,
            );
            draft.issue.facts.chain_rule = node.as_ref().and_then(|node| node.rule).or(rule);
            draft.issue.facts.chain_params = node.map(|node| node.params).unwrap_or_default();
            draft
        }
    };
    draft.issue.severity = members
        .iter()
        .map(|member| member.issue.severity)
        .max()
        .unwrap_or(draft.issue.severity);
    for member in members {
        draft.since_at(member.issue.since);
        draft.issue.warnings = draft.issue.warnings.saturating_add(member.issue.warnings);
        for (key, object) in &member.objects {
            draft.affect(key.clone(), &object.kind, object.reason);
        }
        draft
            .event_objects
            .extend(member.event_objects.iter().cloned());
        // The objects between the cause and the start of the member chain.
        if let Some(document) = member.issue.chain.as_deref()
            && let Some(track) = document.tracks.first()
        {
            for id in track.nodes.iter().skip(1) {
                let Some(node) = document.nodes.iter().find(|node| node.id == *id) else {
                    continue;
                };
                if node.object.kind == Kind::Owner {
                    continue;
                }
                draft.affect(node.object.clone(), &node_kind(node), None);
            }
        }
    }
    // The cause counts only when nothing else is affected.
    draft.objects.remove(cause);
    if draft.objects.is_empty() {
        let kind = draft.issue.cause.kind.clone();
        draft.objects.insert(
            cause.clone(),
            AffectedObject {
                kind,
                reason: Some(draft.issue.reason),
            },
        );
    }
    let mut ids: Vec<IssueId> = members
        .iter()
        .map(|member| member.issue.id.clone())
        .collect();
    ids.sort();
    ids.dedup();
    draft.issue.members = ids;
    if let Some(chosen) = chosen {
        draft.issue.chain.clone_from(&chosen.issue.chain);
        draft
            .issue
            .chain_cause
            .clone_from(&chosen.issue.chain_cause);
        draft.representative.clone_from(&chosen.representative);
    }
    if draft.issue.reason == IssueReason::ChainCause {
        draft.issue.id = IssueId::new(&draft.issue.cause.kind, cause, IssueReason::ChainCause);
    }
    draft
}
