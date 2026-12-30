//! Unit tests of the recorder and of its page: one line per thing that happened, the times
//! nobody watched, and nothing of a message.

use kd_api::changes::{
    Change, ChangeFocus, ChangeLine, ChangeList, ChangeQuery, ChangeRange, ChangeWhat, GapReason,
};
use kd_api::{Kind, ObjectKey, UnixMillis};
use serde_json::{Value, json};

use super::applications::{
    ApplicationHistory, ApplicationOperation, ApplicationReading, ApplicationSync,
};
use super::*;
use crate::issues::resource_key;
use crate::model::{Pod, State};

const SECOND: i64 = 1_000;
const MINUTE: i64 = 60 * SECOND;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;
/// 2025-12-25 13:00 UTC.
const NOON: UnixMillis = 1_766_667_600_000;

fn deployment(name: &str) -> ObjectKey {
    resource_key("apps", "deployments", Some("checkout"), name)
}

fn application(name: &str) -> ObjectKey {
    resource_key("argoproj.io", "applications", Some("argocd"), name)
}

/// A cluster as the engine sees it: its state, and the recorder told of each object.
struct Cluster {
    state: State,
    recorder: ChangeRecorder,
    now: UnixMillis,
}

/// What a Pod does.
#[derive(Clone, Copy)]
enum Does {
    Starts,
    Ready,
    Crashes,
    Waits(&'static str),
    Unschedulable,
    Completes,
}

/// A Pod `name` of the workload `owner` (kind, name) with the template `hash`.
fn pod(
    owner: (&str, &str),
    name: &str,
    hash: &str,
    image: &str,
    does: Does,
    times: [i64; 2],
) -> Pod {
    let [created, since] = times;
    let (reference, label) = match owner.0 {
        "Deployment" => (
            ("ReplicaSet", format!("{}-{hash}", owner.1)),
            "pod-template-hash",
        ),
        kind => ((kind, owner.1.to_string()), "controller-revision-hash"),
    };
    let ready = |status: &str| {
        json!([{
            "condition_type": "Ready", "status": status, "last_transition_at": since,
        }])
    };
    let waiting = |reason: &str| {
        json!([{
            "name": "app",
            "state": {"waiting": {"reason": reason, "message": "password=KDCANARY is refused"}},
        }])
    };
    let (phase, conditions, statuses): (&str, Value, Value) = match does {
        Does::Starts => ("Pending", ready("False"), json!([])),
        Does::Ready => ("Running", ready("True"), json!([])),
        Does::Crashes => ("Running", ready("False"), waiting("CrashLoopBackOff")),
        Does::Waits(reason) => ("Pending", ready("False"), waiting(reason)),
        Does::Unschedulable => (
            "Pending",
            json!([{
                "condition_type": "PodScheduled", "status": "False",
                "reason": "Unschedulable", "last_transition_at": since,
            }]),
            json!([]),
        ),
        Does::Completes => ("Succeeded", ready("False"), json!([])),
    };
    serde_json::from_value(json!({
        "meta": {
            "name": name, "namespace": "checkout", "created_at": created,
            "labels": {label: hash},
            "owner_references": [{"kind": reference.0, "name": reference.1, "controller": true}],
        },
        "phase": phase,
        "containers": [
            {"name": "proxy", "image": "envoy:1.30"},
            {"name": "app", "image": image},
        ],
        "conditions": conditions,
        "container_statuses": statuses,
    }))
    .expect("a Pod")
}

impl Cluster {
    /// An app opened at `NOON` on a cluster it never saw.
    fn new() -> Self {
        Cluster::reopened(LoadedChanges::default(), NOON)
    }

    fn reopened(loaded: LoadedChanges, now: UnixMillis) -> Self {
        Cluster {
            state: State::new(),
            recorder: ChangeRecorder::new(loaded, now),
            now,
        }
    }

    fn give(&mut self, pod: Pod, seen: Seen) {
        let key = pod.meta.key(Kind::Pod);
        let is_new = !self.state.pods.contains_key(&key);
        self.recorder
            .note_pod(&self.state, &key, &pod, is_new, seen, self.now);
        self.state.upsert_pod(pod);
    }

    /// The watch tells of a Pod of the Deployment `api`, created now when it is new.
    fn api(&mut self, name: &str, version: u32, does: Does) {
        let key = ObjectKey::namespaced(Kind::Pod, "checkout", name);
        let created = self
            .state
            .pods
            .get(&key)
            .map_or(self.now, |pod| pod.meta.created_at);
        let pod = pod(
            ("Deployment", "api"),
            name,
            &format!("hash{version}"),
            &format!("registry/api:{version}"),
            does,
            [created, self.now],
        );
        self.give(pod, Seen::Live);
    }

    fn delete(&mut self, name: &str) {
        let key = ObjectKey::namespaced(Kind::Pod, "checkout", name);
        self.state.remove(&key);
    }

    /// Time goes on, the cluster is watched.
    fn wait(&mut self, time: i64) {
        let end = self.now + time;
        while self.now < end {
            self.now = (self.now + 5 * SECOND).min(end);
            self.recorder.tick(&self.state, true, true, self.now);
        }
    }

    /// What the app holds when it is closed now.
    fn close(mut self) -> LoadedChanges {
        let writes = self.recorder.take_writes(true);
        LoadedChanges {
            records: self.recorder.records().cloned().collect(),
            spans: self.recorder.watched().spans().to_vec(),
            baselines: writes.baselines,
            external_secrets_only_before: None,
        }
    }

    fn page(&self) -> ChangeList {
        build(&self.recorder, &ChangeQuery::default(), self.now)
    }

    fn changes(&self) -> Vec<Change> {
        self.page().changes().cloned().collect()
    }

    fn whats(&self) -> Vec<ChangeWhat> {
        self.changes()
            .into_iter()
            .map(|change| change.what)
            .collect()
    }

    /// A reading of the Deployments, now.
    fn read_deployments(&mut self, rows: &[(&str, u32)]) {
        let rows: Vec<DeploymentReading> = rows
            .iter()
            .map(|(name, revision)| DeploymentReading {
                key: deployment(name),
                revision: Some(*revision),
            })
            .collect();
        self.recorder
            .note_deployments(&rows, true, &self.state, self.now);
    }

    fn read_applications(&mut self, rows: &[(&str, &str, &str)]) {
        let rows: Vec<ApplicationReading> = rows
            .iter()
            .map(|(name, sync, revision)| ApplicationReading {
                key: application(name),
                sync: Some((*sync).to_string()),
                revision: Some((*revision).to_string()),
            })
            .collect();
        self.recorder.note_applications(&rows, true, self.now);
    }
}

fn version(number: Option<u32>, image: &str, before: &str) -> ChangeWhat {
    ChangeWhat::Version {
        number,
        image: Some(image.to_string()),
        before: Some(before.to_string()),
    }
}

/// `api` runs version 1 with three Pods, watched for ten minutes.
fn running() -> Cluster {
    let mut cluster = Cluster::new();
    for name in ["api-a", "api-b", "api-c"] {
        cluster.api(name, 1, Does::Ready);
    }
    cluster.wait(10 * MINUTE);
    cluster
}

// ---------------------------------------------------------------- versions

#[test]
fn what_runs_when_the_app_opens_is_not_a_new_version() {
    let cluster = running();
    assert_eq!(cluster.whats(), []);
}

#[test]
fn a_rollout_is_one_line_with_the_image_and_the_number() {
    let mut cluster = running();
    cluster.read_deployments(&[("api", 11)]);
    let started = cluster.now;
    for (new, old) in [("api-d", "api-a"), ("api-e", "api-b"), ("api-f", "api-c")] {
        cluster.api(new, 2, Does::Starts);
        cluster.wait(20 * SECOND);
        cluster.api(new, 2, Does::Ready);
        cluster.delete(old);
        cluster.wait(20 * SECOND);
    }
    cluster.read_deployments(&[("api", 12)]);
    let changes = cluster.changes();
    assert_eq!(changes.len(), 1, "{changes:#?}");
    assert_eq!(changes[0].at, started);
    assert!(!changes[0].unseen);
    assert_eq!(changes[0].object, deployment("api"));
    assert_eq!(
        changes[0].what,
        version(Some(12), "registry/api:2", "registry/api:1")
    );
}

#[test]
fn two_versions_between_two_readings_get_their_own_numbers() {
    let mut cluster = running();
    cluster.read_deployments(&[("api", 11)]);
    cluster.api("api-d", 2, Does::Ready);
    cluster.wait(30 * SECOND);
    cluster.api("api-e", 3, Does::Ready);
    cluster.wait(30 * SECOND);
    cluster.read_deployments(&[("api", 13)]);
    assert_eq!(
        cluster.whats(),
        [
            version(Some(13), "registry/api:3", "registry/api:2"),
            version(Some(12), "registry/api:2", "registry/api:1"),
        ]
    );
}

#[test]
fn going_back_to_the_version_before_is_a_line_too() {
    let mut cluster = running();
    cluster.read_deployments(&[("api", 11)]);
    cluster.api("api-d", 2, Does::Crashes);
    cluster.wait(MINUTE);
    // A Pod of version 1 is created again while the rollout is stuck: not a return.
    cluster.api("api-g", 1, Does::Ready);
    cluster.wait(MINUTE);
    assert_eq!(cluster.changes().len(), 2, "the version and its failure");

    cluster.api("api-h", 1, Does::Ready);
    let back = cluster.now;
    cluster.delete("api-d");
    cluster.wait(3 * MINUTE);
    cluster.read_deployments(&[("api", 13)]);
    let changes = cluster.changes();
    let first = &changes[0];
    assert_eq!(
        first.what,
        version(Some(13), "registry/api:1", "registry/api:2")
    );
    assert!(back - first.at <= MINUTE, "dated by its first Pod");
    assert_eq!(changes.len(), 3);
}

#[test]
fn a_version_no_pod_tells_comes_from_the_readings_and_waits_for_its_pods() {
    let mut cluster = running();
    cluster.read_deployments(&[("api", 11)]);
    for name in ["api-a", "api-b", "api-c"] {
        cluster.delete(name);
    }
    cluster.wait(2 * MINUTE);
    cluster.read_deployments(&[("api", 12)]);
    assert_eq!(cluster.whats(), [], "its Pods may come in a moment");
    cluster.wait(2 * MINUTE);
    cluster.read_deployments(&[("api", 12)]);
    let changes = cluster.changes();
    assert_eq!(changes.len(), 1);
    assert!(!changes[0].exact);

    // Scaled up an hour later: still one line, now with its images.
    cluster.wait(HOUR);
    cluster.api("api-z", 2, Does::Ready);
    cluster.wait(2 * MINUTE);
    cluster.read_deployments(&[("api", 12)]);
    assert_eq!(
        cluster.whats(),
        [version(Some(12), "registry/api:2", "registry/api:1")]
    );
}

#[test]
fn stateful_sets_and_daemon_sets_have_versions_without_a_number() {
    let mut cluster = Cluster::new();
    let of = |name: &str, hash: &str, image: &str, at| {
        let times = [at, at];
        pod(
            ("StatefulSet", "redis"),
            name,
            hash,
            image,
            Does::Ready,
            times,
        )
    };
    cluster.give(
        of("redis-0", "redis-1", "redis:7.2", NOON - DAY),
        Seen::Found,
    );
    cluster.wait(5 * MINUTE);
    cluster.delete("redis-0");
    cluster.give(
        of("redis-0", "redis-2", "redis:7.4", cluster.now),
        Seen::Live,
    );
    let changes = cluster.changes();
    assert_eq!(changes[0].kind, "StatefulSet");
    assert_eq!(changes[0].what, version(None, "redis:7.4", "redis:7.2"));
}

// ---------------------------------------------------------------- failures

#[test]
fn the_pods_of_one_workload_that_fail_are_one_line() {
    let mut cluster = running();
    let started = cluster.now;
    cluster.api("api-a", 1, Does::Waits("ErrImagePull"));
    cluster.wait(10 * SECOND);
    cluster.api("api-b", 1, Does::Waits("ImagePullBackOff"));
    cluster.api("api-c", 1, Does::Crashes);
    cluster.wait(6 * MINUTE);
    let changes = cluster.changes();
    assert_eq!(changes.len(), 1, "{changes:#?}");
    assert_eq!(changes[0].at, started);
    let ChangeWhat::Failing {
        pods,
        reasons,
        lasted,
    } = &changes[0].what
    else {
        panic!("{:?}", changes[0]);
    };
    assert_eq!((*pods, *lasted), (3, None));
    assert_eq!(reasons, &["ImagePullBackOff", "CrashLoopBackOff"]);
}

#[test]
fn a_crash_loop_is_one_line_and_its_end_another() {
    let mut cluster = running();
    let started = cluster.now;
    for _ in 0..4 {
        cluster.api("api-a", 1, Does::Crashes);
        cluster.wait(MINUTE);
        // It runs for a moment.
        cluster.api("api-a", 1, Does::Ready);
        cluster.wait(MINUTE);
    }
    let ended = cluster.now - MINUTE;
    cluster.wait(2 * MINUTE);
    let changes = cluster.changes();
    assert_eq!(changes.len(), 2, "{changes:#?}");
    let ChangeWhat::Recovered { after } = changes[0].what else {
        panic!("{:?}", changes[0]);
    };
    assert_eq!(after, changes[0].at - started);
    assert!((changes[0].at - ended).abs() <= 5 * SECOND);
    assert!(matches!(
        changes[1].what,
        ChangeWhat::Failing { lasted: None, .. }
    ));
}

#[test]
fn a_short_failure_is_one_line_that_says_how_long() {
    let mut cluster = running();
    cluster.api("api-a", 1, Does::Crashes);
    cluster.wait(MINUTE);
    cluster.api("api-a", 1, Does::Ready);
    cluster.wait(5 * MINUTE);
    let whats = cluster.whats();
    assert_eq!(whats.len(), 1);
    let ChangeWhat::Failing {
        lasted: Some(lasted),
        ..
    } = whats[0]
    else {
        panic!("{whats:?}");
    };
    assert!((lasted - MINUTE).abs() <= 5 * SECOND);
}

#[test]
fn a_failure_whose_pods_are_gone_is_over_and_nothing_recovered() {
    let mut cluster = Cluster::new();
    cluster.wait(MINUTE);
    cluster.api("api-a", 1, Does::Crashes);
    cluster.wait(10 * MINUTE);
    cluster.delete("api-a");
    cluster.wait(5 * MINUTE);
    let whats = cluster.whats();
    assert_eq!(whats.len(), 1, "{whats:#?}");
    assert!(matches!(
        whats[0],
        ChangeWhat::Failing {
            lasted: Some(_),
            ..
        }
    ));
}

#[test]
fn a_job_that_works_at_the_second_try_is_over() {
    let mut cluster = Cluster::new();
    cluster.wait(MINUTE);
    let of = |name: &str, does, at| pod(("Job", "migrate"), name, "", "x:1", does, [at, at]);
    cluster.give(
        of(
            "migrate-a",
            Does::Waits("CreateContainerError"),
            cluster.now,
        ),
        Seen::Live,
    );
    cluster.wait(MINUTE);
    cluster.give(of("migrate-b", Does::Completes, cluster.now), Seen::Live);
    cluster.wait(5 * MINUTE);
    let whats = cluster.whats();
    assert!(
        matches!(
            whats[..],
            [ChangeWhat::Failing {
                lasted: Some(_),
                ..
            }]
        ),
        "{whats:#?}"
    );
}

#[test]
fn pods_that_wait_for_a_node_are_a_line_after_five_minutes() {
    let mut cluster = running();
    cluster.api("api-d", 1, Does::Unschedulable);
    cluster.wait(4 * MINUTE);
    assert_eq!(cluster.whats(), [], "the autoscaler adds a Node");
    cluster.wait(2 * MINUTE);
    assert_eq!(cluster.whats().len(), 1);
}

#[test]
fn nothing_of_a_message_is_kept() {
    let mut cluster = running();
    cluster.api("api-a", 1, Does::Waits("CreateContainerConfigError"));
    cluster.api("api-b", 1, Does::Waits("CreateContainerError"));
    cluster.wait(MINUTE);
    let writes = cluster.recorder.take_writes(true);
    let text = serde_json::to_string(&writes.records).expect("json");
    assert!(text.contains("CreateContainerConfigError"));
    assert!(
        !text.contains("KDCANARY") && !text.contains("refused"),
        "{text}"
    );
    assert_eq!(safe_code("couldn't find key"), None);
    assert_eq!(safe_image("https://user:KDCANARY@registry/api"), None);
    assert_eq!(
        safe_image("r.io:5000/a/api:2@sha256:00ff").as_deref(),
        Some("r.io:5000/a/api:2@sha256:00ff")
    );
}

// ---------------------------------------------------------------- the past

#[test]
fn a_time_the_app_was_closed_is_said_and_what_happened_then_is_dated() {
    let mut cluster = running();
    cluster.wait(MINUTE);
    let closed = cluster.now;
    let pods: Vec<Pod> = cluster.state.pods.values().cloned().collect();
    let loaded = cluster.close();

    // Two hours later: a new version went out, and it fails for an hour.
    let mut cluster = Cluster::reopened(loaded, closed + 2 * HOUR);
    for old in pods {
        let key = old.meta.key(Kind::Pod);
        cluster.recorder.restore_pod(&key, &old, cluster.now);
    }
    cluster.now += 3 * SECOND;
    let rolled = closed + HOUR;
    for (name, late) in [("api-d", 40 * SECOND), ("api-e", 0)] {
        let failing = pod(
            ("Deployment", "api"),
            name,
            "hash2",
            "registry/api:2",
            Does::Crashes,
            [rolled + late, rolled + late],
        );
        cluster.give(failing, Seen::Found);
    }
    cluster.wait(MINUTE);
    let page = cluster.page();
    let mut told = Vec::new();
    for line in &page.lines {
        match line {
            ChangeLine::Change(change) => {
                assert!(change.exact && change.unseen, "{change:?}");
                told.push(change.at);
            }
            ChangeLine::Gap(gap) => {
                assert_eq!(gap.reason, GapReason::Closed);
                assert_eq!(gap.from, closed);
                assert_eq!(gap.to, Some(closed + 2 * HOUR + 8 * SECOND));
                told.push(0);
            }
        }
    }
    // The gap first: it ends after what happened in it. The Pods came in the order of
    // their names, and the first one created dates the two lines.
    assert_eq!(told, [0, rolled, rolled], "{page:#?}");
    assert!(!page.is_fully_watched());
}

#[test]
fn a_failure_that_ended_while_the_app_was_closed_ends_when_the_pods_say() {
    let mut cluster = running();
    cluster.api("api-a", 1, Does::Crashes);
    cluster.wait(10 * MINUTE);
    let closed = cluster.now;
    let loaded = cluster.close();

    let mut cluster = Cluster::reopened(loaded, closed + HOUR);
    let ready_at = closed + 20 * MINUTE;
    for name in ["api-a", "api-b"] {
        let healthy = pod(
            ("Deployment", "api"),
            name,
            "hash1",
            "registry/api:1",
            Does::Ready,
            [NOON, ready_at],
        );
        cluster.give(healthy, Seen::Found);
    }
    cluster.wait(3 * MINUTE);
    let changes = cluster.changes();
    assert_eq!(changes.len(), 2, "{changes:#?}");
    assert!(matches!(changes[0].what, ChangeWhat::Recovered { .. }));
    assert_eq!(changes[0].at, ready_at);
    assert!(changes[0].unseen);
}

#[test]
fn a_quiet_page_is_calm_only_when_all_of_it_was_watched() {
    let mut cluster = running();
    assert_eq!(cluster.page().followed_since, Some(NOON + 5 * SECOND));
    assert!(!cluster.page().is_fully_watched());
    cluster.wait(DAY);
    assert_eq!(cluster.page().followed_since, None);
    assert!(cluster.page().is_fully_watched());

    // The connection is lost: the last minutes are not known.
    cluster.now += 10 * MINUTE;
    cluster
        .recorder
        .tick(&cluster.state, false, true, cluster.now);
    let page = cluster.page();
    assert!(!page.is_fully_watched());
    let gap = page.gaps().next().expect("a gap");
    assert_eq!((gap.to, gap.reason), (None, GapReason::Offline));
}

// ---------------------------------------------------------------- the others

fn readiness(ready: bool, since: UnixMillis) -> Readiness<'static> {
    Readiness {
        ready,
        since: Some(since),
        reason: (!ready).then_some("SecretSyncedError"),
    }
}

#[test]
fn an_external_secret_that_fails_and_comes_back_is_two_lines() {
    let mut cluster = running();
    let key = ObjectKey::namespaced(Kind::ExternalSecret, "checkout", "db");
    let failed = cluster.now;
    let note = |cluster: &mut Cluster, before, after, seen| {
        cluster
            .recorder
            .note_readiness(&key, NOON - DAY, before, after, seen, cluster.now);
    };
    note(
        &mut cluster,
        Some(true),
        readiness(false, failed),
        Seen::Live,
    );
    cluster.wait(20 * MINUTE);
    // It fails again at once after one good try: the same failure.
    let good = cluster.now;
    note(&mut cluster, Some(false), readiness(true, good), Seen::Live);
    cluster.wait(30 * SECOND);
    let again = cluster.now;
    note(
        &mut cluster,
        Some(true),
        readiness(false, again),
        Seen::Live,
    );
    assert_eq!(
        cluster.whats(),
        [ChangeWhat::NotReady {
            reason: Some("SecretSyncedError".to_string()),
            lasted: None,
        }]
    );
    cluster.wait(MINUTE);
    let back = cluster.now;
    note(&mut cluster, Some(false), readiness(true, back), Seen::Live);
    assert_eq!(
        cluster.whats()[0],
        ChangeWhat::Ready {
            after: back - failed
        }
    );
    assert_eq!(cluster.whats().len(), 2);
}

#[test]
fn an_external_secret_that_never_worked_did_not_change() {
    let mut cluster = running();
    let note = |cluster: &mut Cluster, name: &str, created, since, seen| {
        let key = ObjectKey::namespaced(Kind::ExternalSecret, "checkout", name);
        let after = readiness(false, since);
        cluster
            .recorder
            .note_readiness(&key, created, None, after, seen, cluster.now);
    };
    let now = cluster.now;
    note(&mut cluster, "new", now, now, Seen::Live);
    note(
        &mut cluster,
        "never",
        now - DAY,
        now - DAY + SECOND,
        Seen::Found,
    );
    assert_eq!(cluster.whats(), []);
    note(&mut cluster, "worked", now - DAY, now - HOUR, Seen::Found);
    assert_eq!(cluster.changes()[0].at, now - HOUR);
}

#[test]
fn the_writes_of_a_secret_are_one_line_and_helm_is_left_out() {
    let mut cluster = running();
    let secret = |name: &str| ObjectKey::namespaced(Kind::Secret, "checkout", name);
    let write = |cluster: &mut Cluster, name: &str, version: &str| {
        cluster
            .recorder
            .note_secret(&secret(name), version, Seen::Live, cluster.now);
    };
    write(&mut cluster, "db", "1");
    write(&mut cluster, "db", "1");
    assert_eq!(
        cluster.whats(),
        [],
        "the first sight, then a list read again"
    );
    write(&mut cluster, "db", "2");
    cluster.wait(MINUTE);
    write(&mut cluster, "db", "3");
    write(&mut cluster, "sh.helm.release.v1.api.v1", "1");
    write(&mut cluster, "sh.helm.release.v1.api.v1", "2");
    assert_eq!(cluster.whats(), [ChangeWhat::Written { times: 2 }]);
}

#[test]
fn objects_deleted_together_are_one_line() {
    let mut cluster = running();
    for name in ["a", "b", "c"] {
        let key = ObjectKey::namespaced(Kind::ConfigMap, "checkout", name);
        cluster.recorder.note_deleted(&key, Seen::Live, cluster.now);
        cluster.wait(10 * SECOND);
    }
    let changes = cluster.changes();
    assert_eq!(changes.len(), 1);
    assert_eq!(
        changes[0].what,
        ChangeWhat::Deleted {
            count: 3,
            names: ["a", "b", "c"].map(str::to_string).to_vec(),
        }
    );
    assert!(!changes[0].opens());
}

#[test]
fn a_deployment_is_deleted_once_two_whole_readings_miss_it() {
    let mut cluster = running();
    cluster.read_deployments(&[("api", 1), ("web", 1)]);
    cluster.wait(2 * MINUTE);
    let missed = cluster.now;
    cluster.read_deployments(&[("api", 1)]);
    assert_eq!(cluster.whats(), []);
    cluster.wait(2 * MINUTE);
    // A reading that was cut says nothing of those it lacks.
    cluster
        .recorder
        .note_deployments(&[], false, &cluster.state, cluster.now);
    assert_eq!(cluster.whats(), []);
    cluster.read_deployments(&[("api", 1)]);
    let changes = cluster.changes();
    assert_eq!(changes.len(), 1);
    assert_eq!(
        (changes[0].at, changes[0].object.name.as_str()),
        (missed, "web")
    );
}

#[test]
fn an_application_is_read_when_it_moved_and_its_syncs_are_dated_by_argo_cd() {
    let mut cluster = running();
    let sync = |at, revision: &str, automated| ApplicationSync {
        at,
        revision: Some(revision.to_string()),
        automated: Some(automated),
    };
    let first = cluster.now;
    cluster.read_applications(&[("checkout", "Synced", "aaa"), ("other", "Synced", "ccc")]);
    assert!(cluster.recorder.wanted_applications().is_empty());
    cluster.wait(3 * MINUTE);
    cluster.read_applications(&[("checkout", "Synced", "bbb"), ("other", "Synced", "ccc")]);
    let key = application("checkout");
    assert_eq!(
        cluster.recorder.wanted_applications(),
        std::slice::from_ref(&key)
    );
    let synced = first + MINUTE;
    let mut history = ApplicationHistory {
        destination: Some("checkout".to_string()),
        syncs: vec![sync(first - DAY, "aaa", false), sync(synced, "bbb", true)],
        operation: ApplicationOperation::Running,
    };
    cluster.recorder.note_application(&key, Some(&history));
    assert_eq!(
        cluster.recorder.wanted_applications().len(),
        1,
        "still runs"
    );
    history.operation = ApplicationOperation::Failed(sync(synced + MINUTE, "bbb", true));
    cluster.recorder.note_application(&key, Some(&history));
    cluster.recorder.note_application(&key, Some(&history));
    assert!(cluster.recorder.wanted_applications().is_empty());

    let changes = cluster.changes();
    assert_eq!(changes.len(), 2, "each once: {changes:#?}");
    assert_eq!(changes[1].at, synced);
    assert_eq!(
        changes[1].what,
        ChangeWhat::Synced {
            revision: Some("bbb".to_string()),
            automated: Some(true),
        }
    );
    // Found in the namespace it deploys to.
    let query = ChangeQuery {
        namespaces: vec!["checkout".to_string()],
        ..ChangeQuery::default()
    };
    assert_eq!(
        build(&cluster.recorder, &query, cluster.now)
            .changes()
            .count(),
        2
    );
}

#[test]
fn an_application_that_cannot_be_read_is_left_alone() {
    let mut cluster = running();
    cluster.read_applications(&[("checkout", "Synced", "aaa")]);
    cluster.read_applications(&[("checkout", "OutOfSync", "aaa")]);
    for _ in 0..3 {
        assert_eq!(cluster.recorder.wanted_applications().len(), 1);
        cluster
            .recorder
            .note_application(&application("checkout"), None);
    }
    assert!(cluster.recorder.wanted_applications().is_empty());
}

/// The sync of the first ones never ends: the last one has its turn at the next reading.
#[test]
fn applications_that_sync_without_end_do_not_hide_the_others() {
    let mut cluster = running();
    let names: Vec<String> = (0..11).map(|index| format!("shop-{index:02}")).collect();
    for revision in ["aaa", "bbb"] {
        let rows: Vec<(&str, &str, &str)> = names
            .iter()
            .map(|name| (name.as_str(), "Synced", revision))
            .collect();
        cluster.read_applications(&rows);
    }
    let syncing = ApplicationHistory {
        destination: None,
        syncs: Vec::new(),
        operation: ApplicationOperation::Running,
    };
    let mut read = std::collections::BTreeSet::new();
    for _ in 0..2 {
        let asked = cluster.recorder.wanted_applications();
        assert_eq!(asked.len(), 10);
        for key in asked {
            cluster.recorder.note_application(&key, Some(&syncing));
            read.insert(key.name);
        }
    }
    assert_eq!(read.len(), names.len(), "{read:?}");
}

// ---------------------------------------------------------------- the page

#[test]
fn around_a_failure_the_page_shows_the_hour_before() {
    let mut cluster = running();
    cluster.wait(30 * MINUTE);
    cluster.api("api-d", 2, Does::Starts);
    cluster.wait(MINUTE);
    let failed = cluster.now;
    cluster.api("api-d", 2, Does::Crashes);
    cluster.wait(3 * HOUR);
    let query = ChangeQuery {
        range: ChangeRange::Hour,
        // The issue list dates it by the Pod, a little before.
        focus: Some(ChangeFocus {
            object: deployment("api"),
            at: failed - 40 * SECOND,
        }),
        ..ChangeQuery::default()
    };
    let page = build(&cluster.recorder, &query, cluster.now);
    assert_eq!((page.from, page.to), (failed - HOUR, failed + 5 * MINUTE));
    let changes: Vec<&Change> = page.changes().collect();
    assert_eq!(changes.len(), 2);
    assert_eq!(page.current, Some(changes[0].id));
    assert!(matches!(changes[1].what, ChangeWhat::Version { .. }));
}

#[test]
fn a_page_holds_a_thousand_lines_and_says_when_it_was_cut() {
    let mut cluster = running();
    for index in 0..1_005 {
        let key = ObjectKey::namespaced(Kind::ConfigMap, &format!("ns{index}"), "x");
        cluster.recorder.note_deleted(&key, Seen::Live, cluster.now);
    }
    let page = cluster.page();
    assert!(page.cut);
    assert_eq!(page.changes().count(), 1_000);
}

#[test]
fn what_is_older_than_a_week_goes_and_a_failure_that_lasts_stays() {
    let mut cluster = running();
    let gone = ObjectKey::namespaced(Kind::ConfigMap, "checkout", "old");
    cluster
        .recorder
        .note_deleted(&gone, Seen::Live, cluster.now);
    cluster.api("api-a", 1, Does::Crashes);
    cluster.wait(MINUTE);
    cluster.recorder.take_writes(true);
    cluster.now += 8 * DAY;
    cluster
        .recorder
        .tick(&cluster.state, true, true, cluster.now);
    let writes = cluster.recorder.take_writes(true);
    assert_eq!(writes.removed.len(), 1);
    assert_eq!(writes.spans_before, Some(cluster.now - 7 * DAY));
    assert_eq!(cluster.recorder.records().count(), 1);
}

#[test]
fn what_the_store_refused_is_written_again() {
    let mut cluster = running();
    let deleted = |cluster: &mut Cluster, name: &str| {
        let key = ObjectKey::namespaced(Kind::ConfigMap, "checkout", name);
        cluster.recorder.note_deleted(&key, Seen::Live, cluster.now);
    };
    deleted(&mut cluster, "old");
    cluster.recorder.take_writes(true);
    // Eight days later: a record goes, another comes, and a Deployment is new.
    cluster.now += 8 * DAY;
    cluster
        .recorder
        .tick(&cluster.state, true, true, cluster.now);
    deleted(&mut cluster, "new");
    cluster.read_deployments(&[("api", 1), ("web", 1)]);
    let writes = cluster.recorder.take_writes(true);
    assert!(!writes.records.is_empty() && !writes.removed.is_empty());
    assert!(!writes.spans.is_empty() && writes.spans_before.is_some());
    assert!(writes.baselines.is_some());
    cluster.recorder.put_back(&writes);
    assert_eq!(cluster.recorder.take_writes(true), writes);
    assert!(cluster.recorder.take_writes(true).is_empty());
}
