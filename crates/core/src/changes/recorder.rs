//! The recorder: it is told what the engine sees, and keeps one record per thing that
//! happened (see [`super`]). It never sends a request: it only names the Applications to
//! read ([`ChangeRecorder::wanted_applications`]).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Bound;

use kd_api::changes::CHANGES_MAX_NAMES;
use kd_api::resources::argo;
use kd_api::time::is_due;
use kd_api::{Kind, ObjectKey, UnixMillis};
use serde::{Deserialize, Serialize};

use super::applications::{
    ApplicationHistory, ApplicationOperation, ApplicationReading, ApplicationSync,
};
use super::failures::{Failed, Failures, add_reason, owner_and_problem, pods_of_namespace};
use super::versions::{NewVersion, Noted, Versions, template_hash};
use super::watched::{Watched, WatchedSpan};
use super::{
    CHANGES_RETENTION_MS, ChangeRecord, DELETIONS_TOGETHER_MS, MAX_RECORDS, QUIET_MS, RecordEnd,
    Recorded, WRITES_TOGETHER_MS, safe_code,
};
use crate::issues::{pod_owner, resource_key, runs_between_crashes};
use crate::model::{Condition, ConditionStatus, Pod, State, Sym};
use crate::overview::key_hash;

/// How often the failures and the returns to an older version are looked at.
const SETTLE_EVERY_MS: i64 = 5_000;

/// How often the records older than 7 days are dropped.
const PRUNE_EVERY_MS: i64 = 60 * 60_000;

/// Readings in a row an object must be missing from before it is deleted.
const MISSING_READINGS: u8 = 2;

/// Most Applications read after one reading.
pub const MAX_APPLICATIONS_READ: usize = 10;

/// Reads of an Application that fail before it is left alone until it moves again.
const MAX_FAILED_READS: u8 = 3;

/// The names of the Secrets of Helm: one per version of a release, never of interest here.
const HELM_SECRET: &str = "sh.helm.release.v1.";

/// How an object got to the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seen {
    /// A watch told it as it happened.
    Live,
    /// A list found it after a time nobody watched: it happened before.
    Found,
}

/// The `Ready` condition of an ExternalSecret or a store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Readiness<'a> {
    /// `True`; `False` and `Unknown` are not ready.
    pub ready: bool,
    /// `lastTransitionTime`.
    pub since: Option<UnixMillis>,
    /// `reason`.
    pub reason: Option<&'a str>,
}

impl<'a> Readiness<'a> {
    /// What `condition` says.
    pub fn of(condition: &'a Condition) -> Self {
        Readiness {
            ready: condition.status == ConditionStatus::True,
            since: condition.last_transition_at,
            reason: condition.reason.as_ref().map(Sym::as_str),
        }
    }
}

/// One Deployment of a reading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeploymentReading {
    /// Its key.
    pub key: ObjectKey,
    /// `deployment.kubernetes.io/revision`.
    pub revision: Option<u32>,
}

/// What the last readings said, so that the next one tells what moved, also after a
/// restart.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
struct Baselines {
    deployments: BTreeMap<String, DeploymentBase>,
    applications: BTreeMap<String, ApplicationBase>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
struct DeploymentBase {
    #[serde(skip_serializing_if = "Option::is_none")]
    revision: Option<u32>,
    /// A revision no Pod explains yet, and when it was read.
    #[serde(skip)]
    pending: Option<(u32, UnixMillis)>,
    /// Readings in a row without it, and the time of the first.
    #[serde(skip)]
    missing: Option<(u8, UnixMillis)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
struct ApplicationBase {
    #[serde(skip_serializing_if = "Option::is_none")]
    sync: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    revision: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    deploys_to: Option<String>,
    /// The syncs up to this time are recorded, or older than the app.
    told_until: UnixMillis,
    /// The failures up to this time are too.
    failed_until: UnixMillis,
    #[serde(skip)]
    missing: Option<(u8, UnixMillis)>,
}

/// What the store holds of the changes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LoadedChanges {
    /// The records.
    pub records: Vec<ChangeRecord>,
    /// The times watched.
    pub spans: Vec<WatchedSpan>,
    /// The JSON of what the last readings said.
    pub baselines: Option<String>,
    /// Before this time an older app recorded the ExternalSecrets only.
    pub external_secrets_only_before: Option<UnixMillis>,
}

/// What the store has to write.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChangeWrites {
    /// New or updated records.
    pub records: Vec<ChangeRecord>,
    /// The numbers of the records dropped.
    pub removed: Vec<u64>,
    /// The spans that moved.
    pub spans: Vec<WatchedSpan>,
    /// The spans that ended before this time are dropped.
    pub spans_before: Option<UnixMillis>,
    /// The JSON of what the last readings said.
    pub baselines: Option<String>,
}

impl ChangeWrites {
    /// Whether there is nothing to write.
    pub fn is_empty(&self) -> bool {
        *self == ChangeWrites::default()
    }
}

/// The recorder of one engine.
#[derive(Debug)]
pub struct ChangeRecorder {
    records: BTreeMap<u64, ChangeRecord>,
    next_id: u64,
    dirty: BTreeSet<u64>,
    removed: BTreeSet<u64>,
    /// Counts the changes of the records and of the spans: the page is built again when it
    /// moved.
    revision: u64,
    watched: Watched,
    spans_before: Option<UnixMillis>,
    external_secrets_only_before: Option<UnixMillis>,
    versions: Versions,
    failures: Failures,
    /// The open record of each ExternalSecret and store that is not ready, and the last
    /// closed one, so that a flicker is one line.
    not_ready: HashMap<ObjectKey, u64>,
    /// The last record of the writes of each Secret.
    written: HashMap<ObjectKey, u64>,
    /// The last record of the deletions of each kind and namespace.
    deleted: HashMap<(String, Option<String>), u64>,
    /// The resource version of each Secret, as a hash, by the hash of its key: in memory
    /// only.
    secret_marks: HashMap<u64, u64>,
    baselines: Baselines,
    baselines_changed: bool,
    /// The versions that only a reading told: no Pod of theirs was seen.
    blind: HashMap<ObjectKey, u64>,
    /// The record of the last version of each workload.
    last_version: HashMap<ObjectKey, u64>,
    /// The Applications to read, with the reads that failed.
    wanted: BTreeMap<String, u8>,
    /// The last Application asked for: the next reading goes on after it.
    asked: Option<String>,
    settled_at: Option<UnixMillis>,
    pruned_at: Option<UnixMillis>,
}

impl ChangeRecorder {
    /// The recorder of an engine started at `now`, with what its store holds.
    pub fn new(loaded: LoadedChanges, now: UnixMillis) -> Self {
        let baselines = loaded
            .baselines
            .as_deref()
            .and_then(|json| serde_json::from_str(json).ok())
            .unwrap_or_default();
        let mut recorder = ChangeRecorder {
            next_id: loaded
                .records
                .iter()
                .map(|record| record.id + 1)
                .max()
                .unwrap_or(1),
            records: BTreeMap::new(),
            dirty: BTreeSet::new(),
            removed: BTreeSet::new(),
            revision: 1,
            watched: Watched::new(loaded.spans, now),
            spans_before: None,
            external_secrets_only_before: loaded.external_secrets_only_before,
            versions: Versions::default(),
            failures: Failures::default(),
            not_ready: HashMap::new(),
            written: HashMap::new(),
            deleted: HashMap::new(),
            secret_marks: HashMap::new(),
            baselines,
            baselines_changed: false,
            blind: HashMap::new(),
            last_version: HashMap::new(),
            wanted: BTreeMap::new(),
            asked: None,
            settled_at: None,
            pruned_at: None,
        };
        for record in loaded.records {
            match &record.change {
                Recorded::Failing { end: None, .. } => {
                    recorder.failures.resume(record.object.clone(), record.id);
                }
                Recorded::NotReady { .. } => {
                    recorder.not_ready.insert(record.object.clone(), record.id);
                }
                Recorded::Written { .. } => {
                    recorder.written.insert(record.object.clone(), record.id);
                }
                _ => {}
            }
            recorder.records.insert(record.id, record);
        }
        recorder
    }

    /// The records, the oldest number first.
    pub fn records(&self) -> impl Iterator<Item = &ChangeRecord> {
        self.records.values()
    }

    /// When the cluster was watched.
    pub fn watched(&self) -> &Watched {
        &self.watched
    }

    /// Before this time an older app recorded the ExternalSecrets only.
    pub fn external_secrets_only_before(&self) -> Option<UnixMillis> {
        self.external_secrets_only_before
    }

    /// Moves each time what the page may show moved.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    // ------------------------------------------------------------ records

    fn push(
        &mut self,
        at: UnixMillis,
        exact: bool,
        object: ObjectKey,
        kind: &str,
        change: Recorded,
    ) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.records.insert(
            id,
            ChangeRecord {
                id,
                at,
                exact,
                object,
                kind: kind.to_string(),
                deploys_to: None,
                change,
            },
        );
        self.touch(id);
        id
    }

    fn touch(&mut self, id: u64) {
        self.dirty.insert(id);
        self.revision += 1;
    }

    // ------------------------------------------------------------ Pods

    /// A Pod of the snapshot, when the engine starts: where its workload was.
    pub fn restore_pod(&mut self, key: &ObjectKey, pod: &Pod, now: UnixMillis) {
        let owner = pod_owner(key, pod);
        if let Some(hash) = template_hash(&owner.kind, pod) {
            self.versions.note(&owner.key, hash, pod, now);
        }
    }

    /// A Pod was added (`is_new`: not known, or another one under the same name) or
    /// modified, beside what `state` holds.
    pub fn note_pod(
        &mut self,
        state: &State,
        key: &ObjectKey,
        pod: &Pod,
        is_new: bool,
        seen: Seen,
        now: UnixMillis,
    ) {
        if is_new && pod.meta.deleted_at.is_none() {
            let owner = pod_owner(key, pod);
            if let Some(hash) = template_hash(&owner.kind, pod) {
                match self.versions.note(&owner.key, hash, pod, now) {
                    Noted::Known => {}
                    Noted::New(version) => {
                        self.push_version(owner.key, &owner.kind, version, now);
                    }
                    Noted::Earlier(at) => {
                        if let Some(id) = self.last_version.get(&owner.key).copied()
                            && let Some(record) = self.records.get_mut(&id)
                        {
                            record.at = at.min(record.at);
                            self.touch(id);
                        }
                    }
                }
            }
        }
        let Some((owner, problem)) = owner_and_problem(state, key, pod, now) else {
            return;
        };
        match self.failures.note(&owner.key, &key.name) {
            Failed::Starts => {
                let (at, exact) = match (seen, problem.since) {
                    (Seen::Live, _) => (now, true),
                    (Seen::Found, Some(since)) => (since.min(now), true),
                    (Seen::Found, None) => (now, false),
                };
                let mut reasons = Vec::new();
                add_reason(&mut reasons, &problem);
                let failing = Recorded::Failing {
                    pods: 1,
                    reasons,
                    end: None,
                };
                let workload = owner.key.clone();
                let id = self.push(at, exact, owner.key, &owner.kind, failing);
                let found_at = (seen == Seen::Found).then_some(now);
                self.failures.start(workload, &key.name, id, found_at);
            }
            Failed::Goes {
                record,
                pods: now_failing,
                found_at,
            } => {
                let Some(held) = self.records.get_mut(&record) else {
                    return;
                };
                let mut moved = false;
                // The Pods of one list come in any order: the first that failed counts.
                if found_at == Some(now)
                    && let Some(since) = problem.since
                    && (since < held.at || !held.exact)
                {
                    (held.at, held.exact) = (since.min(now), true);
                    moved = true;
                }
                if let Recorded::Failing { pods, reasons, .. } = &mut held.change {
                    moved |= add_reason(reasons, &problem);
                    if now_failing > *pods {
                        *pods = now_failing;
                        moved = true;
                    }
                }
                if moved {
                    self.touch(record);
                }
            }
        }
    }

    /// The Events are read at last: the Pods between two crashes, which waited for them, are
    /// found now.
    pub fn note_crash_loops(&mut self, state: &State, now: UnixMillis) {
        for (key, pod) in &state.pods {
            let mut containers =
                (pod.init_container_statuses.iter()).chain(&pod.container_statuses);
            if containers.any(|status| runs_between_crashes(state, pod, status, now)) {
                self.note_pod(state, key, pod, false, Seen::Found, now);
            }
        }
    }

    fn push_version(
        &mut self,
        workload: ObjectKey,
        kind: &str,
        version: NewVersion,
        now: UnixMillis,
    ) -> u64 {
        let (at, exact) = version.at.map_or((now, false), |at| (at.min(now), true));
        let change = Recorded::Version {
            number: None,
            image: version.image,
            before: version.before,
        };
        let id = self.push(at, exact, workload.clone(), kind, change);
        self.last_version.insert(workload, id);
        id
    }

    // ------------------------------------------------------------ ExternalSecrets, stores

    /// The `Ready` condition of an ExternalSecret or a store. `before` is what the app held
    /// of it, `None` for an object it did not know or without a condition.
    pub fn note_readiness(
        &mut self,
        key: &ObjectKey,
        created_at: UnixMillis,
        before: Option<bool>,
        after: Readiness<'_>,
        seen: Seen,
        now: UnixMillis,
    ) {
        let last = self
            .not_ready
            .get(key)
            .and_then(|id| self.records.get(id))
            .map(|record| (record.id, record.at, record.change.end()));
        let since = after.since.map(|at| at.min(now));
        let reason = after.reason.and_then(safe_code);
        if after.ready {
            if let Some((id, at, None)) = last {
                self.end_not_ready(
                    id,
                    RecordEnd {
                        at: since.unwrap_or(now).max(at),
                        exact: since.is_some() || seen == Seen::Live,
                        recovered: true,
                    },
                );
            }
            return;
        }
        match last {
            // It fails and goes on failing: the reason may come later.
            Some((id, _, None)) => {
                if let Some(record) = self.records.get_mut(&id)
                    && let Recorded::NotReady { reason: held, .. } = &mut record.change
                    && reason.is_some()
                    && *held != reason
                {
                    *held = reason;
                    self.touch(id);
                }
            }
            // It was ready for a moment only: the same failure.
            Some((id, _, Some(end)))
                if end.recovered
                    && before == Some(true)
                    && since.unwrap_or(now) - end.at < QUIET_MS =>
            {
                if let Some(record) = self.records.get_mut(&id)
                    && let Recorded::NotReady { end, .. } = &mut record.change
                {
                    *end = None;
                    self.touch(id);
                }
            }
            _ => {
                // An object the app did not know was ready once if its condition moved
                // after its creation; one that never was is an issue, not a change.
                let was_ready = match before {
                    Some(before) if seen == Seen::Live => before,
                    Some(true) => true,
                    _ => {
                        seen == Seen::Found
                            && since.is_some_and(|since| since - created_at > QUIET_MS)
                    }
                };
                if !was_ready {
                    return;
                }
                let exact = since.is_some() || seen == Seen::Live;
                let id = self.push(
                    since.unwrap_or(now),
                    exact,
                    key.clone(),
                    key.kind.as_str(),
                    Recorded::NotReady { reason, end: None },
                );
                self.not_ready.insert(key.clone(), id);
            }
        }
    }

    fn end_not_ready(&mut self, id: u64, over: RecordEnd) {
        if let Some(record) = self.records.get_mut(&id)
            && let Recorded::NotReady { end, .. } = &mut record.change
            && end.is_none()
        {
            *end = Some(over);
            self.touch(id);
        }
    }

    // ------------------------------------------------------------ Secrets

    /// The metadata of a Secret says it was written: its resource version is another one.
    /// The first one seen of a Secret only says where it was.
    pub fn note_secret(
        &mut self,
        key: &ObjectKey,
        resource_version: &str,
        seen: Seen,
        now: UnixMillis,
    ) {
        if key.name.starts_with(HELM_SECRET) {
            return;
        }
        let mark = fnv(resource_version.as_bytes());
        let held = self.secret_marks.insert(key_hash(key), mark);
        if held.is_none_or(|held| held == mark) {
            return;
        }
        if let Some(id) = self.written.get(key).copied()
            && let Some(record) = self.records.get_mut(&id)
            && now - record.at < WRITES_TOGETHER_MS
            && let Recorded::Written { times } = &mut record.change
        {
            *times = times.saturating_add(1);
            self.touch(id);
            return;
        }
        let written = Recorded::Written { times: 1 };
        let id = self.push(
            now,
            seen == Seen::Live,
            key.clone(),
            key.kind.as_str(),
            written,
        );
        self.written.insert(key.clone(), id);
    }

    // ------------------------------------------------------------ deletions

    /// An object that a watch follows was deleted.
    pub fn note_deleted(&mut self, key: &ObjectKey, seen: Seen, now: UnixMillis) {
        if key.kind == Kind::Secret {
            self.secret_marks.remove(&key_hash(key));
            if key.name.starts_with(HELM_SECRET) {
                return;
            }
        }
        if let Some(id) = self.not_ready.remove(key) {
            self.end_not_ready(
                id,
                RecordEnd {
                    at: now,
                    exact: seen == Seen::Live,
                    recovered: false,
                },
            );
        }
        self.push_deleted(
            key.clone(),
            key.kind.as_str(),
            None,
            seen == Seen::Live,
            now,
        );
    }

    fn push_deleted(
        &mut self,
        object: ObjectKey,
        kind: &str,
        deploys_to: Option<String>,
        exact: bool,
        at: UnixMillis,
    ) {
        let group = (kind.to_string(), object.namespace.clone());
        if let Some(id) = self.deleted.get(&group).copied()
            && let Some(record) = self.records.get_mut(&id)
            && record.exact == exact
            && record.deploys_to == deploys_to
            && let Recorded::Deleted { count, names, last } = &mut record.change
            && at - *last < DELETIONS_TOGETHER_MS
        {
            *count = count.saturating_add(1);
            *last = at.max(*last);
            if names.len() < CHANGES_MAX_NAMES {
                names.push(object.name);
            }
            self.touch(id);
            return;
        }
        let change = Recorded::Deleted {
            count: 1,
            names: vec![object.name.clone()],
            last: at,
        };
        let id = self.push(at, exact, object, kind, change);
        if let Some(record) = self.records.get_mut(&id) {
            record.deploys_to = deploys_to;
        }
        self.deleted.insert(group, id);
    }

    // ------------------------------------------------------------ Deployments

    /// A reading of every Deployment at `at` (`complete`: none was cut): the numbers of the
    /// versions, and the Deployments that are gone.
    pub fn note_deployments(
        &mut self,
        rows: &[DeploymentReading],
        complete: bool,
        state: &State,
        at: UnixMillis,
    ) {
        let mut waiting: BTreeMap<ObjectKey, Vec<(UnixMillis, u64)>> = BTreeMap::new();
        for record in self.records.values() {
            if matches!(record.change, Recorded::Version { number: None, .. }) {
                let versions = waiting.entry(record.object.clone()).or_default();
                versions.push((record.at, record.id));
            }
        }
        let mut present = BTreeSet::new();
        for row in rows {
            let id = path_of(&row.key);
            present.insert(id.clone());
            let base = self.baselines.deployments.get(&id).cloned();
            let known = base.is_some();
            let mut next = base.unwrap_or_default();
            next.missing = None;
            let held = next.revision;
            if let Some(revision) = row.revision {
                let waiting = waiting.remove(&row.key).unwrap_or_default();
                self.note_revision(&row.key, &mut next, revision, waiting, state, at);
            }
            if !known || next.revision != held {
                self.baselines_changed = true;
            }
            self.baselines.deployments.insert(id, next);
        }
        if !complete {
            return;
        }
        let gone: Vec<(String, UnixMillis)> = missing(
            self.baselines
                .deployments
                .iter_mut()
                .map(|(id, base)| (id, &mut base.missing)),
            &present,
            at,
        );
        for (id, since) in gone {
            self.baselines.deployments.remove(&id);
            self.baselines_changed = true;
            let (namespace, name) = parts_of(&id);
            let key = resource_key("apps", "deployments", namespace, name);
            self.versions.forget(&key);
            let exact = !self.watched_after_gap(since);
            self.push_deleted(key, "Deployment", None, exact, since);
        }
    }

    /// The revision of one Deployment. One more than before is the number of the version
    /// its Pods told; without one, the Deployment went back to an older version, or its new
    /// Pods are not created yet: that is said at the next reading.
    fn note_revision(
        &mut self,
        key: &ObjectKey,
        base: &mut DeploymentBase,
        revision: u32,
        mut waiting: Vec<(UnixMillis, u64)>,
        state: &State,
        at: UnixMillis,
    ) {
        let held = base.revision.filter(|held| *held <= revision);
        // The last one first.
        waiting.sort_unstable_by(|a, b| b.cmp(a));
        if self.number_versions(&waiting, held, revision) || held.is_none() {
            base.revision = Some(revision);
            base.pending = None;
            return;
        }
        if held == Some(revision) {
            base.pending = None;
            self.explain_blind(key, revision, &waiting, at);
            return;
        }
        let Some((_, since)) = base.pending else {
            base.pending = Some((revision, at));
            return;
        };
        base.revision = Some(revision);
        base.pending = None;
        let running = only_template(state, key);
        let back = self.versions.go_back(key, running.as_ref());
        let blind = back.is_none();
        let version = back.unwrap_or(NewVersion {
            at: None,
            image: None,
            before: None,
        });
        let id = self.push_version(key.clone(), "Deployment", version, since);
        if let Some(record) = self.records.get_mut(&id)
            && let Recorded::Version { number, .. } = &mut record.change
        {
            *number = Some(revision);
        }
        if blind {
            self.blind.insert(key.clone(), id);
        }
    }

    /// The first Pod of a version that a reading told before any Pod did (a Deployment
    /// scaled to 0, a quota): the two are one line, with the images of the Pod.
    fn explain_blind(
        &mut self,
        key: &ObjectKey,
        revision: u32,
        waiting: &[(UnixMillis, u64)],
        at: UnixMillis,
    ) {
        // A Pod this young may be of a version the reading does not have yet.
        const YOUNG_MS: i64 = 60_000;
        let Some((_, told)) = waiting.iter().find(|(since, _)| at - since > YOUNG_MS) else {
            return;
        };
        let Some(id) = self.blind.remove(key) else {
            return;
        };
        let is_it = self.records.get(&id).is_some_and(|record| {
            matches!(record.change, Recorded::Version { number: Some(number), .. } if number == revision)
        });
        if !is_it {
            return;
        }
        let Some(pod) = self.records.remove(told) else {
            return;
        };
        self.forget(*told);
        if let Some(record) = self.records.get_mut(&id)
            && let Recorded::Version { image, before, .. } = &mut record.change
            && let Recorded::Version {
                image: seen_image,
                before: seen_before,
                ..
            } = pod.change
        {
            (*image, *before) = (seen_image, seen_before);
            self.touch(id);
        }
    }

    /// Gives `revision`, and the ones just before it down to `held`, to the versions that
    /// have no number yet (`waiting`: their time and record, the last one first). Returns
    /// whether there was one.
    fn number_versions(
        &mut self,
        waiting: &[(UnixMillis, u64)],
        held: Option<u32>,
        revision: u32,
    ) -> bool {
        // Nothing moved since the reading that gave `held`: these Pods came just after it.
        if waiting.is_empty() || held == Some(revision) {
            return false;
        }
        let numbers = (held.unwrap_or(0) + 1..=revision).rev();
        for (&(_, id), next) in waiting.iter().zip(numbers) {
            if let Some(record) = self.records.get_mut(&id)
                && let Recorded::Version { number, .. } = &mut record.change
            {
                *number = Some(next);
                self.touch(id);
            }
        }
        true
    }

    // ------------------------------------------------------------ Applications

    /// A reading of every Application at `at` (`complete`: none was cut): those whose sync
    /// or revision moved are wanted, and those that are gone are recorded.
    pub fn note_applications(
        &mut self,
        rows: &[ApplicationReading],
        complete: bool,
        at: UnixMillis,
    ) {
        let mut present = BTreeSet::new();
        for row in rows {
            let id = path_of(&row.key);
            present.insert(id.clone());
            match self.baselines.applications.get_mut(&id) {
                None => {
                    self.baselines.applications.insert(
                        id,
                        ApplicationBase {
                            sync: row.sync.clone(),
                            revision: row.revision.clone(),
                            told_until: at,
                            failed_until: at,
                            ..ApplicationBase::default()
                        },
                    );
                    self.baselines_changed = true;
                }
                Some(base) => {
                    base.missing = None;
                    if base.sync != row.sync || base.revision != row.revision {
                        base.sync.clone_from(&row.sync);
                        base.revision.clone_from(&row.revision);
                        self.baselines_changed = true;
                        self.wanted.insert(id, 0);
                    }
                }
            }
        }
        if !complete {
            return;
        }
        let gone: Vec<(String, UnixMillis)> = missing(
            self.baselines
                .applications
                .iter_mut()
                .map(|(id, base)| (id, &mut base.missing)),
            &present,
            at,
        );
        for (id, since) in gone {
            let base = self.baselines.applications.remove(&id).unwrap_or_default();
            self.baselines_changed = true;
            self.wanted.remove(&id);
            let exact = !self.watched_after_gap(since);
            self.push_deleted(
                application_key(&id),
                "Application",
                base.deploys_to,
                exact,
                since,
            );
        }
    }

    /// The Applications to read now, at most [`MAX_APPLICATIONS_READ`]: the host reads each
    /// once and gives the answer to [`ChangeRecorder::note_application`]. The others wait
    /// for the next reading, which goes on after the last one asked for: an Application stays
    /// wanted as long as its sync runs, and it must not hold the place of another.
    pub fn wanted_applications(&mut self) -> Vec<ObjectKey> {
        let after = match self.asked.take() {
            Some(asked) => Bound::Excluded(asked),
            None => Bound::Unbounded,
        };
        let next: Vec<String> = self
            .wanted
            .range((after, Bound::Unbounded))
            .chain(&self.wanted)
            .map(|(id, _)| id.clone())
            .take(MAX_APPLICATIONS_READ.min(self.wanted.len()))
            .collect();
        self.asked = next.last().cloned();
        next.iter().map(|id| application_key(id)).collect()
    }

    /// What the read of an Application gave; `None` when it failed.
    pub fn note_application(&mut self, key: &ObjectKey, history: Option<&ApplicationHistory>) {
        let id = path_of(key);
        let Some(history) = history else {
            if let Some(failed) = self.wanted.get_mut(&id) {
                *failed += 1;
                if *failed >= MAX_FAILED_READS {
                    self.wanted.remove(&id);
                }
            }
            return;
        };
        let Some(base) = self.baselines.applications.get_mut(&id) else {
            self.wanted.remove(&id);
            return;
        };
        let own = key.namespace.clone();
        let deploys_to = history
            .destination
            .clone()
            .filter(|namespace| Some(namespace) != own.as_ref());
        let before = base.clone();
        base.deploys_to.clone_from(&deploys_to);
        let mut told = Vec::new();
        for sync in &history.syncs {
            if sync.at > base.told_until {
                base.told_until = sync.at;
                told.push((sync.at, synced(sync)));
            }
        }
        match &history.operation {
            // Its end comes with the next reading.
            ApplicationOperation::Running => {}
            ApplicationOperation::Failed(sync) => {
                if sync.at > base.failed_until {
                    base.failed_until = sync.at;
                    told.push((
                        sync.at,
                        Recorded::SyncFailed {
                            revision: sync.revision.clone(),
                            automated: sync.automated,
                        },
                    ));
                }
                self.wanted.remove(&id);
            }
            ApplicationOperation::Done => {
                self.wanted.remove(&id);
            }
        }
        self.baselines_changed |= *base != before;
        for (at, change) in told {
            let id = self.push(at, true, key.clone(), "Application", change);
            if let Some(record) = self.records.get_mut(&id) {
                record.deploys_to.clone_from(&deploys_to);
            }
        }
    }

    // ------------------------------------------------------------ time

    /// Whether `at` is the first moment of a span: what is found there happened before.
    fn watched_after_gap(&self, at: UnixMillis) -> bool {
        // The readings start within the first minutes of a session.
        const FIRST_READINGS_MS: i64 = 5 * 60_000;
        self.watched
            .spans()
            .last()
            .is_none_or(|span| at - span.from < FIRST_READINGS_MS)
    }

    /// One tick of the engine at `now`. `live`: the sources are watched. The failures move
    /// on only while they are.
    pub fn tick(&mut self, state: &State, live: bool, clock_trusted: bool, now: UnixMillis) {
        if live && self.watched.note(now) {
            self.failures.note_gap();
            self.revision += 1;
        }
        if live && is_due(self.settled_at, now, SETTLE_EVERY_MS) {
            self.settled_at = Some(now);
            for (id, over) in self.failures.settle(state, now) {
                if let Some(record) = self.records.get_mut(&id)
                    && let Recorded::Failing { end, .. } = &mut record.change
                {
                    *end = Some(RecordEnd {
                        at: over.at.max(record.at),
                        ..over
                    });
                    self.touch(id);
                }
            }
            let back = self
                .versions
                .settle(|workload, hash| has_template(state, workload, hash));
            for (workload, version) in back {
                let kind = workload_kind(&workload);
                self.push_version(workload, kind, version, now);
            }
        }
        if clock_trusted && is_due(self.pruned_at, now, PRUNE_EVERY_MS) {
            self.pruned_at = Some(now);
            self.prune(now);
        }
        while self.records.len() > MAX_RECORDS {
            if let Some((id, _)) = self.records.pop_first() {
                self.forget(id);
            }
        }
    }

    fn prune(&mut self, now: UnixMillis) {
        let from = now - CHANGES_RETENTION_MS;
        let old: Vec<u64> = self
            .records
            .values()
            .filter(|record| record.last_at(now) < from)
            .map(|record| record.id)
            .collect();
        for id in old {
            self.records.remove(&id);
            self.forget(id);
        }
        self.watched.prune(now);
        self.spans_before = Some(from);
        self.not_ready.retain(|_, id| self.records.contains_key(id));
        self.written.retain(|_, id| self.records.contains_key(id));
        self.deleted.retain(|_, id| self.records.contains_key(id));
        self.blind.retain(|_, id| self.records.contains_key(id));
        self.last_version
            .retain(|_, id| self.records.contains_key(id));
    }

    fn forget(&mut self, id: u64) {
        self.dirty.remove(&id);
        self.removed.insert(id);
        self.revision += 1;
    }

    /// The store is a new file: everything is to write again.
    pub fn write_again(&mut self) {
        self.dirty = self.records.keys().copied().collect();
        self.removed.clear();
        self.watched.write_again();
        self.baselines_changed = true;
    }

    /// What the store has to write (`force`: the end of the span too, at shutdown).
    pub fn take_writes(&mut self, force: bool) -> ChangeWrites {
        let baselines = std::mem::take(&mut self.baselines_changed)
            .then(|| serde_json::to_string(&self.baselines).ok())
            .flatten();
        ChangeWrites {
            records: std::mem::take(&mut self.dirty)
                .into_iter()
                .filter_map(|id| self.records.get(&id).cloned())
                .collect(),
            removed: std::mem::take(&mut self.removed).into_iter().collect(),
            spans: self.watched.take_writes(force),
            spans_before: self.spans_before.take(),
            baselines,
        }
    }

    /// The store could not write `writes`: they are to write again.
    pub fn put_back(&mut self, writes: &ChangeWrites) {
        self.dirty
            .extend(writes.records.iter().map(|record| record.id));
        self.removed.extend(&writes.removed);
        if !writes.spans.is_empty() {
            self.watched.write_again();
        }
        self.spans_before = self.spans_before.max(writes.spans_before);
        self.baselines_changed |= writes.baselines.is_some();
    }
}

fn synced(sync: &ApplicationSync) -> Recorded {
    Recorded::Synced {
        revision: sync.revision.clone(),
        automated: sync.automated,
    }
}

/// FNV-1a, 64 bits: enough to see that a resource version moved.
fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// `namespace/name` of a key.
fn path_of(key: &ObjectKey) -> String {
    format!(
        "{}/{}",
        key.namespace.as_deref().unwrap_or_default(),
        key.name
    )
}

fn parts_of(path: &str) -> (Option<&str>, &str) {
    match path.split_once('/') {
        Some(("", name)) => (None, name),
        Some((namespace, name)) => (Some(namespace), name),
        None => (None, path),
    }
}

fn application_key(path: &str) -> ObjectKey {
    let (namespace, name) = parts_of(path);
    resource_key(argo::GROUP, argo::APPLICATIONS, namespace, name)
}

/// Counts one more reading without each object that is not `present`; those missing from
/// [`MISSING_READINGS`] in a row are gone since the first.
fn missing<'a>(
    known: impl Iterator<Item = (&'a String, &'a mut Option<(u8, UnixMillis)>)>,
    present: &BTreeSet<String>,
    at: UnixMillis,
) -> Vec<(String, UnixMillis)> {
    let mut gone = Vec::new();
    for (id, missing) in known {
        if present.contains(id) {
            continue;
        }
        let (count, since) = missing.unwrap_or((0, at));
        *missing = Some((count + 1, since));
        if count + 1 >= MISSING_READINGS {
            gone.push((id.clone(), since));
        }
    }
    gone
}

/// The kind of a workload that has versions, from its key.
fn workload_kind(workload: &ObjectKey) -> &'static str {
    use kd_api::ResourceId;
    match workload.kind {
        Kind::Resource(id) if id == ResourceId::of("apps", "statefulsets") => "StatefulSet",
        Kind::Resource(id) if id == ResourceId::of("apps", "daemonsets") => "DaemonSet",
        _ => "Deployment",
    }
}

/// The Pods of `workload` that are not being deleted.
fn pods_of<'a>(
    state: &'a State,
    workload: &'a ObjectKey,
) -> impl Iterator<Item = (&'a ObjectKey, &'a Pod)> {
    pods_of_namespace(state, workload.namespace.as_deref())
        .filter(|(key, pod)| pod.meta.deleted_at.is_none() && pod_owner(key, pod).key == *workload)
}

/// Whether a Pod of `workload` has the template `hash`.
fn has_template(state: &State, workload: &ObjectKey, hash: &Sym) -> bool {
    let kind = workload_kind(workload);
    pods_of(state, workload).any(|(_, pod)| template_hash(kind, pod) == Some(hash))
}

/// The template of the Pods of the Deployment `workload`, when they all have the same.
fn only_template(state: &State, workload: &ObjectKey) -> Option<Sym> {
    let mut hashes = pods_of(state, workload)
        .filter_map(|(_, pod)| template_hash("Deployment", pod))
        .cloned();
    let first = hashes.next()?;
    hashes.all(|hash| hash == first).then_some(first)
}
