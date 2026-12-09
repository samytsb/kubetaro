//! Generated Pods: a compact model per Pod, and its JSON in API server form (built when
//! a list needs it, so that no raw JSON is kept).

use kd_api::UnixMillis;
use serde_json::{Value, json};

use super::time::rfc3339;
use crate::stories::{
    MULTI_CONFIG_MAP, MULTI_KUBELET_MESSAGE, MULTI_MISSING_KEY, MULTI_PULL_EVENT_MESSAGE,
    MULTI_PULL_SECRET, MULTI_SECRET, MULTI_SECRET_KEYS, S1_KUBELET_MESSAGE, S1_SECRET, S4_KEY,
    S4_SECRET, UNSCHEDULABLE_MESSAGE,
};

/// The state a generated Pod shows, with the Status `kubectl get pods` gives for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PodState {
    /// `Running`, every container ready.
    Running,
    /// `Running`, one container not ready.
    RunningNotReady,
    /// `CrashLoopBackOff`.
    CrashLoopBackOff,
    /// `Pending`: not scheduled.
    Pending,
    /// `ContainerCreating`.
    ContainerCreating,
    /// `Init:done/2`: init containers in progress.
    Init {
        /// Init containers already completed (0 or 1).
        done: u8,
    },
    /// `Terminating`: deletion requested, still running.
    Terminating,
    /// `OOMKilled`: last container state terminated by the OOM killer.
    OomKilled,
    /// `ImagePullBackOff`.
    ImagePullBackOff,
    /// `Completed`: a Job Pod that succeeded.
    Completed,
    /// `Error`: a Job Pod that failed.
    Error,
    /// `CreateContainerConfigError` because the key `password` is missing (scenario S1).
    MissingKey,
    /// `CreateContainerConfigError` because the key `api-token` is not mapped, with a
    /// missing pull Secret and a fine ConfigMap (the multi-track story).
    UnmappedKey,
    /// `Running` and ready, reading a key from a Secret that ESO no longer updates (the
    /// S4 story).
    StaleSecret,
    /// `Pending`: `PodScheduled=False` (`Unschedulable`) since [`PodModel::since`], with
    /// the scheduler message of the cluster (the unschedulable story).
    Unschedulable,
}

/// The kind of the owner of a generated Pod.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OwnerKind {
    /// A Deployment's ReplicaSet.
    ReplicaSet,
    /// A Job.
    Job,
}

impl OwnerKind {
    /// The Kubernetes `kind` of the owner reference.
    fn as_str(self) -> &'static str {
        match self {
            OwnerKind::ReplicaSet => "ReplicaSet",
            OwnerKind::Job => "Job",
        }
    }

    /// The `apiVersion` of the owner reference.
    fn api_version(self) -> &'static str {
        match self {
            OwnerKind::ReplicaSet => "apps/v1",
            OwnerKind::Job => "batch/v1",
        }
    }
}

/// A workload: the owner of a group of Pods.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Workload {
    /// Index of its namespace.
    pub(crate) namespace: usize,
    /// Owner name (`api-7d9f8c6b5`, `report-29384710`).
    pub(crate) name: String,
    /// Owner kind.
    pub(crate) kind: OwnerKind,
    /// Container image of its Pods.
    pub(crate) image: String,
    /// Its Pods have a second container (a proxy sidecar).
    pub(crate) sidecar: bool,
    /// Unique number (UIDs).
    pub(crate) number: u64,
}

/// One generated Pod.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PodModel {
    /// Index of its workload.
    pub(crate) workload: usize,
    /// Pod name.
    pub(crate) name: String,
    /// The state it was generated with.
    pub(crate) state: PodState,
    /// Node index; `None` when not scheduled.
    pub(crate) node: Option<u32>,
    /// `creationTimestamp`.
    pub(crate) created_at: UnixMillis,
    /// `restartCount` of the main container.
    pub(crate) restarts: u32,
    /// `lastState.terminated.finishedAt` of the main container.
    pub(crate) last_restart_at: Option<UnixMillis>,
    /// `deletionTimestamp` of a `Terminating` Pod (a few minutes before the start).
    pub(crate) deleting_at: Option<UnixMillis>,
    /// Unique number (UID).
    pub(crate) number: u64,
    /// When its state began (the `lastTransitionTime` of its `Ready` or `PodScheduled`
    /// condition); `None`: when it started.
    pub(crate) since: Option<UnixMillis>,
}

/// A deterministic UID from a number and a namespace of numbers (`0x1` Pods,
/// `0x2` owners, ...).
pub(crate) fn uid(space: u64, number: u64) -> String {
    format!("00000000-0000-4{space:03x}-8000-{number:012x}")
}

/// The JSON of a Pod in API server form, as the Pod watch receives it.
pub(crate) fn pod_json(pod: &PodModel, workload: &Workload, namespace: &str) -> Value {
    let state = pod.state;
    let mut metadata = json!({
        "name": pod.name,
        "namespace": namespace,
        "uid": uid(1, pod.number),
        "creationTimestamp": rfc3339(pod.created_at),
        "labels": labels(workload),
        "ownerReferences": [{
            "apiVersion": workload.kind.api_version(),
            "kind": workload.kind.as_str(),
            "name": workload.name,
            "uid": uid(2, workload.number),
            "controller": true,
        }],
    });
    if state == PodState::Terminating {
        let deleting_at = pod.deleting_at.unwrap_or(pod.created_at);
        metadata["deletionTimestamp"] = json!(rfc3339(deleting_at));
        metadata["deletionGracePeriodSeconds"] = json!(30);
    }
    json!({
        "apiVersion": "v1",
        "kind": "Pod",
        "metadata": metadata,
        "spec": pod_spec(pod, workload, state),
        "status": pod_status(pod, workload, state, namespace),
    })
}

/// The `app` label: the workload name without its hash or number.
fn app_label(workload: &str) -> &str {
    workload.rsplit_once('-').map_or(workload, |(app, _)| app)
}

/// The labels of a Pod: `app`, and the `pod-template-hash` of a ReplicaSet named
/// `<deployment>-<hash>`, as a Deployment's Pods carry it.
fn labels(workload: &Workload) -> Value {
    let mut labels = json!({"app": app_label(&workload.name)});
    if workload.kind == OwnerKind::ReplicaSet
        && let Some((_, hash)) = workload.name.rsplit_once('-')
    {
        labels["pod-template-hash"] = json!(hash);
    }
    labels
}

/// The `spec` of a Pod.
fn pod_spec(pod: &PodModel, workload: &Workload, state: PodState) -> Value {
    let mut app = json!({"name": "app", "image": workload.image});
    match state {
        PodState::MissingKey => {
            app["env"] = json!([
                {"name": "DB_USER", "valueFrom": {"secretKeyRef": {"name": S1_SECRET, "key": "username"}}},
                {"name": "DB_PASSWORD", "valueFrom": {"secretKeyRef": {"name": S1_SECRET, "key": "password"}}},
            ]);
        }
        PodState::UnmappedKey => {
            app["env"] = json!([
                {"name": "GATEWAY_MERCHANT", "valueFrom": {"secretKeyRef": {"name": MULTI_SECRET, "key": MULTI_SECRET_KEYS[0]}}},
                {"name": "GATEWAY_TOKEN", "valueFrom": {"secretKeyRef": {"name": MULTI_SECRET, "key": MULTI_MISSING_KEY}}},
            ]);
            app["envFrom"] = json!([{"configMapRef": {"name": MULTI_CONFIG_MAP}}]);
        }
        PodState::StaleSecret => {
            app["env"] = json!([
                {"name": "SESSION_SIGNING_KEY", "valueFrom": {"secretKeyRef": {"name": S4_SECRET, "key": S4_KEY}}},
            ]);
        }
        _ => {}
    }
    let mut containers = vec![app];
    if workload.sidecar {
        containers.push(json!({"name": "proxy", "image": "registry.example/proxy:1.22.3"}));
    }
    let mut spec = json!({"containers": containers});
    if let PodState::Init { .. } = state {
        spec["initContainers"] = json!([
            {"name": "init-config", "image": "registry.example/init:1.0.4"},
            {"name": "migrate", "image": workload.image},
        ]);
    }
    if let Some(node) = pod.node {
        spec["nodeName"] = json!(format!("kwok-node-{node}"));
    }
    if workload.kind == OwnerKind::Job {
        spec["restartPolicy"] = json!("Never");
    }
    if state == PodState::UnmappedKey {
        spec["imagePullSecrets"] = json!([{"name": MULTI_PULL_SECRET}]);
    }
    spec
}

/// The `status` of a Pod.
fn pod_status(pod: &PodModel, workload: &Workload, state: PodState, namespace: &str) -> Value {
    let started = rfc3339(pod.created_at + 20_000);
    let phase = match state {
        PodState::Pending
        | PodState::Unschedulable
        | PodState::ContainerCreating
        | PodState::Init { .. }
        | PodState::ImagePullBackOff
        | PodState::MissingKey
        | PodState::UnmappedKey => "Pending",
        PodState::Completed => "Succeeded",
        PodState::Error => "Failed",
        _ => "Running",
    };
    if state == PodState::Pending {
        return json!({
            "phase": phase,
            "conditions": [{"type": "PodScheduled", "status": "False", "reason": "Unschedulable",
                "message": "0/5000 nodes are available: 5000 Insufficient cpu."}],
        });
    }
    if state == PodState::Unschedulable {
        let since = rfc3339(pod.since.unwrap_or(pod.created_at));
        return json!({
            "phase": phase,
            "conditions": [{"type": "PodScheduled", "status": "False", "reason": "Unschedulable",
                "message": UNSCHEDULABLE_MESSAGE, "lastTransitionTime": since}],
        });
    }
    let main = main_container_status(pod, state, namespace);
    let mut statuses = vec![main];
    if workload.sidecar {
        statuses.push(sidecar_status(state, &started));
    }
    let ready = statuses
        .iter()
        .all(|status| status["ready"].as_bool().unwrap_or(false));
    let ready_since = pod.since.map_or_else(|| started.clone(), rfc3339);
    let mut status = json!({
        "phase": phase,
        "conditions": [
            {"type": "Ready", "status": if ready { "True" } else { "False" },
                "lastTransitionTime": ready_since},
            {"type": "PodScheduled", "status": "True", "lastTransitionTime": rfc3339(pod.created_at)},
        ],
        "containerStatuses": statuses,
    });
    if let PodState::Init { done } = state {
        status["initContainerStatuses"] = init_statuses(done, &started);
    }
    status
}

/// The status of the `app` container.
fn main_container_status(pod: &PodModel, state: PodState, namespace: &str) -> Value {
    let started = rfc3339(pod.created_at + 20_000);
    let mut status = json!({"name": "app", "restartCount": pod.restarts});
    let (ready, container_state) = match state {
        PodState::Running | PodState::Terminating | PodState::StaleSecret => {
            (true, json!({"running": {"startedAt": started}}))
        }
        PodState::RunningNotReady => (false, json!({"running": {"startedAt": started}})),
        PodState::CrashLoopBackOff => (
            false,
            json!({"waiting": {"reason": "CrashLoopBackOff",
                "message": format!("back-off 5m0s restarting failed container=app pod={}_{namespace}", pod.name)}}),
        ),
        PodState::OomKilled => (
            false,
            json!({"terminated": {"reason": "OOMKilled", "exitCode": 137,
                "finishedAt": rfc3339(pod.last_restart_at.unwrap_or(pod.created_at))}}),
        ),
        PodState::ContainerCreating => (false, json!({"waiting": {"reason": "ContainerCreating"}})),
        PodState::Init { .. } => (false, json!({"waiting": {"reason": "PodInitializing"}})),
        PodState::ImagePullBackOff => (
            false,
            json!({"waiting": {"reason": "ImagePullBackOff",
                "message": "Back-off pulling image \"registry.example/app:missing\""}}),
        ),
        PodState::Completed => (
            false,
            json!({"terminated": {"reason": "Completed", "exitCode": 0,
                "finishedAt": rfc3339(pod.created_at + 300_000)}}),
        ),
        PodState::Error => (
            false,
            json!({"terminated": {"reason": "Error", "exitCode": 2,
                "finishedAt": rfc3339(pod.created_at + 120_000)}}),
        ),
        PodState::MissingKey => (
            false,
            json!({"waiting": {"reason": "CreateContainerConfigError", "message": S1_KUBELET_MESSAGE}}),
        ),
        PodState::UnmappedKey => (
            false,
            json!({"waiting": {"reason": "CreateContainerConfigError", "message": MULTI_KUBELET_MESSAGE}}),
        ),
        PodState::Pending | PodState::Unschedulable => (false, Value::Null),
    };
    status["ready"] = json!(ready);
    status["started"] = json!(ready);
    status["state"] = container_state;
    if let Some(finished) = pod.last_restart_at
        && state != PodState::OomKilled
    {
        status["lastState"] = json!({"terminated": {"reason": "Error", "exitCode": 1,
            "finishedAt": rfc3339(finished)}});
    }
    status
}

/// The kubelet Warning Event of a multi-track Pod: its pull Secret cannot be found.
/// `None` for any other Pod.
pub(crate) fn pull_secret_event_json(
    pod: &PodModel,
    namespace: &str,
    start: UnixMillis,
) -> Option<Value> {
    if pod.state != PodState::UnmappedKey {
        return None;
    }
    let first = pod.created_at + 5_000;
    let last = start - 60_000;
    Some(json!({
        "apiVersion": "v1",
        "kind": "Event",
        "metadata": {"name": format!("{}.{:x}", pod.name, 0x1b2c_3d4e_u64 + pod.number),
            "namespace": namespace, "uid": uid(7, pod.number),
            "creationTimestamp": rfc3339(first)},
        "involvedObject": {"apiVersion": "v1", "kind": "Pod", "namespace": namespace,
            "name": pod.name, "uid": uid(1, pod.number)},
        "type": "Warning",
        "reason": "FailedToRetrieveImagePullSecret",
        "message": MULTI_PULL_EVENT_MESSAGE,
        "count": 8,
        "firstTimestamp": rfc3339(first),
        "lastTimestamp": rfc3339(last.max(first)),
    }))
}

/// The status of the `proxy` sidecar: running and ready once the Pod is scheduled and
/// initialized.
fn sidecar_status(state: PodState, started: &str) -> Value {
    let running = !matches!(
        state,
        PodState::ContainerCreating
            | PodState::Init { .. }
            | PodState::Completed
            | PodState::Error
            | PodState::MissingKey
            | PodState::UnmappedKey
    );
    if running {
        json!({"name": "proxy", "ready": true, "started": true, "restartCount": 0,
            "state": {"running": {"startedAt": started}}})
    } else {
        json!({"name": "proxy", "ready": false, "started": false, "restartCount": 0,
            "state": {"waiting": {"reason": "PodInitializing"}}})
    }
}

/// The init container statuses of `Init:done/2`.
fn init_statuses(done: u8, started: &str) -> Value {
    let completed = json!({"name": "init-config", "ready": true, "started": false, "restartCount": 0,
        "state": {"terminated": {"reason": "Completed", "exitCode": 0, "finishedAt": started}}});
    let running = |name: &str| {
        json!({"name": name, "ready": false, "started": true, "restartCount": 0,
            "state": {"running": {"startedAt": started}}})
    };
    let waiting = json!({"name": "migrate", "ready": false, "restartCount": 0,
        "state": {"waiting": {"reason": "PodInitializing"}}});
    if done == 0 {
        json!([running("init-config"), waiting])
    } else {
        json!([completed, running("migrate")])
    }
}
