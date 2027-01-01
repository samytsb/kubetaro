//! What the app keeps of the usage: the last reading, and the readings of the last hour
//! ([`HISTORY_MS`]) for every Pod, Node and workload. In memory only: the curves begin
//! when the app opened.
//!
//! - A Pod that was not measured this time keeps its curve while the app holds the Pod; one
//!   that is gone loses it at the next reading. A Node keeps its curve until its last point is
//!   out of the hour. A workload adds up the Pods it had at each reading, so a rollout does not
//!   rewrite its past.
//! - A reading that fails keeps the last numbers for a while ([`STALE_TURNS`]), then nothing
//!   is said to be used any more. It never writes a zero.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use kd_api::time::DurationMillis;
use kd_api::usage::{
    Amount, ContainerUsage, HISTORY_MS, Meters, Usage, UsagePoint, UsageSnapshot, UsageState,
    WorkloadKey,
};
use kd_api::{Kind, ObjectKey, UnixMillis};

use super::read::{MeasuredPod, UsageRead, UsageReading};
use crate::live::asked_again;
use crate::model::{Pod, State};

/// Turns without an answer after which the last numbers are too old to be shown.
const STALE_TURNS: DurationMillis = 5;

/// The label that tells the hash a Deployment gave to its ReplicaSet.
const TEMPLATE_HASH: &str = "pod-template-hash";

type Points = Arc<[UsagePoint]>;

/// The last reading of the Pods, or of the Nodes.
#[derive(Debug, Default)]
struct Side {
    state: UsageState,
    /// When it was read last.
    at: Option<UnixMillis>,
}

impl Side {
    /// Records how a read ended. Returns whether the last numbers are now too old.
    fn note<T>(&mut self, read: &UsageRead<T>, at: UnixMillis, every: DurationMillis) -> bool {
        self.state = match read {
            UsageRead::Read(_) => {
                self.at = Some(at);
                UsageState::Ready
            }
            UsageRead::NotServed => UsageState::NotServed,
            UsageRead::Forbidden => UsageState::Forbidden,
            UsageRead::Failed(code) => UsageState::Failed(asked_again(*code)),
        };
        match (self.state, self.at) {
            (UsageState::Ready, _) => false,
            (UsageState::Failed(_), Some(last)) => at - last > every * STALE_TURNS,
            _ => true,
        }
    }
}

/// The usage of the Pods, the Nodes and the workloads.
#[derive(Debug, Default)]
pub struct UsageTracker {
    revision: u32,
    since: Option<UnixMillis>,
    every: DurationMillis,
    pods: Side,
    nodes: Side,
    /// The last measure of each Pod.
    measured: HashMap<ObjectKey, MeasuredPod>,
    /// The last measure of each Node.
    measured_nodes: HashMap<Arc<str>, Amount>,
    pod_points: HashMap<ObjectKey, Points>,
    node_points: HashMap<Arc<str>, Points>,
    workload_points: HashMap<WorkloadKey, Points>,
    /// What the workloads were at the last reading.
    workloads: HashMap<WorkloadKey, Sum>,
}

/// The Pods of a workload, added up.
#[derive(Debug, Clone, Default)]
struct Sum {
    meters: Meters,
    used: Amount,
    /// Its Pods, and those that were measured.
    pods: u32,
    measured: u32,
}

impl Sum {
    fn add(&mut self, asked: &Meters, used: Option<Amount>) {
        let first = self.pods == 0;
        self.pods += 1;
        for (sum, own) in [
            (&mut self.meters.cpu, &asked.cpu),
            (&mut self.meters.memory, &asked.memory),
        ] {
            sum.request = match (sum.request, own.request) {
                (None, None) => None,
                (sum, own) => Some(sum.unwrap_or(0).saturating_add(own.unwrap_or(0))),
            };
            // One Pod without a limit: the workload has none.
            sum.limit = match (sum.limit, own.limit) {
                (_, Some(own)) if first => Some(own),
                (Some(sum), Some(own)) => Some(sum.saturating_add(own)),
                _ => None,
            };
        }
        if let Some(used) = used {
            self.used = self.used.plus(used);
            self.measured += 1;
        }
    }
}

impl UsageTracker {
    /// Records a reading, given the Pods the app holds.
    pub fn read(&mut self, reading: &UsageReading, state: &State) {
        self.every = DurationMillis::try_from(reading.every.as_millis()).unwrap_or(HISTORY_MS);
        let at = reading.at;
        if self.pods.note(&reading.pods, at, self.every) {
            self.measured.clear();
        }
        if self.nodes.note(&reading.nodes, at, self.every) {
            self.measured_nodes.clear();
        }
        if let UsageRead::Read(pods) = &reading.pods {
            self.since.get_or_insert(at);
            self.read_pods(pods, state, at);
        }
        if let UsageRead::Read(nodes) = &reading.nodes {
            self.since.get_or_insert(at);
            self.measured_nodes = nodes
                .iter()
                .map(|node| (Arc::from(node.name.as_str()), node.used))
                .collect();
            for (name, used) in &self.measured_nodes {
                push(
                    self.node_points.entry(Arc::clone(name)).or_default(),
                    at,
                    *used,
                );
            }
            // metrics-server leaves out a Node it could not reach this time.
            self.node_points.retain(|_, points| is_recent(points, at));
        }
        self.add_up(state);
        if matches!(reading.pods, UsageRead::Read(_)) {
            for (key, sum) in &self.workloads {
                if sum.measured > 0 {
                    push(
                        self.workload_points.entry(key.clone()).or_default(),
                        at,
                        sum.used,
                    );
                }
            }
            // One without any Pod keeps its curve until the last point is out of the hour.
            self.workload_points
                .retain(|key, points| self.workloads.contains_key(key) || is_recent(points, at));
        }
        self.revision = self.revision.wrapping_add(1).max(1);
    }

    /// Adds up the last reading again: it came before the list of the Pods, which say what
    /// each asks for, before the new size of one, or before the Nodes. Returns whether there is a
    /// reading.
    pub fn recount(&mut self, state: &State) -> bool {
        if self.since.is_none() {
            return false;
        }
        self.add_up(state);
        self.revision = self.revision.wrapping_add(1).max(1);
        true
    }

    fn read_pods(&mut self, pods: &[MeasuredPod], state: &State, at: UnixMillis) {
        self.measured = pods
            .iter()
            .map(|pod| {
                (
                    ObjectKey::namespaced(Kind::Pod, &pod.namespace, &pod.name),
                    pod.clone(),
                )
            })
            .collect();
        self.pod_points
            .retain(|key, _| self.measured.contains_key(key) || state.pods.contains_key(key));
        for (key, pod) in &self.measured {
            push(
                self.pod_points.entry(key.clone()).or_default(),
                at,
                pod.used(),
            );
        }
    }

    /// Adds up the Pods of each workload.
    fn add_up(&mut self, state: &State) {
        self.workloads.clear();
        for (key, pod) in &state.pods {
            if pod.has_ended() {
                continue;
            }
            let asked = pod.meters();
            let used = self.used(key);
            for workload in workloads_of(pod) {
                self.workloads
                    .entry(workload)
                    .or_default()
                    .add(&asked, used);
            }
        }
    }

    /// What the Pod `key` used at the last reading.
    pub fn used(&self, key: &ObjectKey) -> Option<Amount> {
        self.measured.get(key).map(MeasuredPod::used)
    }

    /// Grows by one at each reading, and when the last one is added up again.
    pub fn revision(&self) -> u32 {
        self.revision
    }

    /// Everything at this instant. `rooms` is what each Node offers and is asked for.
    pub fn snapshot<'a>(
        &self,
        state: &State,
        rooms: impl Iterator<Item = (&'a Arc<str>, Meters)>,
    ) -> UsageSnapshot {
        let rooms: HashMap<&Arc<str>, Meters> = rooms.collect();
        let known: HashSet<&ObjectKey> =
            self.measured.keys().chain(self.pod_points.keys()).collect();
        let pods = known
            .into_iter()
            .map(|key| {
                let usage = self.pod_usage(key, state.pods.get(key));
                (key.clone(), Arc::new(usage))
            })
            .collect();
        let nodes = self
            .node_points
            .iter()
            .map(|(name, points)| {
                let used = self.measured_nodes.get(name).copied();
                let usage = Usage {
                    meters: rooms.get(name).copied().unwrap_or_default().with_used(used),
                    points: Arc::clone(points),
                    ..Usage::default()
                };
                (Arc::clone(name), Arc::new(usage))
            })
            .collect();
        let workloads = self
            .workloads
            .iter()
            .filter(|(key, sum)| sum.measured > 0 || self.workload_points.contains_key(*key))
            .map(|(key, sum)| {
                let used = (sum.measured > 0).then_some(sum.used);
                let usage = Usage {
                    meters: sum.meters.with_used(used),
                    points: self.workload_points.get(key).cloned().unwrap_or_default(),
                    pods: sum.measured,
                    ..Usage::default()
                };
                (key.clone(), Arc::new(usage))
            })
            .collect();
        UsageSnapshot {
            revision: self.revision,
            pods_state: self.pods.state,
            nodes_state: self.nodes.state,
            at: self.pods.at.max(self.nodes.at),
            since: self.since,
            every: self.every,
            pods,
            nodes,
            workloads,
        }
    }

    fn pod_usage(&self, key: &ObjectKey, pod: Option<&Pod>) -> Usage {
        let measured = self.measured.get(key);
        let asked: BTreeMap<&str, Meters> = pod
            .into_iter()
            .flat_map(Pod::all_containers)
            .map(|container| (container.name.as_str(), container.resources.meters()))
            .collect();
        Usage {
            meters: pod
                .map(Pod::meters)
                .unwrap_or_default()
                .with_used(measured.map(MeasuredPod::used)),
            points: self.pod_points.get(key).cloned().unwrap_or_default(),
            containers: measured
                .into_iter()
                .flat_map(|pod| &pod.containers)
                .map(|(name, used)| ContainerUsage {
                    name: Arc::from(name.as_str()),
                    meters: asked
                        .get(name.as_str())
                        .copied()
                        .unwrap_or_default()
                        .with_used(Some(*used)),
                })
                .collect(),
            pods: 0,
        }
    }
}

/// Whether the last point is still in the hour before `at`.
fn is_recent(points: &Points, at: UnixMillis) -> bool {
    points.last().is_some_and(|last| at - last.at < HISTORY_MS)
}

/// Adds a point, and drops those out of the hour.
fn push(points: &mut Points, at: UnixMillis, used: Amount) {
    let oldest = at - HISTORY_MS;
    *points = points
        .iter()
        .filter(|point| point.at >= oldest && point.at < at)
        .copied()
        .chain(std::iter::once(UsagePoint { at, used }))
        .collect();
}

/// The workloads a Pod counts for: its controller, and the Deployment behind a ReplicaSet.
/// The Deployment is told by the name of the ReplicaSet, which ends with the hash the Pod
/// has in a label: no request, and never a guess.
pub(crate) fn workloads_of(pod: &Pod) -> Vec<WorkloadKey> {
    let (Some(owner), Some(namespace)) = (pod.meta.direct_owner(), &pod.meta.namespace) else {
        return Vec::new();
    };
    let key = |kind: &str, name: &str| WorkloadKey {
        namespace: Arc::from(namespace.as_str()),
        kind: Arc::from(kind),
        name: Arc::from(name),
    };
    let mut found = vec![key(owner.kind.as_str(), owner.name.as_str())];
    if owner.kind.as_str() == "ReplicaSet"
        && let Some(hash) = pod.meta.labels.get(TEMPLATE_HASH)
        && let Some(deployment) = owner
            .name
            .as_str()
            .strip_suffix(hash.as_str())
            .and_then(|name| name.strip_suffix('-'))
            .filter(|name| !name.is_empty())
    {
        found.push(key("Deployment", deployment));
    }
    found
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use kd_api::Code;
    use kd_api::usage::Meter;

    use super::super::read::MeasuredNode;
    use super::*;
    use crate::model::Sym;
    use crate::model::meta::{OwnerRef, Pairs};
    use crate::model::pod::{ContainerResources, ContainerSpec, PodRequests};

    const EVERY: Duration = Duration::from_secs(30);
    const TURN: UnixMillis = 30_000;

    fn used(cpu_milli: u32) -> Amount {
        Amount {
            cpu_milli,
            memory_mib: cpu_milli * 2,
        }
    }

    /// A Pod of the Deployment `api` (100m asked for), with a CPU limit when `limit` says so.
    fn pod(name: &str, limit: Option<u32>) -> (ObjectKey, Pod) {
        let mut pod = Pod {
            containers: vec![ContainerSpec {
                name: Sym::new("app"),
                resources: ContainerResources {
                    cpu_request: Some(100),
                    cpu_limit: limit,
                    ..ContainerResources::default()
                },
                ..ContainerSpec::default()
            }],
            // What the decoder adds up.
            requests: Some(PodRequests {
                cpu_milli: 100,
                memory_mib: 0,
            }),
            ..Pod::default()
        };
        pod.meta.name = Sym::new(name);
        pod.meta.namespace = Some(Sym::new("shop"));
        pod.meta.labels = Pairs(vec![(Sym::new(TEMPLATE_HASH), Sym::new("7d9f"))]);
        pod.meta.owner_references = vec![OwnerRef {
            kind: Sym::new("ReplicaSet"),
            name: Sym::new("api-7d9f"),
            uid: Default::default(),
            controller: true,
        }];
        (ObjectKey::namespaced(Kind::Pod, "shop", name), pod)
    }

    fn state(pods: impl IntoIterator<Item = (ObjectKey, Pod)>) -> State {
        State {
            pods: pods.into_iter().collect(),
            ..State::default()
        }
    }

    fn reading(at: UnixMillis, pods: UsageRead<MeasuredPod>) -> UsageReading {
        UsageReading {
            at,
            every: EVERY,
            nodes: UsageRead::Forbidden,
            pods,
        }
    }

    fn measured(pods: &[(&str, u32)]) -> UsageRead<MeasuredPod> {
        UsageRead::Read(
            pods.iter()
                .map(|(name, cpu)| MeasuredPod {
                    namespace: "shop".to_string(),
                    name: (*name).to_string(),
                    containers: vec![("app".to_string(), used(*cpu))],
                })
                .collect(),
        )
    }

    fn snapshot(tracker: &UsageTracker, state: &State) -> UsageSnapshot {
        tracker.snapshot(state, std::iter::empty())
    }

    #[test]
    fn a_deployment_adds_up_the_pods_that_were_measured() {
        let state = state([
            pod("api-7d9f-a", Some(500)),
            pod("api-7d9f-b", Some(500)),
            pod("api-7d9f-c", Some(500)),
        ]);
        let mut tracker = UsageTracker::default();
        let pods = measured(&[("api-7d9f-a", 40), ("api-7d9f-b", 60)]);
        tracker.read(&reading(TURN, pods), &state);
        let snapshot = snapshot(&tracker, &state);
        let api = snapshot
            .workload("shop", "Deployment", "api")
            .expect("told by the hash of its ReplicaSet");
        assert_eq!(api.pods, 2);
        assert_eq!(
            api.meters.cpu,
            Meter {
                used: Some(100),
                request: Some(300),
                limit: Some(1_500),
            }
        );
        assert_eq!(
            api.points[..],
            [UsagePoint {
                at: TURN,
                used: used(100)
            }]
        );
        assert!(
            snapshot
                .workload("shop", "ReplicaSet", "api-7d9f")
                .is_some()
        );
        assert_eq!(snapshot.nodes_state, UsageState::Forbidden);
    }

    #[test]
    fn one_pod_without_a_limit_leaves_its_workload_without_one() {
        let state = state([pod("api-7d9f-a", Some(500)), pod("api-7d9f-b", None)]);
        let mut tracker = UsageTracker::default();
        tracker.read(&reading(TURN, measured(&[("api-7d9f-a", 40)])), &state);
        let snapshot = snapshot(&tracker, &state);
        let api = snapshot.workload("shop", "Deployment", "api").expect("api");
        assert_eq!(api.meters.cpu.limit, None);
    }

    #[test]
    fn a_failure_keeps_the_numbers_a_while_and_never_writes_a_zero() {
        let state = state([pod("api-7d9f-a", Some(500))]);
        let key = ObjectKey::namespaced(Kind::Pod, "shop", "api-7d9f-a");
        let mut tracker = UsageTracker::default();
        tracker.read(&reading(TURN, measured(&[("api-7d9f-a", 40)])), &state);
        let failed = || UsageRead::Failed(Code::WatchUnreachable);
        tracker.read(&reading(2 * TURN, failed()), &state);
        assert_eq!(tracker.used(&key), Some(used(40)));
        tracker.read(&reading(9 * TURN, failed()), &state);
        assert_eq!(tracker.used(&key), None, "too old");
        let snapshot = snapshot(&tracker, &state);
        assert_eq!(
            snapshot.pods_state,
            UsageState::Failed(Code::WatchUnreachable)
        );
        tracker.read(
            &reading(10 * TURN, UsageRead::Failed(Code::ReadFailed)),
            &state,
        );
        assert_eq!(
            self::snapshot(&tracker, &state).pods_state,
            UsageState::Failed(Code::WatchError),
            "asked again by itself"
        );
        assert_eq!(snapshot.pods[&key].points.len(), 1, "no point was made up");
    }

    #[test]
    fn a_node_missing_from_a_reading_keeps_its_curve() {
        let state = State::default();
        let mut tracker = UsageTracker::default();
        let mut read = |at: UnixMillis, names: &[&str]| {
            let nodes = names
                .iter()
                .map(|name| MeasuredNode {
                    name: (*name).to_string(),
                    used: used(500),
                })
                .collect();
            let reading = UsageReading {
                nodes: UsageRead::Read(nodes),
                ..reading(at, measured(&[]))
            };
            tracker.read(&reading, &state);
            snapshot(&tracker, &state).nodes
        };
        read(TURN, &["node-a", "node-b"]);
        let without = read(2 * TURN, &["node-b"]);
        assert_eq!(without["node-a"].meters.cpu.used, None, "not measured now");
        let back = read(3 * TURN, &["node-a", "node-b"]);
        let times: Vec<UnixMillis> = back["node-a"].points.iter().map(|point| point.at).collect();
        assert_eq!(times, [TURN, 3 * TURN], "a hole, not a new curve");
        // Gone for good: its last point is out of the hour.
        let gone = read(3 * TURN + HISTORY_MS, &["node-b"]);
        assert!(!gone.contains_key("node-a"));
    }

    #[test]
    fn the_curves_hold_an_hour_and_a_pod_that_is_gone_loses_its_own() {
        let all = state([pod("api-7d9f-a", None), pod("api-7d9f-b", None)]);
        let mut tracker = UsageTracker::default();
        for turn in 1..=150 {
            let pods = measured(&[("api-7d9f-a", 40), ("api-7d9f-b", 60)]);
            tracker.read(&reading(turn * TURN, pods), &all);
        }
        let key = |name| ObjectKey::namespaced(Kind::Pod, "shop", name);
        let points = &snapshot(&tracker, &all).pods[&key("api-7d9f-a")].points;
        assert_eq!(points.len(), 121, "both ends of the hour");
        assert_eq!(points.last().map(|point| point.at), Some(150 * TURN));

        let left = state([pod("api-7d9f-a", None)]);
        let pods = measured(&[("api-7d9f-a", 40)]);
        tracker.read(&reading(151 * TURN, pods), &left);
        let after = snapshot(&tracker, &left);
        assert!(!after.pods.contains_key(&key("api-7d9f-b")));
        let api = after.workload("shop", "Deployment", "api").expect("api");
        assert_eq!(api.points[0].used, used(100), "its past is not rewritten");
        assert_eq!(api.meters.cpu.used, Some(40));
    }
}
