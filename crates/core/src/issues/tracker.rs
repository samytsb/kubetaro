//! The issue list of an engine, kept up to date: recompute throttle, first-seen times and
//! the issues resolved today.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use jiff::tz::TimeZone;
use kd_api::issues::{
    ISSUES_INTERVAL_MS, ISSUES_MAX_CHAINS, ISSUES_MAX_RESOLVED, ISSUES_MAX_WATCHING,
    ISSUES_REFRESH_MS, Issue, IssueCounts, IssueId, IssueList, IssueReason, IssueSeverity,
    IssueSource, ResolvedIssue, issue_order,
};
use kd_api::overview::{DeletingObject, KindReadings};
use kd_api::time::is_due;
use kd_api::{Kind, ObjectKey, Scope, UnixMillis};

use super::deletion::stuck_issues;
use super::merge::{ChainCache, MergeStats, merge};
use super::volumes::{FullVolume, full_volumes};
use super::{Answers, Draft, open_places, phase_one, pod_freshness};
use crate::model::State;

/// Above this many changed objects between two recomputes, every chain is treated as
/// changed (cheaper than checking each).
const MAX_CHANGED_OBJECTS: usize = 20_000;

/// Resolved issues kept in memory (the list sends the newest
/// [`ISSUES_MAX_RESOLVED`]).
const MAX_RESOLVED_KEPT: usize = 200;

/// An issue resolves only after it was seen in this many recomputes: a state seen once
/// between two recomputes is not "resolved today".
const MIN_COMPUTES_BEFORE_RESOLVED: u32 = 2;

/// An open issue resolves only once it has been gone for this long, without coming
/// back (and in at least two recomputes: the one that missed it, then one at the end
/// of the wait): a Pod the controller replaces or a watch that recovers is not
/// "resolved today". It is dated from the recompute that first missed it.
pub const RESOLVE_AFTER_MS: kd_api::time::DurationMillis = 60_000;

/// The source an issue of `reason` comes from (`None`: a merged issue whose cause is
/// no issue of its own, an object of any source that does not go away, or a volume the
/// Prometheus measured).
fn source_of(reason: IssueReason) -> Option<IssueSource> {
    use IssueReason as R;
    Some(match reason {
        R::SecretStoreDenied | R::SecretStoreNotReady => IssueSource::SecretStores,
        R::ExternalSecretFailing | R::ExternalSecretLate => IssueSource::ExternalSecrets,
        R::CrashLoopBackOff
        | R::ImagePull
        | R::CannotStart
        | R::ContainerFailed
        | R::Evicted
        | R::Unschedulable => IssueSource::Pods,
        R::DeploymentUnavailable => IssueSource::Deployments,
        R::NodeNotReady => IssueSource::Nodes,
        R::ClaimPending => IssueSource::PersistentVolumeClaims,
        R::CertificateNotReady
        | R::CertificateNeverIssued
        | R::CertificateRenewalOverdue
        | R::CertificateExpired
        | R::CertificateExpiring => IssueSource::Certificates,
        R::ApplicationDegraded
        | R::ApplicationMissing
        | R::ApplicationOutOfSync
        | R::ApplicationProgressing
        | R::ApplicationSuspended => IssueSource::Applications,
        R::StuckDeletion | R::VolumeNearlyFull | R::ChainCause | R::Unknown => return None,
    })
}

/// The periodic reading that tells `issue`: the one of its reason, and for an object that
/// does not go away the one of its kind. `None` for what a watch tells: refused, it keeps its
/// objects, so their issues stay.
fn read_by(issue: &Issue) -> Option<IssueSource> {
    use IssueSource as S;
    if issue.reason == IssueReason::StuckDeletion {
        return match issue.cause.kind.as_str() {
            "PersistentVolumeClaim" => Some(S::PersistentVolumeClaims),
            "Application" => Some(S::Applications),
            "Certificate" => Some(S::Certificates),
            _ => None,
        };
    }
    source_of(issue.reason)
        .filter(|source| !matches!(source, S::Pods | S::ExternalSecrets | S::SecretStores))
}

/// Whether `issue` is a group of failing Pods.
fn is_pod_group(issue: &Issue) -> bool {
    source_of(issue.reason) == Some(IssueSource::Pods)
}

/// How long the last recompute took, and what phase 2 did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct IssueTiming {
    /// Phase 1 (state and readings to drafts).
    pub phase_one: Duration,
    /// Phase 2 (chains and merges).
    pub phase_two: Duration,
    /// Sorting, first-seen times, resolutions and the list.
    pub list: Duration,
    /// What phase 2 did.
    pub merge: MergeStats,
    /// Issues after the merges.
    pub issues: usize,
}

impl IssueTiming {
    /// The whole recompute.
    pub fn total(&self) -> Duration {
        self.phase_one + self.phase_two + self.list
    }
}

/// When an issue was first seen, the earliest start it had, and in how many recomputes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Seen {
    first: UnixMillis,
    since: Option<UnixMillis>,
    computes: u32,
}

/// An open issue that a recompute did not find any more: it resolves at
/// `gone_at + RESOLVE_AFTER_MS` unless it comes back first.
#[derive(Debug, Clone)]
struct Leaving {
    issue: Issue,
    gone_at: UnixMillis,
}

/// What an engine hands to the next one of the same context (the live host rebuilds the
/// engine on another partition): the start of the app, the first-seen times and the
/// issues resolved today. Not the open issues: the next engine starts from its own
/// snapshot, and an issue it does not hold yet has not cleared.
#[derive(Debug, Clone, Default)]
pub struct IssueMemory {
    started_at: Option<UnixMillis>,
    seen: HashMap<IssueId, Seen>,
    resolved: VecDeque<ResolvedIssue>,
    namespaces: Vec<DeletingObject>,
    volumes: Option<Vec<FullVolume>>,
}

/// The issue list of one engine.
#[derive(Debug, Clone)]
pub struct IssueTracker {
    started_at: UnixMillis,
    time_zone: TimeZone,
    changed: bool,
    changed_objects: HashSet<ObjectKey>,
    changed_scopes: HashSet<Scope>,
    /// Too many changes to tell: every chain is recomputed.
    overflow: bool,
    /// Recompute at the next tick that has a change, without the throttle (a new
    /// subscription, a source that answered).
    hurry: bool,
    last_at: Option<UnixMillis>,
    revision: u64,
    cache: ChainCache,
    seen: HashMap<IssueId, Seen>,
    /// The open issues of the last recompute (without their chains).
    open: Vec<Issue>,
    /// The open issues gone since, waiting [`RESOLVE_AFTER_MS`] before they resolve.
    leaving: Vec<Leaving>,
    /// The Namespaces that are being deleted.
    namespaces: Vec<DeletingObject>,
    /// The volumes nearly full; `None` while nobody can tell.
    volumes: Option<Vec<FullVolume>>,
    /// Phase 2 left chains to compute (budget spent): recompute after the throttle.
    chains_pending: bool,
    /// Newest first.
    resolved: VecDeque<ResolvedIssue>,
    list: IssueList,
    timing: Option<IssueTiming>,
}

impl IssueTracker {
    /// The tracker of an app started at `now`, local midnight in the system time zone.
    pub fn new(now: UnixMillis) -> Self {
        IssueTracker::with_time_zone(now, TimeZone::try_system().unwrap_or(TimeZone::UTC))
    }

    /// The tracker of an app started at `now`, local midnight in `time_zone`.
    pub fn with_time_zone(now: UnixMillis, time_zone: TimeZone) -> Self {
        IssueTracker {
            started_at: now,
            time_zone,
            changed: true,
            changed_objects: HashSet::new(),
            changed_scopes: HashSet::new(),
            overflow: false,
            hurry: false,
            last_at: None,
            revision: 0,
            cache: ChainCache::new(),
            seen: HashMap::new(),
            open: Vec::new(),
            leaving: Vec::new(),
            namespaces: Vec::new(),
            volumes: None,
            chains_pending: false,
            resolved: VecDeque::new(),
            list: IssueList::empty(now),
            timing: None,
        }
    }

    /// Records that an object was added, updated or removed (an ExternalSecret also
    /// through the Secret it targets, an Event through the object it names).
    pub fn note_object(&mut self, key: &ObjectKey) {
        self.changed = true;
        if self.overflow {
            return;
        }
        self.changed_objects.insert(key.clone());
        if self.changed_objects.len() > MAX_CHANGED_OBJECTS {
            self.overflow = true;
            self.changed_objects.clear();
            self.changed_scopes.clear();
        }
    }

    /// Records that the freshness or the undecoded records of a scope changed.
    pub fn note_scope(&mut self, scope: &Scope) {
        self.changed = true;
        if !self.overflow {
            self.changed_scopes.insert(scope.clone());
        }
    }

    /// Records that the readings changed.
    pub fn note_readings(&mut self) {
        self.changed = true;
    }

    /// Takes the Namespaces that are being deleted.
    pub fn note_namespaces(&mut self, deleting: Vec<DeletingObject>) {
        self.changed |= deleting != self.namespaces;
        self.namespaces = deleting;
    }

    /// Takes the volumes nearly full. `None`: nobody can tell any more (no Prometheus is picked,
    /// or it does not answer). Their issues then go without a word: nothing says they cleared.
    pub fn note_volumes(&mut self, volumes: Option<Vec<FullVolume>>) {
        self.changed |= volumes != self.volumes;
        if volumes.is_none() {
            self.forget(|issue| issue.reason == IssueReason::VolumeNearlyFull);
        }
        self.volumes = volumes;
    }

    /// The app stops following the Pods of `namespace`: their issues go without a word.
    pub fn forget_pods_of(&mut self, namespace: &str) {
        self.forget(|issue| {
            let told_by_pods = match issue.reason {
                IssueReason::ChainCause => true,
                IssueReason::StuckDeletion => issue.cause.key.kind == Kind::Pod,
                _ => is_pod_group(issue),
            };
            told_by_pods && issue.cause.key.namespace.as_deref() == Some(namespace)
        });
    }

    /// Forgets the issues that `untold` picks, because nobody can tell any more whether they
    /// cleared: they never become "resolved today".
    fn forget(&mut self, untold: impl Fn(&Issue) -> bool) {
        self.open.retain(|issue| !untold(issue));
        self.leaving.retain(|leaving| !untold(&leaving.issue));
    }

    /// Records that everything may have changed (a new state).
    pub fn note_all(&mut self) {
        self.changed = true;
        self.overflow = true;
        self.changed_objects.clear();
        self.changed_scopes.clear();
    }

    /// Compares what the sources say now with what the last list was made from: one that
    /// answered, was refused or failed since, or Pods that are live again, are not an ordinary
    /// change, and do not wait for the throttle.
    pub(crate) fn note_answers(&mut self, state: &State, readings: &KindReadings) {
        if Answers::now(state, readings) != Answers::of(&self.list) {
            self.changed = true;
            self.hurry = true;
        }
    }

    /// Lets the next recompute run without waiting for the throttle (a subscription).
    pub fn hurry(&mut self) {
        self.hurry = true;
    }

    /// Whether a recompute is due at `now`: never computed; an input changed (or phase 2
    /// has chains left to compute) and the throttle allows it; an issue that is gone has
    /// waited long enough to resolve; or the states that change with time need it.
    pub fn due(&self, now: UnixMillis) -> bool {
        let changed = self.changed || self.chains_pending;
        is_due(self.last_at, now, ISSUES_REFRESH_MS)
            || (changed && (self.hurry || is_due(self.last_at, now, ISSUES_INTERVAL_MS)))
            || self
                .leaving
                .iter()
                .any(|leaving| now - leaving.gone_at >= RESOLVE_AFTER_MS)
    }

    /// Whether the list was computed at least once.
    pub fn computed(&self) -> bool {
        self.last_at.is_some()
    }

    /// Recomputes since how many times (tests).
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The last list.
    pub fn list(&self) -> &IssueList {
        &self.list
    }

    /// Every open issue of the last recompute that was seen in two of them, the worst first,
    /// without its chain: all of them, where the list sends the first ones only.
    pub fn open_issues(&self) -> &[Issue] {
        &self.open
    }

    /// How long the last recompute took.
    pub fn timing(&self) -> Option<IssueTiming> {
        self.timing
    }

    /// Number of chains in the cache.
    pub fn cached_chains(&self) -> usize {
        self.cache.len()
    }

    /// Since when resolved issues are kept at `now`: local midnight or the start of the
    /// app, whichever is later.
    pub fn resolved_since(&self, now: UnixMillis) -> UnixMillis {
        let midnight = jiff::Timestamp::from_millisecond(now)
            .ok()
            .map(|timestamp| timestamp.to_zoned(self.time_zone.clone()))
            .and_then(|zoned| zoned.start_of_day().ok())
            .map(|start| start.timestamp().as_millisecond());
        midnight.map_or(self.started_at, |midnight| midnight.max(self.started_at))
    }

    /// What the next engine of the same context keeps.
    pub fn memory(&self) -> IssueMemory {
        IssueMemory {
            started_at: Some(self.started_at),
            seen: self.seen.clone(),
            resolved: self.resolved.clone(),
            namespaces: self.namespaces.clone(),
            volumes: self.volumes.clone(),
        }
    }

    /// Takes over what the previous engine of the context knew.
    pub fn restore(&mut self, memory: IssueMemory) {
        if let Some(started_at) = memory.started_at {
            self.started_at = self.started_at.min(started_at);
        }
        self.seen = memory.seen;
        self.resolved = memory.resolved;
        self.namespaces = memory.namespaces;
        self.volumes = memory.volumes;
        self.changed = true;
    }

    /// Recomputes the list at `now` from `state` and `readings`.
    pub fn recompute(&mut self, state: &State, readings: &KindReadings, now: UnixMillis) {
        if self.overflow {
            self.cache.invalidate_all();
        } else {
            self.cache
                .invalidate(&self.changed_objects, &self.changed_scopes);
        }
        self.changed_objects.clear();
        self.changed_scopes.clear();
        self.overflow = false;
        self.changed = false;
        self.hurry = false;
        self.last_at = Some(now);
        self.revision += 1;
        let answers = Answers::now(state, readings);
        self.forget(|issue| {
            read_by(issue).is_some_and(|source| answers.unreadable.contains(&source))
        });

        let started = Instant::now();
        let mut drafts = phase_one(state, readings, now);
        drafts.extend(stuck_issues(state, readings, &self.namespaces, now));
        drafts.extend(full_volumes(
            state,
            self.volumes.as_deref().unwrap_or_default(),
        ));
        let phase_one_done = Instant::now();
        let (drafts, stats) = merge(drafts, state, &mut self.cache, ISSUES_MAX_CHAINS, now);
        self.chains_pending = stats.pending() > 0;
        let phase_two_done = Instant::now();
        let mut issues: Vec<Issue> = drafts.into_iter().map(Draft::finish).collect();
        let held = self.fold_lagging_readings(&mut issues, readings, now);
        self.note_seen(&mut issues, now);
        issues.sort_by(issue_order);
        self.note_resolutions(&issues, &held, now);
        self.list = self.build_list(issues, state, answers, now);
        self.timing = Some(IssueTiming {
            phase_one: phase_one_done - started,
            phase_two: phase_two_done - phase_one_done,
            list: phase_two_done.elapsed(),
            merge: stats,
            issues: self.list.counts.open() as usize + self.list.counts.watching as usize,
        });
    }

    /// The issues of the Deployments reading on a Deployment whose group of failing Pods
    /// went: the reading (every 2 min on a live host) echoes what those Pods said.
    /// - Read before the group went, it says nothing new: its issue is dropped, so that
    ///   the group resolves as itself, with its own length ("cannot pull its image",
    ///   not "has 2 unavailable replicas").
    /// - Read since, while the group may still come back (gone for less than
    ///   [`RESOLVE_AFTER_MS`]), it stays folded into that group, as phase 1 folds it
    ///   into a group that is there: the row keeps its id and its title (a Pod the
    ///   controller replaced in a crash loop). The ids returned are those groups: shown,
    ///   they still resolve at the end of their wait.
    fn fold_lagging_readings(
        &self,
        issues: &mut Vec<Issue>,
        readings: &KindReadings,
        now: UnixMillis,
    ) -> HashSet<IssueId> {
        let mut held = HashSet::new();
        if !issues
            .iter()
            .any(|issue| issue.reason == IssueReason::DeploymentUnavailable)
        {
            return held;
        }
        let present: HashSet<&IssueId> = issues
            .iter()
            .flat_map(|issue| std::iter::once(&issue.id).chain(&issue.members))
            .collect();
        // The groups gone, by cause object: when the last one went, and that group
        // while it may come back.
        let candidates = self
            .resolved
            .iter()
            .map(|resolved| (&resolved.issue, resolved.cleared_at, false))
            .chain(self.leaving.iter().map(|leaving| {
                let waiting = now - leaving.gone_at < RESOLVE_AFTER_MS;
                (&leaving.issue, leaving.gone_at, waiting)
            }))
            .chain(
                self.open
                    .iter()
                    .filter(|issue| !present.contains(&issue.id))
                    .map(|issue| (issue, now, true)),
            );
        let mut gone: HashMap<&ObjectKey, (UnixMillis, Option<&Issue>)> = HashMap::new();
        for (issue, at, waiting) in candidates {
            if !is_pod_group(issue) {
                continue;
            }
            let entry = gone.entry(&issue.cause.key).or_insert((at, None));
            if at >= entry.0 {
                *entry = (at, waiting.then_some(issue));
            }
        }
        if gone.is_empty() {
            return held;
        }
        let read_at = readings.deployments.at();
        let mut kept = Vec::with_capacity(issues.len());
        for issue in issues.drain(..) {
            let lagging = (issue.reason == IssueReason::DeploymentUnavailable)
                .then(|| gone.get(&issue.cause.key))
                .flatten();
            let Some((went, group)) = lagging else {
                kept.push(issue);
                continue;
            };
            if read_at.is_none_or(|at| at < *went) {
                continue;
            }
            match group {
                Some(group) => {
                    let mut folded = (*group).clone();
                    folded.severity = folded.severity.max(issue.severity);
                    folded.facts.replicas = issue.facts.replicas.or(folded.facts.replicas);
                    held.insert(folded.id.clone());
                    kept.push(folded);
                }
                None => kept.push(issue),
            }
        }
        *issues = kept;
        held
    }

    /// Counts the recomputes each issue (and each merged member) was seen in, and gives
    /// the issues the cluster gives no time for the time they were first seen. A crash loop
    /// keeps the earliest start it had: the cluster dates it again at each exit.
    fn note_seen(&mut self, issues: &mut [Issue], now: UnixMillis) {
        let mut present: HashSet<IssueId> = HashSet::new();
        for issue in issues.iter_mut() {
            for id in std::iter::once(&issue.id).chain(&issue.members) {
                if present.insert(id.clone()) {
                    let seen = self.seen.entry(id.clone()).or_insert(Seen {
                        first: now,
                        since: None,
                        computes: 0,
                    });
                    seen.computes = seen.computes.saturating_add(1);
                }
            }
            let Some(seen) = self.seen.get_mut(&issue.id) else {
                continue;
            };
            if issue.since.is_none() {
                issue.since = Some(seen.first);
                issue.since_observed = true;
            } else if issue.reason == IssueReason::CrashLoopBackOff {
                seen.since = [seen.since, issue.since].into_iter().flatten().min();
                issue.since = seen.since;
            }
        }
        // An issue that is gone keeps its first-seen time while it may come back.
        let waiting: HashSet<&IssueId> = self
            .leaving
            .iter()
            .map(|leaving| &leaving.issue.id)
            .chain(self.open.iter().map(|issue| &issue.id))
            .collect();
        self.seen
            .retain(|id, _| present.contains(id) || waiting.contains(id));
    }

    /// Moves the open issues that are gone for good to "Resolved today"; an issue back
    /// again leaves it. `held` are the groups shown for a reading that lags
    /// ([`IssueTracker::fold_lagging_readings`]): they are not there.
    ///
    /// An open issue of the last recompute that is not here any more starts to leave;
    /// it resolves once it has been gone for [`RESOLVE_AFTER_MS`], dated from the
    /// recompute that first missed it. It never resolves (it is forgotten) when it is
    /// back meanwhile (listed, or merged into another issue), or when an open issue of
    /// the same source on the same object, as bad or worse, followed it (only the
    /// reason changed: a Certificate expiring that expired, a store whose message
    /// changed). A merged issue waits as long as one of its members still reaches its
    /// cause (a merge split back into its members while a watch is possibly stale: the
    /// cause is only probable); once none does (the cause was fixed first, its
    /// dependants still fail for a while), it resolves as any other.
    fn note_resolutions(&mut self, issues: &[Issue], held: &HashSet<IssueId>, now: UnixMillis) {
        let shown: Vec<&Issue> = issues
            .iter()
            .filter(|issue| !held.contains(&issue.id))
            .collect();
        let present: HashSet<&IssueId> = shown
            .iter()
            .flat_map(|issue| std::iter::once(&issue.id).chain(&issue.members))
            .collect();
        let replaced = |gone: &Issue| {
            present.contains(&gone.id)
                || shown.iter().any(|issue| {
                    issue.severity.is_open()
                        && issue.severity >= gone.severity
                        && issue.cause.key == gone.cause.key
                        && source_of(issue.reason)
                            .is_some_and(|source| source_of(gone.reason) == Some(source))
                })
        };
        let reached = |gone: &Issue| {
            !gone.members.is_empty()
                && shown.iter().any(|issue| {
                    gone.members.contains(&issue.id)
                        && issue
                            .chain_cause
                            .as_ref()
                            .is_some_and(|cause| cause.object == gone.cause.key)
                })
        };
        let previous = std::mem::take(&mut self.open);
        let mut leaving = std::mem::take(&mut self.leaving);
        for issue in previous {
            if !replaced(&issue) && leaving.iter().all(|known| known.issue.id != issue.id) {
                leaving.push(Leaving {
                    issue,
                    gone_at: now,
                });
            }
        }
        for mut gone in leaving {
            if replaced(&gone.issue) {
                continue;
            }
            // A clock set back starts the wait again: it would last as long as the step.
            gone.gone_at = gone.gone_at.min(now);
            if reached(&gone.issue) {
                gone.gone_at = now;
                self.leaving.push(gone);
                continue;
            }
            if now - gone.gone_at < RESOLVE_AFTER_MS {
                self.leaving.push(gone);
                continue;
            }
            self.resolved.push_front(ResolvedIssue {
                lasted: gone.issue.since.map(|since| (gone.gone_at - since).max(0)),
                cleared_at: gone.gone_at,
                issue: gone.issue,
            });
        }
        self.resolved
            .retain(|resolved| !present.contains(&resolved.issue.id));
        let since = self.resolved_since(now);
        self.resolved
            .retain(|resolved| resolved.cleared_at >= since);
        self.resolved.truncate(MAX_RESOLVED_KEPT);
        // Only the issues seen often enough can resolve.
        self.open = shown
            .into_iter()
            .filter(|issue| issue.severity.is_open())
            .filter(|issue| {
                self.seen
                    .get(&issue.id)
                    .is_some_and(|seen| seen.computes >= MIN_COMPUTES_BEFORE_RESOLVED)
            })
            .map(|issue| Issue {
                chain: None,
                ..issue.clone()
            })
            .collect();
    }

    fn build_list(
        &self,
        issues: Vec<Issue>,
        state: &State,
        answers: Answers,
        now: UnixMillis,
    ) -> IssueList {
        let mut counts = IssueCounts {
            resolved: u32::try_from(self.resolved.len()).unwrap_or(u32::MAX),
            ..IssueCounts::default()
        };
        for issue in &issues {
            match issue.severity {
                IssueSeverity::Critical => counts.critical += 1,
                IssueSeverity::NeedsAttention => counts.needs_attention += 1,
                IssueSeverity::Watching => counts.watching += 1,
            }
        }
        // Each group of the Open tab keeps places: the Needs attention issues at least
        // ISSUES_MIN_NEEDS_ATTENTION when there are that many.
        let (critical_places, attention_places) =
            open_places(counts.critical as usize, counts.needs_attention as usize);
        let (mut critical, mut attention) = (0, 0);
        let mut open = Vec::new();
        let mut watching = Vec::new();
        for issue in issues {
            match issue.severity {
                IssueSeverity::Critical if critical < critical_places => {
                    critical += 1;
                    open.push(issue);
                }
                IssueSeverity::NeedsAttention if attention < attention_places => {
                    attention += 1;
                    open.push(issue);
                }
                IssueSeverity::Watching if watching.len() < ISSUES_MAX_WATCHING => {
                    watching.push(issue);
                }
                _ => {}
            }
        }
        let count = |len: usize| u32::try_from(len).unwrap_or(u32::MAX);
        IssueList {
            at: now,
            pods: pod_freshness(state),
            more_open: counts.open().saturating_sub(count(open.len())),
            more_watching: counts.watching.saturating_sub(count(watching.len())),
            counts,
            open,
            watching,
            resolved: self
                .resolved
                .iter()
                .take(ISSUES_MAX_RESOLVED)
                .cloned()
                .collect(),
            resolved_since: self.resolved_since(now),
            unreadable: answers.unreadable,
            failed: answers.failed,
            unanswered: answers.unanswered,
        }
    }
}
