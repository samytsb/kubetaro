//! Pods by status and their restarts, kept up to date delta by delta.
//!
//! The engine already computes the row of each Pod (its kubectl Status and severity);
//! the [`PodTracker`] classifies it from that row and keeps the counts, so a summary
//! never walks the 50 000 Pods. It also keeps the last `restartCount` total of each Pod
//! seen by a watch: a later version gives the restarts in between. A Pod read from the
//! snapshot has no baseline (its restarts while the app was closed are never counted),
//! and neither has a Pod after a gap of its watch ([`PodTracker::drop_baselines`]).
//!
//! Entries are keyed by a 64-bit hash of the namespace and name, with the uid next to
//! it (a Pod created again under the same name starts a new baseline): about 40 bytes
//! per Pod.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use kd_api::ObjectKey;
use kd_api::overview::{NamespaceCount, PodCounts};
use kd_api::rows::{PodRow, Severity};

use crate::model::Pod;
use crate::model::pod::PodPhase;
use crate::table::is_pending_status;

/// The status class of a Pod on the dashboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PodClass {
    /// Phase `Running`, not failing.
    Running,
    /// Starting or waiting, not failing: the rows of the view "En attente" of the Pods
    /// ([`is_pending_status`]).
    Pending,
    /// `CrashLoopBackOff`.
    CrashLoopBackOff,
    /// `ImagePullBackOff` or `ErrImagePull`.
    ImagePullBackOff,
    /// Any other failure.
    Failed,
    /// Phase `Succeeded`.
    Succeeded,
    /// Anything else (a Pod that goes away before it ran).
    Other,
}

impl PodClass {
    /// Whether the class counts in [`PodCounts::failing`].
    pub fn is_failing(self) -> bool {
        matches!(
            self,
            PodClass::CrashLoopBackOff | PodClass::ImagePullBackOff | PodClass::Failed
        )
    }
}

/// The class of a Pod from its kubectl Status, its severity and its phase.
pub fn pod_class(status: &str, severity: Severity, phase: Option<&PodPhase>) -> PodClass {
    let reason = status.strip_prefix("Init:").unwrap_or(status);
    match reason {
        "CrashLoopBackOff" => return PodClass::CrashLoopBackOff,
        "ImagePullBackOff" | "ErrImagePull" => return PodClass::ImagePullBackOff,
        _ => {}
    }
    if severity == Severity::Failing {
        return PodClass::Failed;
    }
    if is_pending_status(status) {
        return PodClass::Pending;
    }
    match phase {
        Some(PodPhase::Running) => PodClass::Running,
        Some(PodPhase::Succeeded) => PodClass::Succeeded,
        // One that is going away does not fail any more.
        Some(PodPhase::Failed) if status != "Terminating" => PodClass::Failed,
        _ => PodClass::Other,
    }
}

/// Every `restartCount` of a Pod (containers and init containers).
pub fn restart_total(pod: &Pod) -> u32 {
    pod.container_statuses
        .iter()
        .chain(&pod.init_container_statuses)
        .fold(0u32, |total, status| {
            total.saturating_add(status.restart_count)
        })
}

/// The hash a Pod is tracked under.
pub(crate) fn key_hash(key: &ObjectKey) -> u64 {
    let mut hasher = DefaultHasher::new();
    key.namespace.hash(&mut hasher);
    key.name.hash(&mut hasher);
    hasher.finish()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PodEntry {
    uid: [u8; 16],
    class: PodClass,
    /// The restarts at the last watch observation; `None` for a Pod of the snapshot.
    restarts: Option<u32>,
}

/// The counts by class and the restart baselines of every Pod of the state.
#[derive(Debug, Clone, Default)]
pub struct PodTracker {
    entries: HashMap<u64, PodEntry>,
    counts: PodCounts,
    /// Failing Pods by namespace (only namespaces with at least one).
    failing_by_namespace: HashMap<String, u32>,
}

impl PodTracker {
    /// An empty tracker.
    pub fn new() -> Self {
        PodTracker::default()
    }

    /// Forgets everything (a new state is installed).
    pub fn clear(&mut self) {
        self.entries.clear();
        self.counts = PodCounts::default();
        self.failing_by_namespace.clear();
    }

    /// Counts a Pod read from the snapshot: no restart baseline.
    pub fn load(&mut self, key: &ObjectKey, pod: &Pod, row: &PodRow) {
        self.put(key, pod, row, None);
    }

    /// Counts a Pod received from a watch and returns its restarts since the last
    /// observation of the same Pod (0 for a Pod seen for the first time).
    pub fn observe(&mut self, key: &ObjectKey, pod: &Pod, row: &PodRow) -> u32 {
        let restarts = restart_total(pod);
        let before = self.put(key, pod, row, Some(restarts));
        match before {
            Some(entry) if entry.uid == pod.meta.uid.0 => entry
                .restarts
                .map_or(0, |previous| restarts.saturating_sub(previous)),
            _ => 0,
        }
    }

    /// Drops every restart baseline, keeping the counts (a gap: the next observation
    /// of each Pod sets its baseline again, so the restarts of the gap are not counted).
    pub fn drop_baselines(&mut self) {
        for entry in self.entries.values_mut() {
            entry.restarts = None;
        }
    }

    /// Drops the restart baseline of one Pod, keeping the counts.
    pub fn drop_baseline(&mut self, key: &ObjectKey) {
        if let Some(entry) = self.entries.get_mut(&key_hash(key)) {
            entry.restarts = None;
        }
    }

    /// Removes a Pod.
    pub fn remove(&mut self, key: &ObjectKey) {
        if let Some(entry) = self.entries.remove(&key_hash(key)) {
            adjust(&mut self.counts, entry.class, false);
            self.adjust_failing(key, entry.class, false);
        }
    }

    /// The Pods by status.
    pub fn counts(&self) -> PodCounts {
        self.counts
    }

    /// The `limit` namespaces with the most failing Pods, most first (ties by name).
    pub fn top_failing_namespaces(&self, limit: usize) -> Vec<NamespaceCount> {
        let mut namespaces: Vec<NamespaceCount> = self
            .failing_by_namespace
            .iter()
            .map(|(namespace, count)| NamespaceCount {
                namespace: namespace.clone(),
                count: *count,
            })
            .collect();
        namespaces.sort_by(|a, b| {
            b.count
                .cmp(&a.count)
                .then_with(|| a.namespace.cmp(&b.namespace))
        });
        namespaces.truncate(limit);
        namespaces
    }

    fn put(
        &mut self,
        key: &ObjectKey,
        pod: &Pod,
        row: &PodRow,
        restarts: Option<u32>,
    ) -> Option<PodEntry> {
        let class = pod_class(&row.status, row.severity, pod.phase.as_ref());
        let entry = PodEntry {
            uid: pod.meta.uid.0,
            class,
            restarts,
        };
        let before = self.entries.insert(key_hash(key), entry);
        if let Some(before) = before {
            adjust(&mut self.counts, before.class, false);
            self.adjust_failing(key, before.class, false);
        }
        adjust(&mut self.counts, class, true);
        self.adjust_failing(key, class, true);
        before
    }

    /// Adds (or removes) one Pod of `class` to the failing count of its namespace.
    fn adjust_failing(&mut self, key: &ObjectKey, class: PodClass, add: bool) {
        if !class.is_failing() {
            return;
        }
        let namespace = key.namespace.as_deref().unwrap_or_default();
        if add {
            *self
                .failing_by_namespace
                .entry(namespace.to_string())
                .or_default() += 1;
        } else if let Some(count) = self.failing_by_namespace.get_mut(namespace) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                self.failing_by_namespace.remove(namespace);
            }
        }
    }
}

/// Adds (or removes) one Pod of `class`.
fn adjust(counts: &mut PodCounts, class: PodClass, add: bool) {
    let slot = match class {
        PodClass::Running => &mut counts.running,
        PodClass::Pending => &mut counts.pending,
        PodClass::CrashLoopBackOff => &mut counts.crash_loop_back_off,
        PodClass::ImagePullBackOff => &mut counts.image_pull_back_off,
        PodClass::Failed => &mut counts.failed,
        PodClass::Succeeded => &mut counts.succeeded,
        PodClass::Other => &mut counts.other,
    };
    *slot = if add {
        slot.saturating_add(1)
    } else {
        slot.saturating_sub(1)
    };
}

#[cfg(test)]
mod tests {
    use kd_api::Kind;
    use kd_api::rows::ReadyCount;

    use super::*;
    use crate::model::Sym;
    use crate::model::pod::ContainerStatus;
    use crate::model::uid::Uid;

    fn pod(uid: u8, restarts: u32, phase: PodPhase) -> Pod {
        let mut pod = Pod {
            phase: Some(phase),
            container_statuses: vec![ContainerStatus {
                name: Sym::new("app"),
                restart_count: restarts,
                ..Default::default()
            }],
            ..Default::default()
        };
        pod.meta.uid = Uid([uid; 16]);
        pod
    }

    fn row(status: &str, severity: Severity) -> PodRow {
        PodRow {
            key: ObjectKey::namespaced(Kind::Pod, "payments", "api-0"),
            ready: ReadyCount::default(),
            status: status.to_string(),
            severity,
            restarts: 0,
            last_restart_at: None,
            node: None,
            created_at: 0,
            labels: Default::default(),
            meters: Default::default(),
            deleted: false,
        }
    }

    #[test]
    fn pods_are_classified_by_status_then_phase() {
        let failing = Severity::Failing;
        assert_eq!(
            pod_class("CrashLoopBackOff", failing, Some(&PodPhase::Running)),
            PodClass::CrashLoopBackOff
        );
        assert_eq!(
            pod_class("Init:ErrImagePull", failing, Some(&PodPhase::Pending)),
            PodClass::ImagePullBackOff
        );
        assert_eq!(
            pod_class(
                "CreateContainerConfigError",
                failing,
                Some(&PodPhase::Pending)
            ),
            PodClass::Failed
        );
        assert_eq!(
            pod_class(
                "ContainerCreating",
                Severity::Progressing,
                Some(&PodPhase::Pending)
            ),
            PodClass::Pending
        );
        assert_eq!(
            pod_class("Completed", Severity::Healthy, Some(&PodPhase::Succeeded)),
            PodClass::Succeeded
        );
        assert_eq!(
            pod_class("NotReady", Severity::Warning, Some(&PodPhase::Running)),
            PodClass::Running
        );
        assert_eq!(
            pod_class("Unknown", Severity::Unknown, None),
            PodClass::Other
        );
        // Its containers failed, and it is going away: the list does not count it as failing.
        assert_eq!(
            pod_class(
                "Terminating",
                Severity::Progressing,
                Some(&PodPhase::Failed)
            ),
            PodClass::Other
        );
    }

    #[test]
    fn restarts_are_the_increase_between_observations() {
        let key = ObjectKey::namespaced(Kind::Pod, "payments", "api-0");
        let mut tracker = PodTracker::new();
        let running = row("Running", Severity::Healthy);
        // A Pod of the snapshot has no baseline: its first watch version counts nothing.
        tracker.load(&key, &pod(1, 5, PodPhase::Running), &running);
        assert_eq!(
            tracker.observe(&key, &pod(1, 9, PodPhase::Running), &running),
            0
        );
        assert_eq!(
            tracker.observe(&key, &pod(1, 12, PodPhase::Running), &running),
            3
        );
        // A counter that goes down (never in practice) counts nothing.
        assert_eq!(
            tracker.observe(&key, &pod(1, 2, PodPhase::Running), &running),
            0
        );
        // The same name with another uid: a new Pod.
        assert_eq!(
            tracker.observe(&key, &pod(2, 4, PodPhase::Running), &running),
            0
        );
        assert_eq!(
            tracker.observe(&key, &pod(2, 5, PodPhase::Running), &running),
            1
        );
        assert_eq!(tracker.entries.len(), 1);
    }

    #[test]
    fn dropped_baselines_count_nothing_and_keep_the_counts() {
        let first = ObjectKey::namespaced(Kind::Pod, "payments", "a");
        let second = ObjectKey::namespaced(Kind::Pod, "payments", "b");
        let mut tracker = PodTracker::new();
        let crash = row("CrashLoopBackOff", Severity::Failing);
        tracker.observe(&first, &pod(1, 2, PodPhase::Running), &crash);
        tracker.observe(&second, &pod(2, 2, PodPhase::Running), &crash);
        tracker.drop_baseline(&second);
        assert_eq!(
            tracker.observe(&first, &pod(1, 3, PodPhase::Running), &crash),
            1
        );
        assert_eq!(
            tracker.observe(&second, &pod(2, 9, PodPhase::Running), &crash),
            0
        );
        tracker.drop_baselines();
        assert_eq!(tracker.counts().failing(), 2);
        assert_eq!(tracker.top_failing_namespaces(1)[0].count, 2);
        assert_eq!(
            tracker.observe(&first, &pod(1, 30, PodPhase::Running), &crash),
            0
        );
        assert_eq!(
            tracker.observe(&first, &pod(1, 31, PodPhase::Running), &crash),
            1
        );
    }

    #[test]
    fn counts_follow_upserts_and_removals() {
        let mut tracker = PodTracker::new();
        let first = ObjectKey::namespaced(Kind::Pod, "payments", "a");
        let second = ObjectKey::namespaced(Kind::Pod, "payments", "b");
        tracker.observe(
            &first,
            &pod(1, 0, PodPhase::Running),
            &row("Running", Severity::Healthy),
        );
        tracker.observe(
            &second,
            &pod(2, 0, PodPhase::Running),
            &row("CrashLoopBackOff", Severity::Failing),
        );
        assert_eq!(tracker.counts().running, 1);
        assert_eq!(tracker.counts().failing(), 1);
        tracker.observe(
            &second,
            &pod(2, 1, PodPhase::Running),
            &row("Running", Severity::Healthy),
        );
        assert_eq!(tracker.counts().running, 2);
        assert_eq!(tracker.counts().failing(), 0);
        tracker.remove(&first);
        tracker.remove(&first);
        assert_eq!(tracker.counts().total(), 1);
    }

    #[test]
    fn failing_pods_are_counted_by_namespace() {
        let mut tracker = PodTracker::new();
        let crash = row("CrashLoopBackOff", Severity::Failing);
        let running = row("Running", Severity::Healthy);
        let keys = [
            ObjectKey::namespaced(Kind::Pod, "web", "a"),
            ObjectKey::namespaced(Kind::Pod, "web", "b"),
            ObjectKey::namespaced(Kind::Pod, "batch", "c"),
            ObjectKey::namespaced(Kind::Pod, "auth", "d"),
        ];
        for (index, key) in keys.iter().enumerate() {
            let uid = u8::try_from(index).unwrap_or_default();
            tracker.observe(key, &pod(uid, 0, PodPhase::Running), &crash);
        }
        let top = |tracker: &PodTracker| -> Vec<(String, u32)> {
            tracker
                .top_failing_namespaces(2)
                .into_iter()
                .map(|entry| (entry.namespace, entry.count))
                .collect()
        };
        // Most first, ties by name, cut at the limit.
        assert_eq!(
            top(&tracker),
            vec![("web".to_string(), 2), ("auth".to_string(), 1)]
        );
        // A Pod that recovers or goes away leaves its namespace.
        tracker.observe(&keys[0], &pod(0, 1, PodPhase::Running), &running);
        tracker.remove(&keys[1]);
        tracker.remove(&keys[3]);
        assert_eq!(top(&tracker), vec![("batch".to_string(), 1)]);
        tracker.clear();
        assert!(top(&tracker).is_empty());
    }
}
