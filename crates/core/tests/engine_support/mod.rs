//! Helpers shared by the `engine_*` integration tests.
//!
//! Use from a test file with `mod common;` and `mod engine_support;`.
//!
//! The recorded fixture `replay/s1-cluster.jsonl` is produced by [`s1_session`] and
//! written with [`kd_core::store::DeltaRecorder`] rather than captured from a cluster:
//! the test `engine_replay::recorded_fixture_is_up_to_date` checks that the file matches
//! the generator, and rewrites it when `KD_WRITE_FIXTURES=1` is set.

#![allow(dead_code)]

use kd_api::{Kind, UnixMillis};
use kd_core::engine::{Engine, EngineConfig, UiHandles};
use kd_core::model::time::parse_rfc3339_millis;
use kd_core::model::{Delta, DeltaOp};
use kd_core::store::{DeltaRecorder, read_deltas};
use serde_json::{Value, json};

use crate::common;

/// Path of the recorded S1 session under `tests/fixtures/`.
pub const S1_FIXTURE: &str = "replay/s1-cluster.jsonl";

/// 2026-11-14T08:00:00Z: the session starts here.
pub const SESSION_START: &str = "2026-11-14T08:00:00Z";

/// Number of Pods in the initial list of the session.
pub const INITIAL_POD_COUNT: usize = 300;

/// The failing Pods of scenario S1 (the three replicas of `payments/api`).
pub const S1_PODS: [&str; 3] = ["api-7d9f8-0", "api-7d9f8-1", "api-7d9f8-2"];

/// The session start in Unix milliseconds.
pub fn session_start() -> UnixMillis {
    parse_rfc3339_millis(SESSION_START).expect("valid start time")
}

/// The time of the last delta of the session.
pub fn session_end() -> UnixMillis {
    s1_session()
        .last()
        .map(|delta| delta.at_ms)
        .expect("non-empty session")
}

/// Reads the recorded S1 session.
pub fn recorded_s1() -> Vec<Delta> {
    read_deltas(&common::fixture_path(S1_FIXTURE)).expect("recorded S1 session")
}

/// The recorded S1 session as JSON Lines, as [`DeltaRecorder`] writes it.
pub fn s1_session_jsonl() -> String {
    let mut recorder = DeltaRecorder::new(Vec::new());
    for delta in s1_session() {
        recorder.record(&delta).expect("recordable delta");
    }
    let bytes = recorder.finish().expect("recorder output");
    String::from_utf8(bytes).expect("UTF-8 JSON Lines")
}

/// A memory-only engine and its UI handles.
pub fn memory_engine(event_capacity: usize) -> (Engine, UiHandles) {
    let config = EngineConfig {
        store_path: None,
        event_capacity,
    };
    Engine::new(config, session_start()).expect("memory engine")
}

/// An RFC 3339 time `seconds` after (or before, when negative) the session start.
pub fn time_at(seconds: i64) -> String {
    let millis = session_start() + seconds * 1_000;
    let timestamp = jiff::Timestamp::from_millisecond(millis).expect("valid time");
    timestamp.strftime("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// A deterministic UID from a number.
pub fn uid(number: u64) -> String {
    format!("00000000-0000-4000-8000-{number:012x}")
}

/// Builds the deltas of the session in `seq` order.
struct SessionBuilder {
    deltas: Vec<Delta>,
    at_ms: UnixMillis,
}

impl SessionBuilder {
    fn new() -> Self {
        SessionBuilder {
            deltas: Vec::new(),
            at_ms: session_start(),
        }
    }

    /// Moves the clock to `seconds` after the session start.
    fn at_second(&mut self, seconds: i64) {
        self.at_ms = session_start() + seconds * 1_000;
    }

    fn push(&mut self, kind: Kind, namespace: Option<&str>, op: DeltaOp, object: Option<Value>) {
        let object = object.map(|value| serde_json::value::to_raw_value(&value).expect("JSON"));
        let seq = u64::try_from(self.deltas.len()).expect("small session") + 1;
        self.deltas.push(Delta {
            seq,
            at_ms: self.at_ms,
            kind,
            namespace: namespace.map(str::to_string),
            op,
            object,
            error: None,
        });
        // Deltas of a burst arrive one millisecond apart.
        self.at_ms += 1;
    }

    /// A complete initial list of one watch.
    fn list(&mut self, kind: Kind, namespace: Option<&str>, objects: Vec<Value>) {
        self.push(kind, namespace, DeltaOp::InitStarted, None);
        for object in objects {
            self.push(kind, namespace, DeltaOp::InitApplied, Some(object));
        }
        self.push(kind, namespace, DeltaOp::InitDone, None);
    }
}

/// The S1 session (scenario S1, used here on a recorded fixture):
/// the SecretStore `payments/vault-backend` (provider `kubernetes`) is denied access to
/// its source, so the ExternalSecret `payments/db-credentials` fails with
/// `SecretSyncedError`, the Secret `payments/db-credentials` lacks the key `password`,
/// and the three `payments/api` Pods are in `CreateContainerConfigError` with a kubelet
/// message that names the key. Around them, 297 other Pods in five namespaces, and three
/// other ExternalSecrets (synced, late, never synced).
///
/// Timeline, from the start: the initial lists in the first second, then at 5 s a Pod
/// starts crash-looping, at 6 s a Job Pod is deleted, at 7 s a new Pod is created, and
/// at 8 s a heartbeat of the Pod watch.
pub fn s1_session() -> Vec<Delta> {
    let mut session = SessionBuilder::new();
    session.list(Kind::Pod, None, initial_pods());
    session.list(Kind::ExternalSecret, None, external_secrets());
    session.list(Kind::SecretStore, None, secret_stores());
    session.list(Kind::ClusterSecretStore, None, Vec::new());
    session.list(
        Kind::Secret,
        Some("payments"),
        vec![db_credentials_secret()],
    );
    session.list(Kind::Secret, Some("web"), vec![frontend_config_secret()]);
    session.list(Kind::ConfigMap, Some("payments"), Vec::new());
    session.list(Kind::Event, None, vec![update_failed_event()]);

    session.at_second(5);
    let crash_looping = web_pod(7, PodState::CrashLoop { restarts: 3 });
    session.push(Kind::Pod, None, DeltaOp::Applied, Some(crash_looping));
    session.at_second(6);
    let finished_job = batch_pod(59, PodState::Completed);
    session.push(Kind::Pod, None, DeltaOp::Deleted, Some(finished_job));
    session.at_second(7);
    let created = pod(
        "web",
        "frontend-new-0",
        Some("frontend-5c8d"),
        7,
        PodState::Pending,
    );
    session.push(Kind::Pod, None, DeltaOp::Applied, Some(created));
    session.at_second(8);
    session.push(Kind::Pod, None, DeltaOp::Heartbeat, None);
    session.deltas
}

/// The state of a generated Pod.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PodState {
    /// Running and ready.
    Running,
    /// Waiting in `CrashLoopBackOff`.
    CrashLoop {
        /// `restartCount`.
        restarts: u32,
    },
    /// Waiting in `ImagePullBackOff`.
    ImagePullBackOff,
    /// Not scheduled yet.
    Pending,
    /// A Job Pod that completed.
    Completed,
    /// A Job Pod that failed.
    Error,
    /// Killed for memory.
    OomKilled,
    /// Waiting in `CreateContainerConfigError`: the key `password` is missing.
    MissingKey,
}

/// The 300 Pods of the initial list.
fn initial_pods() -> Vec<Value> {
    let mut pods = Vec::new();
    for name in S1_PODS {
        pods.push(pod(
            "payments",
            name,
            Some("api-7d9f8"),
            -3_600,
            PodState::MissingKey,
        ));
    }
    for index in 0..5 {
        let name = format!("worker-6b7c9-{index}");
        pods.push(pod(
            "payments",
            &name,
            Some("worker-6b7c9"),
            -7_200,
            PodState::Running,
        ));
    }
    for index in 0..120 {
        let state = match index {
            3 | 11 => PodState::CrashLoop { restarts: 12 },
            42 => PodState::ImagePullBackOff,
            _ => PodState::Running,
        };
        pods.push(web_pod(index, state));
    }
    for index in 0..60 {
        let state = if index % 20 == 7 {
            PodState::Error
        } else {
            PodState::Completed
        };
        pods.push(batch_pod(index, state));
    }
    for index in 0..50 {
        let state = if index < 2 {
            PodState::Pending
        } else {
            PodState::Running
        };
        let name = format!("exporter-4f2a1-{index:03}");
        pods.push(pod(
            "monitoring",
            &name,
            Some("exporter-4f2a1"),
            -86_400,
            state,
        ));
    }
    for index in 0..60 {
        let state = if index == 13 {
            PodState::OomKilled
        } else {
            PodState::Running
        };
        let name = format!("etl-8e3d2-{index:03}");
        pods.push(pod("data", &name, Some("etl-8e3d2"), -43_200, state));
    }
    for index in 0..2 {
        let name = format!("coredns-55b6d-{index}");
        pods.push(pod(
            "kube-system",
            &name,
            Some("coredns-55b6d"),
            -864_000,
            PodState::Running,
        ));
    }
    pods
}

/// Pod `web/frontend-5c8d-<index>`.
fn web_pod(index: usize, state: PodState) -> Value {
    let name = format!("frontend-5c8d-{index:03}");
    pod("web", &name, Some("frontend-5c8d"), -14_400, state)
}

/// Pod `batch/report-<index>` of a Job.
fn batch_pod(index: usize, state: PodState) -> Value {
    let name = format!("report-{index:03}");
    pod("batch", &name, Some("report"), -1_800, state)
}

/// A Pod in API server form, created `created_seconds` after the session start.
pub fn pod(
    namespace: &str,
    name: &str,
    owner: Option<&str>,
    created_seconds: i64,
    state: PodState,
) -> Value {
    let number = name_number(namespace, name);
    let mut metadata = json!({
        "name": name,
        "namespace": namespace,
        "uid": uid(number),
        "creationTimestamp": time_at(created_seconds),
        "labels": {"app": owner.unwrap_or(name)},
    });
    if let Some(owner) = owner {
        let owner_kind = if namespace == "batch" {
            "Job"
        } else {
            "ReplicaSet"
        };
        metadata["ownerReferences"] = json!([{
            "apiVersion": "apps/v1",
            "kind": owner_kind,
            "name": owner,
            "uid": uid(number ^ 0xffff),
            "controller": true,
        }]);
    }
    let mut container = json!({"name": "app", "image": "registry.example/app:1.4.2"});
    if state == PodState::MissingKey {
        container["env"] = json!([
            {"name": "DB_USER", "valueFrom": {"secretKeyRef": {"name": "db-credentials", "key": "username"}}},
            {"name": "DB_PASSWORD", "valueFrom": {"secretKeyRef": {"name": "db-credentials", "key": "password"}}},
        ]);
    }
    let mut spec = json!({"containers": [container]});
    if state != PodState::Pending {
        spec["nodeName"] = json!(format!("kwok-node-{}", number % 3));
    }
    if matches!(
        state,
        PodState::Completed | PodState::Error | PodState::OomKilled
    ) {
        spec["restartPolicy"] = json!("Never");
    }
    json!({
        "apiVersion": "v1",
        "kind": "Pod",
        "metadata": metadata,
        "spec": spec,
        "status": pod_status(namespace, name, state),
    })
}

/// The `status` of a generated Pod.
fn pod_status(namespace: &str, name: &str, state: PodState) -> Value {
    let started = time_at(-600);
    let ready_condition = |ready: bool| {
        json!([{"type": "Ready", "status": if ready { "True" } else { "False" },
                "lastTransitionTime": started}])
    };
    match state {
        PodState::Running => json!({
            "phase": "Running",
            "conditions": ready_condition(true),
            "containerStatuses": [{"name": "app", "ready": true, "started": true,
                "restartCount": 0, "state": {"running": {"startedAt": started}}}],
        }),
        PodState::CrashLoop { restarts } => json!({
            "phase": "Running",
            "conditions": ready_condition(false),
            "containerStatuses": [{"name": "app", "ready": false, "started": false,
                "restartCount": restarts,
                "state": {"waiting": {"reason": "CrashLoopBackOff",
                    "message": format!("back-off 5m0s restarting failed container=app pod={name}_{namespace}")}},
                "lastState": {"terminated": {"reason": "Error", "exitCode": 1,
                    "finishedAt": time_at(-60)}}}],
        }),
        PodState::ImagePullBackOff => json!({
            "phase": "Pending",
            "conditions": ready_condition(false),
            "containerStatuses": [{"name": "app", "ready": false, "restartCount": 0,
                "state": {"waiting": {"reason": "ImagePullBackOff",
                    "message": "Back-off pulling image \"registry.example/app:missing\""}}}],
        }),
        PodState::Pending => json!({
            "phase": "Pending",
            "conditions": [{"type": "PodScheduled", "status": "False", "reason": "Unschedulable",
                "message": "0/3 nodes are available: 3 Insufficient cpu."}],
        }),
        PodState::Completed => json!({
            "phase": "Succeeded",
            "conditions": ready_condition(false),
            "containerStatuses": [{"name": "app", "ready": false, "restartCount": 0,
                "state": {"terminated": {"reason": "Completed", "exitCode": 0,
                    "finishedAt": time_at(-1_200)}}}],
        }),
        PodState::Error => json!({
            "phase": "Failed",
            "conditions": ready_condition(false),
            "containerStatuses": [{"name": "app", "ready": false, "restartCount": 0,
                "state": {"terminated": {"reason": "Error", "exitCode": 2,
                    "finishedAt": time_at(-1_200)}}}],
        }),
        PodState::OomKilled => json!({
            "phase": "Failed",
            "conditions": ready_condition(false),
            "containerStatuses": [{"name": "app", "ready": false, "restartCount": 0,
                "state": {"terminated": {"reason": "OOMKilled", "exitCode": 137,
                    "finishedAt": time_at(-300)}}}],
        }),
        PodState::MissingKey => json!({
            "phase": "Pending",
            "conditions": ready_condition(false),
            "containerStatuses": [{"name": "app", "ready": false, "restartCount": 0,
                "state": {"waiting": {"reason": "CreateContainerConfigError",
                    "message": "couldn't find key password in Secret payments/db-credentials"}}}],
        }),
    }
}

/// A stable number for a Pod name, used for its UID and its node.
fn name_number(namespace: &str, name: &str) -> u64 {
    namespace
        .bytes()
        .chain(name.bytes())
        .fold(17_u64, |hash, byte| {
            hash.wrapping_mul(31).wrapping_add(u64::from(byte))
        })
        & 0xffff_ffff_ffff
}

/// The four ExternalSecrets: failing (S1), synced, late and never synced.
fn external_secrets() -> Vec<Value> {
    vec![
        external_secret(
            "payments",
            "db-credentials",
            "vault-backend",
            &["username", "password"],
            Some(json!({
                "refreshTime": time_at(-7_200),
                "binding": {"name": "db-credentials"},
                "conditions": [{"type": "Ready", "status": "False", "reason": "SecretSyncedError",
                    "message": "could not get secret data from provider",
                    "lastTransitionTime": time_at(-3_600)}],
            })),
        ),
        external_secret(
            "web",
            "frontend-config",
            "fake-store",
            &["api-url"],
            Some(synced_status(-600)),
        ),
        external_secret(
            "web",
            "legacy-token",
            "fake-store",
            &["token"],
            Some(synced_status(-10_800)),
        ),
        external_secret("data", "warehouse", "fake-store", &["dsn"], None),
    ]
}

/// The status of an ExternalSecret that last synced `seconds` after the session start.
fn synced_status(seconds: i64) -> Value {
    json!({
        "refreshTime": time_at(seconds),
        "conditions": [{"type": "Ready", "status": "True", "reason": "SecretSynced",
            "message": "secret synced", "lastTransitionTime": time_at(-86_400)}],
    })
}

/// An ExternalSecret in API server form, refreshed every hour.
fn external_secret(
    namespace: &str,
    name: &str,
    store: &str,
    keys: &[&str],
    status: Option<Value>,
) -> Value {
    let data: Vec<Value> = keys
        .iter()
        .map(|key| json!({"secretKey": key, "remoteRef": {"key": format!("{namespace}/{name}"), "property": key}}))
        .collect();
    let mut object = json!({
        "apiVersion": "external-secrets.io/v1",
        "kind": "ExternalSecret",
        "metadata": {"name": name, "namespace": namespace, "uid": uid(name_number(namespace, name)),
            "creationTimestamp": time_at(-864_000)},
        "spec": {
            "refreshInterval": "1h",
            "secretStoreRef": {"kind": "SecretStore", "name": store},
            "target": {"name": name, "creationPolicy": "Owner"},
            "data": data,
        },
    });
    if let Some(status) = status {
        object["status"] = status;
    }
    object
}

/// The two SecretStores: `payments/vault-backend` denied (S1), `web/fake-store` ready.
/// Provider settings are stripped to the provider name, as the recorder requires.
fn secret_stores() -> Vec<Value> {
    vec![
        json!({
            "apiVersion": "external-secrets.io/v1",
            "kind": "SecretStore",
            "metadata": {"name": "vault-backend", "namespace": "payments", "uid": uid(9_001),
                "creationTimestamp": time_at(-864_000)},
            "spec": {"provider": {"kubernetes": {}}},
            "status": {"conditions": [{"type": "Ready", "status": "False", "reason": "ValidationFailed",
                "message": "AccessDenied: secrets \"db-source\" is forbidden: User \"system:serviceaccount:payments:eso-reader\" cannot get resource \"secrets\" in namespace \"vault\"",
                "lastTransitionTime": time_at(-3_660)}]},
        }),
        json!({
            "apiVersion": "external-secrets.io/v1",
            "kind": "SecretStore",
            "metadata": {"name": "fake-store", "namespace": "web", "uid": uid(9_002),
                "creationTimestamp": time_at(-864_000)},
            "spec": {"provider": {"fake": {}}},
            "status": {"conditions": [{"type": "Ready", "status": "True", "reason": "Valid",
                "message": "store validated", "lastTransitionTime": time_at(-86_400)}]},
        }),
    ]
}

/// The Secret `payments/db-credentials` written by ESO: key `username` only.
fn db_credentials_secret() -> Value {
    metadata_object(
        "payments",
        "db-credentials",
        Some(("ExternalSecret", "db-credentials")),
        &["username"],
    )
}

/// The Secret `web/frontend-config`.
fn frontend_config_secret() -> Value {
    metadata_object(
        "web",
        "frontend-config",
        Some(("ExternalSecret", "frontend-config")),
        &["api-url"],
    )
}

/// A Secret in `PartialObjectMetadata` form, its key names in `managedFields`.
fn metadata_object(
    namespace: &str,
    name: &str,
    owner: Option<(&str, &str)>,
    keys: &[&str],
) -> Value {
    let mut data_fields = serde_json::Map::new();
    data_fields.insert(".".to_string(), json!({}));
    for key in keys {
        data_fields.insert(format!("f:{key}"), json!({}));
    }
    let mut metadata = json!({
        "name": name,
        "namespace": namespace,
        "uid": uid(name_number(namespace, name) ^ 0xabcd),
        "creationTimestamp": time_at(-864_000),
        "labels": {"reconcile.external-secrets.io/managed": "true"},
        "managedFields": [{"manager": "external-secrets", "operation": "Update",
            "fieldsType": "FieldsV1", "fieldsV1": {"f:data": data_fields}}],
    });
    if let Some((kind, owner_name)) = owner {
        metadata["ownerReferences"] = json!([{
            "apiVersion": "external-secrets.io/v1",
            "kind": kind,
            "name": owner_name,
            "uid": uid(name_number(namespace, owner_name)),
            "controller": true,
        }]);
    }
    json!({
        "apiVersion": "meta.k8s.io/v1",
        "kind": "PartialObjectMetadata",
        "metadata": metadata,
    })
}

/// The Event `UpdateFailed` of the failing ExternalSecret.
fn update_failed_event() -> Value {
    json!({
        "apiVersion": "v1",
        "kind": "Event",
        "metadata": {"name": "db-credentials.187a3c5d", "namespace": "payments", "uid": uid(9_100),
            "creationTimestamp": time_at(-3_600)},
        "involvedObject": {"apiVersion": "external-secrets.io/v1", "kind": "ExternalSecret",
            "namespace": "payments", "name": "db-credentials",
            "uid": uid(name_number("payments", "db-credentials"))},
        "type": "Warning",
        "reason": "UpdateFailed",
        "message": "error processing spec.data[1] (key: payments/db-credentials), err: AccessDenied",
        "count": 12,
        "firstTimestamp": time_at(-3_600),
        "lastTimestamp": time_at(-60),
    })
}
