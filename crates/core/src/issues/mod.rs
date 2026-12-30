//! The issue list of the Issues screen ([`kd_api::issues`]): failing objects grouped by
//! root cause, from what the engine already holds.
//!
//! - **Phase 1** ([`phase_one`]): one issue per problem from the state (failing Pods
//!   grouped by controller owner and reason, ExternalSecrets failing or late, stores not
//!   ready) and from the periodic readings of the live host (Deployments with
//!   unavailable replicas, Nodes `NotReady`, pending claims, Argo CD Applications,
//!   cert-manager Certificates). Warning Events give the earliest `since` and the
//!   warning counts of the issues whose objects they name. A Deployment of the readings
//!   that is also the owner of a Pod group is folded into that group. An object that does
//!   not go away is an issue of its own, watched ([`deletion`]), and so is a claim whose volume
//!   is nearly full ([`FullVolume`], which the host asks a Prometheus for).
//! - **Phase 2** ([`merge`]): the "Why?" chain of one representative per open issue
//!   whose root the chain covers (a failing Pod of the group, the ExternalSecret),
//!   computed from the state only with [`crate::chain::compute_chain_with_dependencies`]
//!   (no chain request, no namespace of interest, nothing sent), at most
//!   [`kd_api::issues::ISSUES_MAX_CHAINS`] per recompute and cached until one of their
//!   dependencies changes. Issues whose main track ends on the same certain cause object
//!   (an error track) become one issue rooted at that object.
//! - [`IssueTracker`] (owned by the engine): recomputes the list at most every
//!   [`kd_api::issues::ISSUES_INTERVAL_MS`] when an input changed (and every
//!   [`kd_api::issues::ISSUES_REFRESH_MS`] for the states that change with time), keeps
//!   the time it first saw each issue (the `since` of the issues the cluster gives no
//!   time for), and the issues resolved since local midnight or the start of the app.
//!
//! Nothing here sends a request or changes what the host watches; nothing holds a Secret
//! value (a Secret is a key).

pub(crate) mod deletion;
mod events;
mod merge;
mod pods;
mod sources;
mod tracker;
mod volumes;

pub(crate) use pods::{CRASH_LOOP_WINDOW_MS, deployment_of, runs_between_crashes};

use std::collections::BTreeMap;

use kd_api::issues::{
    Affected, AffectedPart, ISSUE_MAX_SAMPLE, ISSUE_MESSAGE_MAX_CHARS, ISSUES_MAX_OPEN,
    ISSUES_MIN_NEEDS_ATTENTION, Issue, IssueArea, IssueFacts, IssueId, IssueObject, IssueReason,
    IssueSeverity,
};
use kd_api::overview::KindReadings;
use kd_api::resources::ResourceId;
use kd_api::text::display_safe;
use kd_api::{Kind, ObjectKey, UnixMillis};

use crate::model::State;

pub use self::merge::{ChainCache, MergeStats, main_cause, merge};
pub(crate) use self::pods::{PodOwner, PodProblem, not_ready_since, pod_owner, pod_problem};
pub use self::tracker::{IssueMemory, IssueTiming, IssueTracker, RESOLVE_AFTER_MS};
pub use self::volumes::FullVolume;

/// The key of an object of the generic browser (`group`, `plural`).
pub(crate) fn resource_key(
    group: &str,
    plural: &str,
    namespace: Option<&str>,
    name: &str,
) -> ObjectKey {
    ObjectKey {
        kind: Kind::Resource(ResourceId::of(group, plural)),
        namespace: namespace.map(str::to_string),
        name: name.to_string(),
    }
}

/// A message of the cluster as an issue carries it: sanitized for display, trimmed, cut
/// at [`ISSUE_MESSAGE_MAX_CHARS`]; `None` when blank.
pub(crate) fn issue_message(text: &str) -> Option<String> {
    let text = display_safe(text.trim());
    if text.is_empty() {
        return None;
    }
    Some(match text.char_indices().nth(ISSUE_MESSAGE_MAX_CHARS) {
        Some((cut, _)) => format!("{}…", &text[..cut]),
        None => text.into_owned(),
    })
}

/// The places of the Open tab, out of `critical` Critical and `attention` Needs
/// attention issues: how many of each the list sends. At most [`ISSUES_MAX_OPEN`] in
/// all, of which the Needs attention issues keep [`ISSUES_MIN_NEEDS_ATTENTION`] when
/// there are that many. Phase 2 serves the chains of these places first.
pub(crate) fn open_places(critical: usize, attention: usize) -> (usize, usize) {
    let critical_places = critical.min(ISSUES_MAX_OPEN - attention.min(ISSUES_MIN_NEEDS_ATTENTION));
    let attention_places = attention.min(ISSUES_MAX_OPEN - critical_places);
    (critical_places, attention_places)
}

/// One affected object: its Kubernetes kind, and what it suffers from when it fails
/// itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AffectedObject {
    /// The Kubernetes kind (`Pod`).
    pub kind: String,
    /// Its own failure, if any.
    pub reason: Option<IssueReason>,
}

/// An issue being built: the issue, every object it affects (the sample and counts are
/// made from them at the end), the start of its chain, the other objects whose Warning
/// Events concern it, and the Warning Events of them all.
#[derive(Debug, Clone, PartialEq)]
pub struct Draft {
    /// The issue (its `affected` and its `warnings` are filled by [`Draft::finish`]).
    pub issue: Issue,
    /// Every affected object.
    pub objects: BTreeMap<ObjectKey, AffectedObject>,
    /// The start of its chain (a Pod or an ExternalSecret), for phase 2.
    pub representative: Option<ObjectKey>,
    /// More objects (kind, namespace, name) whose Warning Events concern the issue (the
    /// ReplicaSet of a Pod group folded into its Deployment).
    pub event_objects: Vec<EventObject>,
    /// The occurrences of the Warning Events of each object that has some, so that a merge
    /// counts an object of two of its members once.
    pub warnings: BTreeMap<EventObject, u32>,
}

/// An object as an Event names it: kind, namespace, name.
pub type EventObject = (String, Option<String>, String);

impl Draft {
    /// A draft of `reason` on `cause`, with no affected object yet.
    pub(crate) fn new(
        reason: IssueReason,
        severity: IssueSeverity,
        area: IssueArea,
        cause: IssueObject,
    ) -> Draft {
        Draft {
            issue: Issue {
                id: IssueId::new(&cause.kind, &cause.key, reason),
                severity,
                reason,
                area,
                cause,
                facts: IssueFacts::default(),
                since: None,
                since_observed: false,
                affected: Affected::default(),
                warnings: 0,
                members: Vec::new(),
                chain: None,
                chain_cause: None,
            },
            objects: BTreeMap::new(),
            representative: None,
            event_objects: Vec::new(),
            warnings: BTreeMap::new(),
        }
    }

    /// Adds an affected object.
    pub(crate) fn affect(&mut self, key: ObjectKey, kind: &str, reason: Option<IssueReason>) {
        let entry = self.objects.entry(key).or_insert(AffectedObject {
            kind: kind.to_string(),
            reason: None,
        });
        if entry.reason.is_none() {
            entry.reason = reason;
        }
    }

    /// Moves `since` earlier to `at`.
    pub(crate) fn since_at(&mut self, at: Option<UnixMillis>) {
        if let Some(at) = at {
            self.issue.since = Some(self.issue.since.map_or(at, |since| since.min(at)));
        }
    }

    /// The issue with its warnings and its affected objects counted: every object, the first
    /// [`ISSUE_MAX_SAMPLE`] keys, and the count by kind and state (Pods first, then the
    /// largest).
    pub fn finish(mut self) -> Issue {
        self.issue.affected = affected_of(&self.objects);
        self.issue.warnings = self.warnings.values().copied().fold(0, u32::saturating_add);
        self.issue
    }
}

/// The [`Affected`] of a set of objects.
pub(crate) fn affected_of(objects: &BTreeMap<ObjectKey, AffectedObject>) -> Affected {
    let mut parts: BTreeMap<(String, Option<IssueReason>), u32> = BTreeMap::new();
    for object in objects.values() {
        *parts
            .entry((object.kind.clone(), object.reason))
            .or_default() += 1;
    }
    let mut breakdown: Vec<AffectedPart> = parts
        .into_iter()
        .map(|((kind, reason), count)| AffectedPart {
            kind,
            reason,
            count,
        })
        .collect();
    breakdown.sort_by(|a, b| {
        (b.kind == "Pod")
            .cmp(&(a.kind == "Pod"))
            .then_with(|| b.reason.is_some().cmp(&a.reason.is_some()))
            .then_with(|| b.count.cmp(&a.count))
            .then_with(|| a.kind.cmp(&b.kind))
            .then_with(|| a.reason.cmp(&b.reason))
    });
    Affected {
        count: u32::try_from(objects.len()).unwrap_or(u32::MAX),
        sample: objects.keys().take(ISSUE_MAX_SAMPLE).cloned().collect(),
        breakdown,
    }
}

/// Phase 1: every issue of the state and of the readings at `now`, Warning Events
/// applied, Deployments of the readings folded into the Pod groups they own. Not
/// merged, not sorted; `since` is `None` where the cluster gives no time.
pub fn phase_one(state: &State, readings: &KindReadings, now: UnixMillis) -> Vec<Draft> {
    let mut drafts = pods::pod_issues(state, now);
    drafts.extend(sources::eso_issues(state, now));
    let reading_drafts = sources::reading_issues(readings, now);
    for draft in reading_drafts {
        let owner_group = drafts.iter_mut().find(|known| {
            known.issue.cause.key == draft.issue.cause.key
                && known.issue.area == IssueArea::Workloads
                && known.representative.is_some()
        });
        match owner_group {
            Some(group) => {
                // The Pods say more than the Deployment: their group stays, with the
                // replicas and the worse severity.
                group.issue.severity = group.issue.severity.max(draft.issue.severity);
                if group.issue.facts.replicas.is_none() {
                    group.issue.facts.replicas = draft.issue.facts.replicas;
                }
            }
            None => drafts.push(draft),
        }
    }
    events::apply_warnings(state, &mut drafts);
    pods::settle_unschedulable(&mut drafts, now);
    drafts
}

/// What the issue list reads from the periodic readings: the value of each reading it
/// uses and whether it is refused, without the time of the reading. Two readings that
/// say the same give the same issues.
#[derive(Debug, Clone, PartialEq)]
pub struct IssueReadings {
    deployments: (Option<kd_api::overview::DeploymentCounts>, bool),
    nodes: (Option<kd_api::overview::NodeCounts>, bool),
    claims: (Option<kd_api::overview::PvcCounts>, bool),
    applications: (Option<kd_api::overview::ApplicationCounts>, bool),
    certificates: (Option<kd_api::overview::CertificateCounts>, bool),
}

impl IssueReadings {
    /// What the issue list reads from `readings`.
    pub fn of(readings: &KindReadings) -> Self {
        fn part<T: Clone>(reading: &kd_api::overview::Reading<T>) -> (Option<T>, bool) {
            (
                reading.value().cloned(),
                matches!(reading, kd_api::overview::Reading::Forbidden { .. }),
            )
        }
        IssueReadings {
            deployments: part(&readings.deployments),
            nodes: part(&readings.nodes),
            claims: part(&readings.persistent_volume_claims),
            applications: part(&readings.applications),
            certificates: part(&readings.certificates),
        }
    }
}

/// The sources of the list that are refused (403).
pub fn unreadable_sources(
    state: &State,
    readings: &KindReadings,
) -> Vec<kd_api::issues::IssueSource> {
    sources::unreadable(state, readings)
}

/// The freshness of the Pod source as a whole: live when one Pod scope is live, else the
/// best of the others ([`kd_api::Freshness::Untracked`] when no Pod was ever listed).
pub fn pod_freshness(state: &State) -> kd_api::Freshness {
    use kd_api::Freshness;
    let rank = |freshness: &Freshness| match freshness {
        Freshness::Live => 5,
        Freshness::PossiblyStale { .. } => 4,
        Freshness::Cache { .. } => 3,
        Freshness::Forbidden { .. } => 2,
        Freshness::Absent { .. } | Freshness::AbsentUnconfirmed { .. } => 1,
        Freshness::Untracked => 0,
    };
    state
        .freshness
        .iter()
        .filter(|(scope, _)| scope.kind == Kind::Pod)
        .map(|(_, freshness)| freshness)
        .max_by_key(|freshness| rank(freshness))
        .cloned()
        .unwrap_or(Freshness::Untracked)
}

#[cfg(test)]
mod tests;
