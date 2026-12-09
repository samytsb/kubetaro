//! The relation graph and the "Why?" chain rules.
//!
//! Input: a [`State`] (built from model fixtures in tests, never from decoders) and a
//! starting object. Output: a [`ChainDocument`] with codes and parameters only.
//!
//! Edges: Pod to Secret (secret and projected volumes, `secretKeyRef`,
//! `envFrom[].secretRef`, `imagePullSecrets`), Pod to ConfigMap (same for ConfigMaps),
//! ExternalSecret to Secret (`spec.target.name`, default the ExternalSecret name, plus the
//! ownerReference with `creationPolicy: Owner`; by name for `Merge` and `Orphan`; none for
//! `None`), ExternalSecret to store (`spec.secretStoreRef`), Pod to its direct owner.
//!
//! Rules, by priority ([`kd_api::codes::RULE_PRIORITY`]): Secret absent (asserted only with
//! a live Secret watch of the namespace, else probable), key absent with sync failed, key
//! not mapped, cause undetermined, stale Secret (warning). Effects: a non optional
//! `secretKeyRef` gives `CreateContainerConfigError`, a volume `items[].key` gives
//! `FailedMount`, `optional: true` gives no error. A Secret is never blamed without a
//! kubelet message or an Event that names it. Never "no anomaly" with undecoded objects
//! on a crossed kind: [`kd_api::chain::ChainOutcome::IncompleteDecode`].
//!
//! How a chain is built:
//! 1. `pod_chain` or `es_chain` adds the nodes and edges of the start, and records every
//!    rule that fired as a finding (rule, blamed node, path, fixes);
//! 2. `assemble` sorts the findings (errors first, then by rule priority), keeps the
//!    first as the main track, folds the findings that add nothing new into it, and
//!    assigns node ids in key order.
//!
//! Depends only on [`crate::model`] and `kd-api` (never on decoders or tables).

mod assemble;
mod draft;
mod es_chain;
mod eso_branch;
mod evidence;
mod lookup;
mod pod_chain;
mod pod_node;
mod references;

use std::collections::BTreeSet;
use std::mem::discriminant;

use kd_api::chain::{Certainty, ChainOutcome};
use kd_api::{ChainDocument, Code, Kind, ObjectKey, Scope, UnixMillis};

use crate::model::State;

use self::assemble::assemble;
use self::draft::{ChainDraft, NodeDraft};
use self::lookup::{Presence, is_certain, lookup, node_freshness, present_freshness};

pub use self::pod_node::MAX_GROUP_MEMBERS;

/// Minimum time between two computations of the same chain.
pub const RECOMPUTE_INTERVAL_MS: i64 = 250;

/// Computes the chain of `start` (a Pod or an ExternalSecret) on all available data,
/// offline included. Deterministic: the same state gives the same document, whatever the
/// order of the deltas that built it.
///
/// Another kind of start, or a start missing from the state, gives
/// [`ChainOutcome::StartNotFound`] (or [`ChainOutcome::IncompleteDecode`] when the start
/// exists but could not be decoded).
pub fn compute_chain(state: &State, start: &ObjectKey, now: UnixMillis) -> ChainDocument {
    compute_chain_with_dependencies(state, start, now).0
}

/// Computes the chain of `start` like [`compute_chain`], and what it depends on, so that
/// the engine recomputes it only when one of its own dependencies changes.
pub fn compute_chain_with_dependencies(
    state: &State,
    start: &ObjectKey,
    now: UnixMillis,
) -> (ChainDocument, ChainDependencies) {
    match chain_draft(state, start, now) {
        Some(draft) => {
            let dependencies = ChainDependencies::of_draft(&draft);
            (assemble(state, draft, now), dependencies)
        }
        None => (
            start_not_found(state, start, now),
            ChainDependencies::of_missing_start(start),
        ),
    }
}

/// The draft of the chain of `start`, `None` when the start is not found.
fn chain_draft(state: &State, start: &ObjectKey, now: UnixMillis) -> Option<ChainDraft> {
    match start.kind {
        Kind::Pod => match state.pods.get(start) {
            Some(pod) => Some(pod_chain::pod_chain(state, start, pod, now)),
            None => missing_start(state, start, lookup(state, &state.pods, start), now),
        },
        Kind::ExternalSecret => match state.external_secrets.get(start) {
            Some(external_secret) => Some(es_chain::external_secret_chain(
                state,
                start,
                external_secret,
                now,
            )),
            None => {
                let presence = lookup(state, &state.external_secrets, start);
                missing_start(state, start, presence, now)
            }
        },
        _ => None,
    }
}

/// The draft of a start that is not in the state: a raw node when it could not be
/// decoded, else `None` (not found).
fn missing_start<T>(
    state: &State,
    start: &ObjectKey,
    presence: Presence<'_, T>,
    now: UnixMillis,
) -> Option<ChainDraft> {
    let Presence::Undecoded { api_version } = presence else {
        return None;
    };
    let mut draft = ChainDraft::new(start);
    draft.cross_object(start);
    let freshness = node_freshness(state, start, &presence, now);
    let mut node = NodeDraft::new(start.clone(), Code::ReasonObjectUndecoded, freshness);
    node.undecoded_version = api_version.map(str::to_string);
    draft.add_node(node);
    Some(draft)
}

/// A document without nodes for a start that does not exist; its label tells how fresh
/// the source of the start is.
fn start_not_found(state: &State, start: &ObjectKey, now: UnixMillis) -> ChainDocument {
    let mut document = assemble(state, ChainDraft::new(start), now);
    document.outcome = ChainOutcome::StartNotFound;
    let source = present_freshness(state.freshness_for(start.kind, start.namespace.as_deref()));
    document.label.all_live = is_certain(&source);
    if !document.label.all_live {
        document.label.based_on = source.dated_at();
    }
    document
}

/// What a chain read, so that the engine recomputes it only when one of its own
/// dependencies changes.
///
/// The engine maps an Event to the object it is about, and an ExternalSecret to the
/// Secret it targets, before it asks [`ChainDependencies::depends_on_object`]: a new
/// ExternalSecret that targets a Secret of the chain changes the chain.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChainDependencies {
    /// The objects of the nodes (present, or looked up and absent) and the start. Owners
    /// are left out: they are not watched in v0.1.
    pub objects: BTreeSet<ObjectKey>,
    /// The source scopes the chain crossed: their freshness and their undecoded records
    /// change the verdicts, the outcome and the global label.
    pub scopes: BTreeSet<Scope>,
    /// The scope of the siblings of the start (the Pods of its namespace), when it has
    /// an owner: a change of any Pod there can change the group counts, siblings beyond
    /// [`MAX_GROUP_MEMBERS`] included.
    pub siblings: Option<Scope>,
}

impl ChainDependencies {
    /// The dependencies of a chain being built.
    fn of_draft(draft: &ChainDraft) -> Self {
        let objects = draft
            .nodes
            .keys()
            .filter(|key| key.kind != Kind::Owner)
            .cloned()
            .chain(std::iter::once(draft.start.clone()))
            .collect();
        ChainDependencies {
            objects,
            scopes: draft.crossed.clone(),
            siblings: draft.siblings.clone(),
        }
    }

    /// The dependencies of a start that was not found: the start itself, and the
    /// freshness of its source scope (it gives the label).
    fn of_missing_start(start: &ObjectKey) -> Self {
        ChainDependencies {
            objects: BTreeSet::from([start.clone()]),
            scopes: BTreeSet::from([scope_of(start)]),
            siblings: None,
        }
    }

    /// Whether a change of the object `key` (added, updated or removed) can change the
    /// chain.
    pub fn depends_on_object(&self, key: &ObjectKey) -> bool {
        let is_sibling = self
            .siblings
            .as_ref()
            .is_some_and(|siblings| *siblings == scope_of(key));
        self.objects.contains(key) || is_sibling
    }

    /// Whether a change of the freshness or of the undecoded records of `scope` can
    /// change the chain.
    ///
    /// A cluster-wide scope and a namespace scope of the same kind depend on each other:
    /// the freshness of a namespace falls back on the cluster-wide one, and the undecoded
    /// count of a cluster-wide scope sums every namespace.
    pub fn depends_on_scope(&self, scope: &Scope) -> bool {
        self.scopes.iter().any(|crossed| {
            crossed.kind == scope.kind
                && (crossed.namespace == scope.namespace
                    || crossed.namespace.is_none()
                    || scope.namespace.is_none())
        })
    }
}

/// The source scope of an object.
fn scope_of(key: &ObjectKey) -> Scope {
    Scope {
        kind: key.kind,
        namespace: key.namespace.clone(),
    }
}

/// Sets `label.conclusion_updated_at` on `next` when its main conclusion differs from
/// `previous` ("Conclusion updated at HH:MM").
///
/// The main conclusion is the outcome, plus the rule, cause and certainty of the main
/// track. When it did not change, `next` keeps the time set on `previous`. A chain with
/// another start is a new chain: nothing is marked.
pub fn mark_conclusion_change(previous: &ChainDocument, next: &mut ChainDocument, now: UnixMillis) {
    if previous.start != next.start {
        next.label.conclusion_updated_at = None;
        return;
    }
    next.label.conclusion_updated_at = if conclusion(previous) == conclusion(next) {
        previous.label.conclusion_updated_at
    } else {
        Some(now)
    };
}

/// What the panel shows as the conclusion of a chain.
#[derive(Debug, PartialEq, Eq)]
struct Conclusion<'a> {
    outcome: std::mem::Discriminant<ChainOutcome>,
    rule: Option<Code>,
    cause: Option<&'a ObjectKey>,
    certainty: Option<Certainty>,
}

fn conclusion(document: &ChainDocument) -> Conclusion<'_> {
    let main = document.tracks.first();
    let cause = main
        .and_then(|track| track.nodes.first())
        .and_then(|id| document.nodes.iter().find(|node| node.id == *id))
        .map(|node| &node.object);
    Conclusion {
        outcome: discriminant(&document.outcome),
        rule: main.map(|track| track.rule),
        cause,
        certainty: main.map(|track| track.certainty),
    }
}

/// Decides when a requested chain may be recomputed: at most every
/// [`RECOMPUTE_INTERVAL_MS`], and only after one of its dependencies changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainThrottle {
    last_run_at: Option<UnixMillis>,
    dirty: bool,
}

impl Default for ChainThrottle {
    /// The same as [`ChainThrottle::new`]: the first computation is allowed at once.
    fn default() -> Self {
        Self::new()
    }
}

impl ChainThrottle {
    /// A throttle that allows the first computation at once.
    pub fn new() -> Self {
        ChainThrottle {
            last_run_at: None,
            dirty: true,
        }
    }

    /// Records that a dependency changed.
    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    /// Whether the chain should be recomputed at `now`; when it returns `true`, the
    /// computation is recorded as done.
    pub fn should_run(&mut self, now: UnixMillis) -> bool {
        let interval_elapsed = self
            .last_run_at
            .is_none_or(|last| now - last >= RECOMPUTE_INTERVAL_MS);
        if self.dirty && interval_elapsed {
            self.dirty = false;
            self.last_run_at = Some(now);
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn throttle_runs_at_most_every_interval_and_only_when_dirty() {
        let mut throttle = ChainThrottle::new();
        assert!(throttle.should_run(0));
        assert!(!throttle.should_run(10));
        throttle.mark_dirty();
        assert!(!throttle.should_run(100));
        assert!(throttle.should_run(RECOMPUTE_INTERVAL_MS));
        assert!(!throttle.should_run(10 * RECOMPUTE_INTERVAL_MS));
    }

    #[test]
    fn a_missing_start_is_not_found() {
        let state = State::new();
        let start = ObjectKey::namespaced(Kind::Pod, "payments", "api-0");
        let document = compute_chain(&state, &start, 5);
        assert_eq!(document.outcome, ChainOutcome::StartNotFound);
        assert!(document.nodes.is_empty());
        assert!(!document.label.all_live);
    }

    #[test]
    fn a_missing_start_depends_on_itself_and_its_scope() {
        let state = State::new();
        let start = ObjectKey::namespaced(Kind::Pod, "payments", "api-0");
        let (_, dependencies) = compute_chain_with_dependencies(&state, &start, 5);
        assert_eq!(dependencies.objects, BTreeSet::from([start.clone()]));
        assert!(dependencies.depends_on_object(&start));
        let sibling = ObjectKey::namespaced(Kind::Pod, "payments", "api-1");
        assert!(!dependencies.depends_on_object(&sibling));
        assert!(dependencies.depends_on_scope(&scope_of(&start)));
        assert!(dependencies.depends_on_scope(&Scope {
            kind: Kind::Pod,
            namespace: None,
        }));
        assert!(!dependencies.depends_on_scope(&Scope {
            kind: Kind::Secret,
            namespace: Some("payments".to_string()),
        }));
    }
}
