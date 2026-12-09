//! The dataset of the testkit and of the tests, generated deterministically from a
//! seed: Pods in many namespaces on many nodes with a realistic status mix, the ESO
//! bench, the full scenario S1, and the multi-track and S4 stories (`crate::stories`).
//!
//! Every object is produced in API server form, as the fake cluster of the tests serves
//! it to the real decoders of kd-core. Pods are generated as compact models first (fast),
//! their JSON only when a list needs it.

mod eso;
mod names;
pub(crate) mod pods;
pub(crate) mod time;

use kd_api::{Kind, UnixMillis};
use serde_json::Value;

use self::eso::EsModel;
use self::names::{APPS, SUFFIX_ALPHABET, namespace_name, unique_suffix};
use self::pods::{OwnerKind, PodModel, PodState, Workload};
use self::time::{DAY, HOUR, MINUTE, rfc3339, whole_second};
use crate::rng::Rng;
use crate::stories::{
    CRASH_LOOPING, CRASH_NAMESPACE, CRASH_PODS, CRASH_REPLICA_SET, MULTI_PODS, MULTI_REPLICA_SET,
    RESOLVING_FAILING, RESOLVING_NAMESPACE, RESOLVING_PODS, RESOLVING_REPLICA_SET, S1_NAMESPACE,
    S1_PODS, S1_REPLICA_SET, S4_PODS, S4_REPLICA_SET, UNSCHEDULABLE_FIRST_POD,
    UNSCHEDULABLE_MESSAGE, UNSCHEDULABLE_NAMESPACE, UNSCHEDULABLE_PENDING,
    UNSCHEDULABLE_REPLICA_SET, UNSCHEDULABLE_RUNNING,
};

/// Workload names of the stories in the S1 namespace, never given to a random workload.
const STORY_WORKLOADS: [&str; 3] = [S1_REPLICA_SET, MULTI_REPLICA_SET, S4_REPLICA_SET];

/// Number of Pods of the stories (all in the S1 namespace).
const STORY_POD_COUNT: usize = S1_PODS.len() + MULTI_PODS.len() + S4_PODS.len();

/// Number of Pods of the Issues stories (crash loop, unschedulable, resolving), taken from
/// the quota of the last namespace, so that the random Pods of every other namespace stay
/// what they were before these stories.
const ISSUE_STORY_POD_COUNT: usize =
    CRASH_PODS.len() + UNSCHEDULABLE_PENDING + UNSCHEDULABLE_RUNNING + RESOLVING_PODS.len();

/// When the crash loop of the crash-looping story began, before the start.
const CRASH_FOR: i64 = 2 * HOUR + 48 * MINUTE;

/// When the Pods of the unschedulable story were created (and became unschedulable).
const UNSCHEDULABLE_FOR: i64 = 6 * MINUTE;

/// When the image pull of the resolving story began failing.
const RESOLVING_FOR: i64 = HOUR + 12 * MINUTE;

/// What to generate. The tests and the testkit use [`DatasetConfig::small`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DatasetConfig {
    /// Number of generated Pods (the story Pods included).
    pub(crate) pod_count: usize,
    /// Number of generated namespaces (at least 1; the first one is `payments`).
    pub(crate) namespace_count: usize,
    /// Number of generated nodes (at least 1).
    pub(crate) node_count: usize,
    /// Number of ExternalSecrets of the ESO bench (the story ones come on top).
    pub(crate) external_secret_count: usize,
    /// Seed of the generator: the same seed and start give the same dataset.
    pub(crate) seed: u64,
}

impl DatasetConfig {
    /// The small dataset: 300 Pods in 6 namespaces on 30 nodes, 40 ExternalSecrets in
    /// the bench, seed 1.
    pub(crate) fn small() -> Self {
        DatasetConfig {
            pod_count: 300,
            namespace_count: 6,
            node_count: 30,
            external_secret_count: 40,
            seed: 1,
        }
    }
}

/// One initial list of a cluster-wide watch: its kind and its objects.
pub(crate) struct ListObjects {
    /// The watched kind.
    pub(crate) kind: Kind,
    /// The raw objects, in list order.
    pub(crate) objects: Vec<Value>,
}

/// The generated cluster.
#[derive(Debug)]
pub(crate) struct Dataset {
    start: UnixMillis,
    namespaces: Vec<String>,
    workloads: Vec<Workload>,
    pods: Vec<PodModel>,
    external_secrets: Vec<EsModel>,
}

impl Dataset {
    /// Generates the dataset of `config`, dated around `start`.
    pub(crate) fn generate(config: &DatasetConfig, start: UnixMillis) -> Dataset {
        let start = whole_second(start);
        let mut rng = Rng::new(config.seed);
        let namespaces: Vec<String> = (0..config.namespace_count.max(1))
            .map(namespace_name)
            .collect();
        let mut builder = PodBuilder {
            rng: Rng::new(config.seed ^ 0x5EED_F00D),
            start,
            node_count: config.node_count.max(1),
            seed: config.seed,
            workloads: Vec::new(),
            pods: Vec::new(),
        };
        builder.add_s1_workload();
        builder.add_story_workloads();
        builder.fill_namespaces(&namespaces, config.pod_count);
        // After the random Pods, in their namespaces (added when the dataset has none).
        let mut all_namespaces = namespaces.clone();
        builder.add_issue_stories(&mut all_namespaces);
        let mut external_secrets = vec![eso::s1_external_secret(start)];
        external_secrets.extend(eso::bench_external_secrets(
            config.external_secret_count,
            &namespaces,
            start,
            &mut rng,
        ));
        // After the bench, so that the bench stays the same as before the stories were
        // added.
        external_secrets.extend(eso::story_external_secrets(start));
        let PodBuilder {
            workloads, pods, ..
        } = builder;
        Dataset {
            start,
            namespaces: all_namespaces,
            workloads,
            pods,
            external_secrets,
        }
    }

    /// Number of Pods.
    pub(crate) fn pod_count(&self) -> usize {
        self.pods.len()
    }

    /// The JSON of Pod number `index`, `None` past the end.
    pub(crate) fn pod_json(&self, index: usize) -> Option<Value> {
        let pod = self.pods.get(index)?;
        let workload = &self.workloads[pod.workload];
        Some(pods::pod_json(
            pod,
            workload,
            &self.namespaces[workload.namespace],
        ))
    }

    /// The initial lists of every kind but Pods, in the order they are sent: stores,
    /// ExternalSecrets, Secrets, ConfigMaps (the one of the multi-track story), Events
    /// (failing ExternalSecrets, then the pull Secret Events of the multi-track Pods).
    pub(crate) fn small_lists(&self) -> Vec<ListObjects> {
        let secret_stores = vec![eso::s1_secret_store_json(self.start)];
        let cluster_stores = vec![eso::bench_store_json(self.start)];
        let external_secrets = self
            .external_secrets
            .iter()
            .map(eso::external_secret_json)
            .collect();
        let secrets = self
            .external_secrets
            .iter()
            .filter_map(eso::secret_json)
            .collect();
        let mut events: Vec<Value> = self
            .external_secrets
            .iter()
            .filter_map(|model| eso::update_failed_event_json(model, self.start))
            .collect();
        events.extend(self.pods.iter().filter_map(|pod| {
            let namespace = &self.namespaces[self.workloads[pod.workload].namespace];
            pods::pull_secret_event_json(pod, namespace, self.start)
        }));
        events.extend(self.issue_story_events());
        vec![
            ListObjects {
                kind: Kind::SecretStore,
                objects: secret_stores,
            },
            ListObjects {
                kind: Kind::ClusterSecretStore,
                objects: cluster_stores,
            },
            ListObjects {
                kind: Kind::ExternalSecret,
                objects: external_secrets,
            },
            ListObjects {
                kind: Kind::Secret,
                objects: secrets,
            },
            ListObjects {
                kind: Kind::ConfigMap,
                objects: vec![eso::story_config_map_json(self.start)],
            },
            ListObjects {
                kind: Kind::Event,
                objects: events,
            },
        ]
    }

    /// The Warning Events of the Issues stories: `BackOff` on the first crash-looping Pod,
    /// `FailedScheduling` on the first unschedulable one.
    fn issue_story_events(&self) -> Vec<Value> {
        let start = self.start;
        let event = |namespace: &str,
                     pod: &str,
                     reason: &str,
                     message: &str,
                     count: u32,
                     first: i64,
                     number: u64| {
            serde_json::json!({
                "apiVersion": "v1",
                "kind": "Event",
                "metadata": {"name": format!("{pod}.{:x}", 0x1c3d_5e7f_u64 + number),
                    "namespace": namespace, "uid": pods::uid(9, number),
                    "creationTimestamp": rfc3339(first)},
                "involvedObject": {"apiVersion": "v1", "kind": "Pod", "namespace": namespace,
                    "name": pod},
                "type": "Warning",
                "reason": reason,
                "message": message,
                "count": count,
                "firstTimestamp": rfc3339(first),
                "lastTimestamp": rfc3339(start - MINUTE),
            })
        };
        let crash_pod = CRASH_PODS[0];
        vec![
            event(
                CRASH_NAMESPACE,
                crash_pod,
                "BackOff",
                &format!(
                    "Back-off restarting failed container app in pod {crash_pod}_{CRASH_NAMESPACE}"
                ),
                38,
                start - CRASH_FOR,
                1,
            ),
            event(
                UNSCHEDULABLE_NAMESPACE,
                UNSCHEDULABLE_FIRST_POD,
                "FailedScheduling",
                UNSCHEDULABLE_MESSAGE,
                17,
                start - UNSCHEDULABLE_FOR,
                2,
            ),
        ]
    }
}

/// Builds workloads and their Pods.
struct PodBuilder {
    rng: Rng,
    start: UnixMillis,
    node_count: usize,
    seed: u64,
    workloads: Vec<Workload>,
    pods: Vec<PodModel>,
}

impl PodBuilder {
    /// The ReplicaSet of scenario S1 and its three Pods, in namespace 0 (`payments`).
    fn add_s1_workload(&mut self) {
        let workload = self.push_workload(Workload {
            namespace: 0,
            name: S1_REPLICA_SET.to_string(),
            kind: OwnerKind::ReplicaSet,
            image: "registry.example/api:2.14.0".to_string(),
            sidecar: false,
            number: 0,
        });
        for name in S1_PODS {
            let node = self.random_node();
            let number = self.pods.len() as u64;
            self.pods.push(PodModel {
                workload,
                name: name.to_string(),
                state: PodState::MissingKey,
                node: Some(node),
                created_at: self.start - HOUR,
                restarts: 0,
                last_restart_at: None,
                deleting_at: None,
                number,
                since: None,
            });
        }
    }

    /// The ReplicaSets of the multi-track and S4 stories and their two Pods each, in
    /// namespace 0 (`payments`), next to S1.
    fn add_story_workloads(&mut self) {
        let stories: [(&str, &[&str], PodState, &str); 2] = [
            (
                MULTI_REPLICA_SET,
                &MULTI_PODS,
                PodState::UnmappedKey,
                "registry.example/checkout:3.2.0",
            ),
            (
                S4_REPLICA_SET,
                &S4_PODS,
                PodState::StaleSecret,
                "registry.example/worker:1.8.4",
            ),
        ];
        for (workload_name, pod_names, state, image) in stories {
            let number = self.workloads.len() as u64;
            let workload = self.push_workload(Workload {
                namespace: 0,
                name: workload_name.to_string(),
                kind: OwnerKind::ReplicaSet,
                image: image.to_string(),
                sidecar: false,
                number,
            });
            for name in pod_names {
                let node = self.random_node();
                let number = self.pods.len() as u64;
                self.pods.push(PodModel {
                    workload,
                    name: (*name).to_string(),
                    state,
                    node: Some(node),
                    created_at: self.start - 2 * DAY,
                    restarts: 0,
                    last_restart_at: None,
                    deleting_at: None,
                    number,
                    since: None,
                });
            }
        }
    }

    /// Fills every namespace with workloads until `pod_count` Pods exist in all (the
    /// story Pods included), spread evenly over the namespaces.
    fn fill_namespaces(&mut self, namespaces: &[String], pod_count: usize) {
        let namespace_count = namespaces.len();
        for (namespace, namespace_name) in namespaces.iter().enumerate() {
            let mut quota =
                pod_count / namespace_count + usize::from(namespace < pod_count % namespace_count);
            if namespace_name == S1_NAMESPACE {
                quota = quota.saturating_sub(STORY_POD_COUNT);
            }
            if namespace + 1 == namespace_count {
                quota = quota.saturating_sub(ISSUE_STORY_POD_COUNT);
            }
            let mut used_names: Vec<String> = STORY_WORKLOADS
                .iter()
                .map(|name| name.to_string())
                .collect();
            while quota > 0 {
                let added = self.add_workload(namespace, quota, &mut used_names);
                quota -= added;
            }
        }
    }

    /// The Issues stories (see [`crate::stories`]): the crash-looping, unschedulable and
    /// resolving Deployments, in their namespaces (added to `namespaces` when missing).
    fn add_issue_stories(&mut self, namespaces: &mut Vec<String>) {
        let mut namespace_of = |name: &str| match namespaces.iter().position(|known| known == name)
        {
            Some(index) => index,
            None => {
                namespaces.push(name.to_string());
                namespaces.len() - 1
            }
        };
        let crash = namespace_of(CRASH_NAMESPACE);
        let unschedulable = namespace_of(UNSCHEDULABLE_NAMESPACE);
        let resolving = namespace_of(RESOLVING_NAMESPACE);
        let start = self.start;

        let workload = self.story_workload(
            crash,
            CRASH_REPLICA_SET,
            "registry.example/checkout-api:4.2.1",
        );
        for (index, name) in CRASH_PODS.iter().enumerate() {
            let crashing = index < CRASH_LOOPING;
            let mut pod = self.story_pod(workload, name, start - 3 * DAY);
            if crashing {
                pod.state = PodState::CrashLoopBackOff;
                pod.restarts = 38;
                pod.last_restart_at = Some(start - MINUTE);
                pod.since = Some(start - CRASH_FOR);
            }
            self.pods.push(pod);
        }

        let workload = self.story_workload(
            unschedulable,
            UNSCHEDULABLE_REPLICA_SET,
            "registry.example/spark:3.5.4",
        );
        let pending = (0..UNSCHEDULABLE_PENDING).map(|index| (index, true));
        let running =
            (0..UNSCHEDULABLE_RUNNING).map(|index| (UNSCHEDULABLE_PENDING + index, false));
        for (index, is_pending) in pending.chain(running) {
            let name = if index == 0 {
                UNSCHEDULABLE_FIRST_POD.to_string()
            } else {
                format!("{UNSCHEDULABLE_REPLICA_SET}-{}", story_suffix(index as u64))
            };
            let created = if is_pending {
                start - UNSCHEDULABLE_FOR
            } else {
                start - 2 * DAY
            };
            let mut pod = self.story_pod(workload, &name, created);
            if is_pending {
                pod.state = PodState::Unschedulable;
                pod.node = None;
                pod.since = Some(created);
            }
            self.pods.push(pod);
        }

        let workload = self.story_workload(
            resolving,
            RESOLVING_REPLICA_SET,
            "registry.example/search-indexer:2.0.3",
        );
        for (index, name) in RESOLVING_PODS.iter().enumerate() {
            let mut pod = self.story_pod(workload, name, start - RESOLVING_FOR - MINUTE);
            if index < RESOLVING_FAILING {
                pod.state = PodState::ImagePullBackOff;
                pod.since = Some(start - RESOLVING_FOR);
            }
            self.pods.push(pod);
        }
    }

    /// A ReplicaSet of a story.
    fn story_workload(&mut self, namespace: usize, name: &str, image: &str) -> usize {
        let number = self.workloads.len() as u64;
        self.push_workload(Workload {
            namespace,
            name: name.to_string(),
            kind: OwnerKind::ReplicaSet,
            image: image.to_string(),
            sidecar: false,
            number,
        })
    }

    /// A running Pod of a story, created at `created`.
    fn story_pod(&mut self, workload: usize, name: &str, created: UnixMillis) -> PodModel {
        let node = self.random_node();
        let number = self.pods.len() as u64;
        PodModel {
            workload,
            name: name.to_string(),
            state: PodState::Running,
            node: Some(node),
            created_at: whole_second(created),
            restarts: 0,
            last_restart_at: None,
            deleting_at: None,
            number,
            since: None,
        }
    }

    /// Adds one workload of at most `quota` Pods to `namespace`; returns its Pod count.
    fn add_workload(&mut self, namespace: usize, quota: usize, used: &mut Vec<String>) -> usize {
        let is_job = self.rng.chance(80);
        let size = if is_job {
            self.rng.between(1, 12)
        } else {
            self.rng.between(2, 40)
        };
        let size = usize::try_from(size).unwrap_or(1).min(quota).max(1);
        let app = APPS[self.rng.index(APPS.len())];
        let name = self.unique_workload_name(app, is_job, used);
        let minor = self.rng.below(30);
        let patch = self.rng.below(10);
        let sidecar = !is_job && self.rng.chance(250);
        let number = self.workloads.len() as u64;
        let workload = self.push_workload(Workload {
            namespace,
            name: name.clone(),
            kind: if is_job {
                OwnerKind::Job
            } else {
                OwnerKind::ReplicaSet
            },
            image: format!("registry.example/{app}:1.{minor}.{patch}"),
            sidecar,
            number,
        });
        let created = self.start - self.random_age();
        for _ in 0..size {
            let number = self.pods.len() as u64;
            let pod_name = format!("{name}-{}", unique_suffix(number, self.seed));
            let state = if is_job {
                self.job_state()
            } else {
                self.replica_state()
            };
            let pod = self.pod_model(workload, pod_name, state, created, number);
            self.pods.push(pod);
        }
        size
    }

    /// A workload name not used yet in the namespace: `api-5c8d7f9b4c` for a ReplicaSet,
    /// `report-29384710` for a Job.
    fn unique_workload_name(&mut self, app: &str, is_job: bool, used: &mut Vec<String>) -> String {
        loop {
            let name = if is_job {
                format!("{app}-{}", self.rng.between(29_000_000, 29_999_999))
            } else {
                format!("{app}-{}", self.rng.word(SUFFIX_ALPHABET, 10))
            };
            if !used.contains(&name) {
                used.push(name.clone());
                return name;
            }
        }
    }

    /// Adds a workload and returns its index.
    fn push_workload(&mut self, workload: Workload) -> usize {
        self.workloads.push(workload);
        self.workloads.len() - 1
    }

    /// The model of one Pod of a workload created at `created`.
    fn pod_model(
        &mut self,
        workload: usize,
        name: String,
        state: PodState,
        created: UnixMillis,
        number: u64,
    ) -> PodModel {
        let jitter = i64::try_from(self.rng.below(120)).unwrap_or(0) * 1_000;
        // Some Pods were recreated recently (rollouts, evictions): younger than their
        // workload, which gives the Age column its spread (12m, 3h, 5d).
        let created_at = if self.rng.chance(150) {
            self.start - i64::try_from(self.rng.between(2, 180)).unwrap_or(2) * MINUTE
        } else {
            created + jitter
        };
        let (restarts, last_restart_at) = match state {
            PodState::CrashLoopBackOff => (
                u32::try_from(self.rng.between(5, 60)).unwrap_or(5),
                Some(self.start - i64::try_from(self.rng.between(1, 4)).unwrap_or(1) * MINUTE),
            ),
            PodState::OomKilled => (
                u32::try_from(self.rng.between(1, 8)).unwrap_or(1),
                Some(self.start - i64::try_from(self.rng.between(1, 30)).unwrap_or(1) * MINUTE),
            ),
            PodState::Running if self.rng.chance(100) => (
                u32::try_from(self.rng.between(1, 3)).unwrap_or(1),
                Some(self.start - i64::try_from(self.rng.between(10, 600)).unwrap_or(10) * MINUTE),
            ),
            _ => (0, None),
        };
        let node = (state != PodState::Pending).then(|| self.random_node());
        // A Pod stuck in Terminating was asked to stop a few minutes ago.
        let deleting_at = (state == PodState::Terminating).then(|| {
            let minutes = i64::try_from(self.rng.between(1, 15)).unwrap_or(1);
            whole_second(self.start - minutes * MINUTE)
        });
        PodModel {
            workload,
            name,
            state,
            node,
            created_at: whole_second(created_at),
            restarts,
            last_restart_at: last_restart_at.map(whole_second),
            deleting_at,
            number,
            since: None,
        }
    }

    /// The age of a workload: from 10 minutes to 40 days, mostly days.
    fn random_age(&mut self) -> i64 {
        let roll = self.rng.below(100);
        if roll < 10 {
            i64::try_from(self.rng.between(10, 180)).unwrap_or(10) * MINUTE
        } else if roll < 35 {
            i64::try_from(self.rng.between(3, 47)).unwrap_or(3) * HOUR
        } else {
            i64::try_from(self.rng.between(2, 40)).unwrap_or(2) * DAY
        }
    }

    /// A random node index.
    fn random_node(&mut self) -> u32 {
        u32::try_from(self.rng.index(self.node_count)).unwrap_or(0)
    }

    /// The state of a ReplicaSet Pod, per mille: Running 935, CrashLoopBackOff 18,
    /// Pending 10, ContainerCreating 10, Init 8, Terminating 6, RunningNotReady 5,
    /// OOMKilled 4, ImagePullBackOff 4.
    fn replica_state(&mut self) -> PodState {
        let roll = self.rng.below(1_000);
        let thresholds: [(u64, PodState); 9] = [
            (935, PodState::Running),
            (953, PodState::CrashLoopBackOff),
            (963, PodState::Pending),
            (973, PodState::ContainerCreating),
            (977, PodState::Init { done: 0 }),
            (981, PodState::Init { done: 1 }),
            (987, PodState::Terminating),
            (992, PodState::RunningNotReady),
            (996, PodState::OomKilled),
        ];
        thresholds
            .iter()
            .find(|(limit, _)| roll < *limit)
            .map_or(PodState::ImagePullBackOff, |(_, state)| *state)
    }

    /// The state of a Job Pod: Completed 92 %, Error 5 %, OOMKilled 3 %.
    fn job_state(&mut self) -> PodState {
        match self.rng.below(100) {
            0..=91 => PodState::Completed,
            92..=96 => PodState::Error,
            _ => PodState::OomKilled,
        }
    }
}

/// A Pod name suffix of a story (five letters and digits, like a ReplicaSet's Pods),
/// the same on every run.
fn story_suffix(number: u64) -> String {
    const ALPHABET: &[u8] = b"bcdfghjklmnpqrstvwxz2456789";
    let mut value = number.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x5DEE_CE66;
    (0..5)
        .map(|_| {
            let index = (value % ALPHABET.len() as u64) as usize;
            value /= ALPHABET.len() as u64;
            char::from(ALPHABET[index])
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    const START: UnixMillis = 1_794_643_200_000;

    fn small() -> Dataset {
        Dataset::generate(&DatasetConfig::small(), START)
    }

    #[test]
    fn the_requested_pod_count_is_generated_with_unique_names() {
        let dataset = small();
        assert_eq!(dataset.pod_count(), 300);
        let names: HashSet<(String, String)> = (0..dataset.pod_count())
            .filter_map(|index| dataset.pod_json(index))
            .map(|pod| {
                let text = |field: &str| pod["metadata"][field].as_str().unwrap_or("").to_string();
                (text("namespace"), text("name"))
            })
            .collect();
        assert_eq!(names.len(), 300);
        assert!(names.contains(&(S1_NAMESPACE.to_string(), S1_PODS[0].to_string())));
        for story_pod in crate::stories::story_pods() {
            assert!(
                names.contains(&(S1_NAMESPACE.to_string(), story_pod.to_string())),
                "{story_pod}"
            );
        }
    }

    #[test]
    fn the_same_seed_gives_the_same_dataset() {
        let first = small();
        let second = small();
        for index in 0..first.pod_count() {
            assert_eq!(first.pod_json(index), second.pod_json(index), "Pod {index}");
        }
        let objects = |dataset: &Dataset| -> Vec<Value> {
            dataset
                .small_lists()
                .into_iter()
                .flat_map(|list| list.objects)
                .collect()
        };
        assert_eq!(objects(&first), objects(&second));
        let other = DatasetConfig {
            seed: 2,
            ..DatasetConfig::small()
        };
        let third = Dataset::generate(&other, START);
        assert_ne!(first.pod_json(42), third.pod_json(42));
    }

    #[test]
    fn small_lists_hold_s1_and_the_bench() {
        let dataset = small();
        let lists = dataset.small_lists();
        let count = |kind: Kind| {
            lists
                .iter()
                .find(|list| list.kind == kind)
                .map_or(0, |list| list.objects.len())
        };
        // S1, the 40 of the bench, and the two stories.
        assert_eq!(count(Kind::ExternalSecret), 43);
        assert_eq!(count(Kind::SecretStore), 1);
        assert_eq!(count(Kind::ClusterSecretStore), 1);
        assert_eq!(count(Kind::ConfigMap), 1);
        assert!(count(Kind::Secret) >= 42);
        // At least the S1 and S4 UpdateFailed Events and the two pull Secret Events.
        assert!(count(Kind::Event) >= 4);
    }
}
