//! The Pods that fail, by workload: one episode from the first Pod that fails to the time
//! none did for [`super::QUIET_MS`], for the reasons of the issue list
//! ([`crate::issues`]). A crash loop is one episode, whatever the kubelet does meanwhile.
//!
//! An episode ends when a Pod of the workload is ready again, or completed. When no Pod of
//! it is left it is only over: nothing recovered.

use std::collections::{BTreeMap, BTreeSet};

use kd_api::issues::IssueReason;
use kd_api::{Kind, ObjectKey, UnixMillis};

use super::{QUIET_MS, RecordEnd, safe_code};
use crate::issues::{PodOwner, PodProblem, pod_owner, pod_problem};
use crate::model::pod::PodPhase;
use crate::model::{ConditionStatus, Pod, State};

/// Most reasons told of one episode.
const MAX_REASONS: usize = 3;

/// One workload whose Pods fail.
#[derive(Debug, Clone)]
struct Episode {
    /// Its record.
    record: u64,
    /// The Pods that fail now, by name.
    failing: BTreeSet<String>,
    /// Since when none does.
    quiet_since: Option<UnixMillis>,
    /// The cluster was not watched during part of it: its end may be older than what the
    /// app saw.
    resumed: bool,
    /// When a list found its first Pod: the others of that list may have failed before.
    found_at: Option<UnixMillis>,
}

/// The episodes in progress.
#[derive(Debug, Clone, Default)]
pub struct Failures {
    open: BTreeMap<ObjectKey, Episode>,
}

/// What a failing Pod does to the episodes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failed {
    /// The first Pod of its workload to fail: the episode needs a record.
    Starts,
    /// One more, or the same again: how many fail now, in this record.
    Goes {
        /// The record.
        record: u64,
        /// The Pods that fail now.
        pods: u32,
        /// When a list found the first of them.
        found_at: Option<UnixMillis>,
    },
}

impl Failures {
    /// Takes back an episode the store holds.
    pub fn resume(&mut self, workload: ObjectKey, record: u64) {
        self.open.insert(
            workload,
            Episode {
                record,
                failing: BTreeSet::new(),
                quiet_since: None,
                resumed: true,
                found_at: None,
            },
        );
    }

    /// The cluster is watched again after a gap.
    pub fn note_gap(&mut self) {
        for episode in self.open.values_mut() {
            episode.resumed = true;
        }
    }

    /// The Pod `name` of `workload` fails.
    pub fn note(&mut self, workload: &ObjectKey, name: &str) -> Failed {
        let Some(episode) = self.open.get_mut(workload) else {
            return Failed::Starts;
        };
        episode.failing.insert(name.to_string());
        episode.quiet_since = None;
        Failed::Goes {
            record: episode.record,
            pods: u32::try_from(episode.failing.len()).unwrap_or(u32::MAX),
            found_at: episode.found_at,
        }
    }

    /// Starts the episode of `workload` in `record`.
    ///
    /// `found_at`: a list found it at that time, after a time nobody watched.
    pub fn start(
        &mut self,
        workload: ObjectKey,
        name: &str,
        record: u64,
        found_at: Option<UnixMillis>,
    ) {
        self.open.insert(
            workload,
            Episode {
                record,
                failing: BTreeSet::from([name.to_string()]),
                quiet_since: None,
                resumed: found_at.is_some(),
                found_at,
            },
        );
    }

    /// Looks at the Pods of the episodes; call it only while the Pods are watched. Returns
    /// the episodes that are over: their record, and how they ended.
    pub fn settle(&mut self, state: &State, now: UnixMillis) -> Vec<(u64, RecordEnd)> {
        let mut over = Vec::new();
        let mut found = self.look(state, now);
        self.open.retain(|workload, episode| {
            let pods = found.remove(workload).unwrap_or_default();
            // A Job that tried again and completed does not fail for its older Pods.
            episode.failing = pods
                .failing
                .into_iter()
                .filter(|(_, created)| {
                    pods.completed_at
                        .is_none_or(|completed| *created > completed)
                })
                .map(|(name, _)| name)
                .collect();
            // Neither failing nor back: its Pods start.
            if !episode.failing.is_empty() || (pods.any && !pods.works) {
                episode.quiet_since = None;
                return true;
            }
            let since = *episode.quiet_since.get_or_insert(now);
            if now - since < QUIET_MS {
                return true;
            }
            let told = pods.ready_since.filter(|_| episode.resumed && pods.works);
            over.push((
                episode.record,
                RecordEnd {
                    at: told.unwrap_or(since).min(since),
                    exact: told.is_some() || !episode.resumed,
                    recovered: pods.works,
                },
            ));
            false
        });
        over
    }

    /// The Pods of the workloads of the episodes: one walk of each of their namespaces.
    fn look(&self, state: &State, now: UnixMillis) -> BTreeMap<ObjectKey, WorkloadPods> {
        let namespaces: BTreeSet<Option<&str>> = self
            .open
            .keys()
            .map(|workload| workload.namespace.as_deref())
            .collect();
        let mut found: BTreeMap<ObjectKey, WorkloadPods> = BTreeMap::new();
        for (key, pod) in namespaces
            .into_iter()
            .flat_map(|namespace| pods_of_namespace(state, namespace))
        {
            if pod.meta.deleted_at.is_some() {
                continue;
            }
            let workload = pod_owner(key, pod).key;
            if !self.open.contains_key(&workload) {
                continue;
            }
            let pods = found.entry(workload).or_default();
            pods.any = true;
            if pod_problem(state, pod, now).is_some() {
                pods.failing.push((key.name.clone(), pod.meta.created_at));
            } else if pod.phase == Some(PodPhase::Succeeded) {
                pods.works = true;
                pods.completed_at = pods.completed_at.max(Some(pod.meta.created_at));
            } else if let Some(ready) = pod
                .condition("Ready")
                .filter(|ready| ready.status == ConditionStatus::True)
            {
                pods.works = true;
                pods.ready_since = pods.ready_since.max(ready.last_transition_at);
            }
        }
        found
    }
}

/// What the Pods of one workload say together.
#[derive(Debug, Default)]
struct WorkloadPods {
    /// It has a Pod that is not being deleted.
    any: bool,
    /// One of them is ready, or completed.
    works: bool,
    /// The last time one of them became ready.
    ready_since: Option<UnixMillis>,
    /// The creation of the youngest that completed.
    completed_at: Option<UnixMillis>,
    /// Those that fail, with their creation.
    failing: Vec<(String, UnixMillis)>,
}

/// The Pods of one namespace, without a walk over the others.
pub(super) fn pods_of_namespace<'a>(
    state: &'a State,
    namespace: Option<&str>,
) -> impl Iterator<Item = (&'a ObjectKey, &'a Pod)> {
    let first = ObjectKey {
        kind: Kind::Pod,
        namespace: namespace.map(str::to_string),
        name: String::new(),
    };
    let wanted = first.namespace.clone();
    state
        .pods
        .range(first..)
        .take_while(move |(key, _)| key.namespace == wanted)
}

/// The workload of a Pod and what is wrong with it.
pub(super) fn owner_and_problem(
    state: &State,
    key: &ObjectKey,
    pod: &Pod,
    now: UnixMillis,
) -> Option<(PodOwner, PodProblem)> {
    pod_problem(state, pod, now).map(|problem| (pod_owner(key, pod), problem))
}

/// Adds the reason of one more failing Pod to those of its record: codes only, each once,
/// and "Error" only until something tells more. Returns whether they changed.
pub(super) fn add_reason(reasons: &mut Vec<String>, problem: &PodProblem) -> bool {
    let state = match problem.reason {
        // The kubelet goes from one to the other at each try.
        IssueReason::ImagePull if problem.state == "ErrImagePull" => "ImagePullBackOff",
        _ => problem.state.as_str(),
    };
    let Some(code) = safe_code(state) else {
        return false;
    };
    const VAGUE: &str = "Error";
    if reasons.contains(&code) || (code == VAGUE && !reasons.is_empty()) {
        return false;
    }
    let before = reasons.len();
    reasons.retain(|reason| reason != VAGUE);
    if reasons.len() >= MAX_REASONS {
        return reasons.len() != before;
    }
    reasons.push(code);
    true
}

/// Whether these reasons say only that no Node could take the Pods.
pub(super) fn only_unschedulable(reasons: &[String]) -> bool {
    !reasons.is_empty() && reasons.iter().all(|reason| reason == "Unschedulable")
}
