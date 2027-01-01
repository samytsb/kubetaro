//! The detail view of one object and the logs of a Pod or of a workload.
//!
//! # What the UI sends and receives
//!
//! - [`crate::Command::OpenDetail`] opens the detail of an object: the core answers with
//!   [`crate::Event::DetailUpdated`] (a [`DetailView`] built from its own state, without
//!   any request to the cluster) and keeps it up to date until
//!   [`crate::Command::CloseDetail`] or another `OpenDetail`.
//! - [`crate::Command::RequestYaml`] asks for the read-only YAML of an object: the host
//!   answers [`crate::Event::YamlReady`] or [`crate::Event::YamlFailed`]. A Secret's
//!   YAML holds its data in base64 when the account may read it (one full GET), and its
//!   metadata only after a 403. The text is never stored by the host; the UI keeps it
//!   only while the YAML tab is open.
//! - [`crate::Command::StartLogs`] opens a log stream of one container: the host sends
//!   [`crate::Event::LogState`] changes and [`crate::Event::LogLines`] batches, tagged
//!   with the session number of that `StartLogs`. `PauseLogs` closes the stream,
//!   `ResumeLogs` opens it again from the time of the last line (no duplicate), and
//!   `StopLogs` ends the session. Closing the detail or switching context ends it too.
//! - A `StartLogs` on a workload ([`reads_pod_logs`]) reads that container of every Pod
//!   the core holds for it, one stream per Pod, at most [`MAX_LOG_STREAMS`] at once:
//!   each line names its Pod ([`LogLine::pod`]) and [`crate::Event::LogPods`] says how
//!   many Pods are read ([`LogPods`]). The lines arrive in the order of each Pod, not
//!   in time order across Pods: a UI places them by [`LogLine::at`].
//!
//! Every event carries the generations of the engine: a UI drops the events
//! of another `context_gen`, as for the other events.
//!
//! # Log text
//!
//! Log lines are cleaned by [`crate::text::log_safe`]: C0 and C1 control characters,
//! bidi controls and **every** terminal escape sequence (SGR colours included) are
//! removed, so the UI shows plain text and never interprets ANSI (SGR at most could be
//! allowed; v0.1 keeps none). A line longer than [`MAX_LOG_LINE_BYTES`] is cut and marked
//! [`LogLine::truncated`].

use std::collections::VecDeque;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::codes::{Code, Params};
use crate::freshness::Freshness;
use crate::key::{Kind, ObjectKey};
use crate::rows::{EsoSyncState, ReadyCount, Severity, StoreRefRow};
use crate::time::{DurationMillis, UnixMillis};
use crate::usage::Meters;

/// The annotation of a Pod that names the container `kubectl exec` picks.
pub const DEFAULT_CONTAINER: &str = "kubectl.kubernetes.io/default-container";

/// Most lines a log buffer keeps (a ring buffer of 10 000 lines).
pub const LOG_RING_MAX_LINES: usize = 10_000;

/// Most bytes of text a log buffer keeps (16 MB).
pub const LOG_RING_MAX_BYTES: usize = 16 * 1024 * 1024;

/// Lines asked for when a log stream opens for the first time (`tailLines`).
pub const LOG_TAIL_LINES: u32 = 1_000;

/// Most log streams the host opens at once for the Pods of one workload (one per Pod).
pub const MAX_LOG_STREAMS: usize = 20;

/// Longest log line kept, in bytes; a longer line is cut on a character boundary and
/// marked [`LogLine::truncated`].
pub const MAX_LOG_LINE_BYTES: usize = 16 * 1024;

// ------------------------------------------------------------------ detail view

/// The tabs of the detail view (Triage, frame A3), in display order: Overview, Why,
/// Resources, History, Analyses, Applications, Scans, Events, Logs, Files, YAML.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetailTab {
    /// "Overview": the cause banner, containers, conditions, latest events, and the
    /// related objects, properties and labels.
    Overview,
    /// "Why": the "Why?" of an object that fails: the chain of a Pod or an
    /// ExternalSecret, the "Why?" of an Argo CD Application or a cert-manager
    /// Certificate. Only while the object fails ([`DetailTab::for_object`]).
    Why,
    /// "Resources": what an Argo CD Application deploys ([`crate::application`]).
    Resources,
    /// "History": what an Argo CD Application deployed ([`crate::application`]).
    History,
    /// "Analyses": what the analyses of a Rollout say ([`crate::argo_rollout`]).
    Analyses,
    /// "Applications": those an ApplicationSet made ([`crate::application_set`]).
    Applications,
    /// "Scans": what the scanners and the policy engines wrote about a workload
    /// ([`crate::scans`]). Only in a cluster that has one ([`DetailTab::has_scans`]).
    Scans,
    /// "Events".
    Events,
    /// "Logs": a Pod, or the Pods of a workload ([`has_logs`]).
    Logs,
    /// "Files": the files of a container of a Pod ([`crate::pod_files`]).
    Files,
    /// "YAML" (read only).
    Yaml,
}

impl DetailTab {
    /// Every tab, in display order.
    pub const ALL: [DetailTab; 11] = [
        DetailTab::Overview,
        DetailTab::Why,
        DetailTab::Resources,
        DetailTab::History,
        DetailTab::Analyses,
        DetailTab::Applications,
        DetailTab::Scans,
        DetailTab::Events,
        DetailTab::Logs,
        DetailTab::Files,
        DetailTab::Yaml,
    ];

    /// Every tab an object of `kind` can show, in display order: Why only for the
    /// kinds with a cause analysis ([`DetailTab::has_why`]), Logs only for a Pod and the
    /// workloads whose Pods are read together ([`has_logs`]), Files only for a Pod,
    /// Resources and History only for an Argo CD Application, Analyses only for a Rollout,
    /// Applications only for an ApplicationSet. Scans is not one of them: it depends on what
    /// the cluster has ([`DetailTab::has_scans`]).
    pub fn for_kind(kind: Kind) -> Vec<DetailTab> {
        DetailTab::ALL
            .into_iter()
            .filter(|tab| match tab {
                DetailTab::Why => DetailTab::has_why(kind),
                DetailTab::Logs => has_logs(kind),
                DetailTab::Files => kind == Kind::Pod,
                DetailTab::Resources | DetailTab::History => crate::protected::is_application(kind),
                DetailTab::Analyses => crate::protected::is_argo_rollout(kind),
                DetailTab::Applications => crate::protected::is_application_set(kind),
                // Not an object of the cluster: no Event names it, and it has no YAML.
                DetailTab::Events | DetailTab::Yaml => !crate::helm::is_release(kind),
                DetailTab::Scans => false,
                _ => true,
            })
            .collect()
    }

    /// The tabs an object of `kind` shows, in display order: those of
    /// [`DetailTab::for_kind`], Why only while the object fails (`failing`). A Service,
    /// an Ingress and an HTTPRoute always have it: only following the way of a request says
    /// whether it stops ([`crate::reach`]). So have an autoscaler and the objects of KEDA, for
    /// the road of a scale-up ([`crate::scaling`]).
    pub fn for_object(kind: Kind, failing: bool) -> Vec<DetailTab> {
        let always = crate::reach::has_reach(kind) || crate::scaling::has_scaling(kind);
        DetailTab::for_kind(kind)
            .into_iter()
            .filter(|tab| failing || *tab != DetailTab::Why || always)
            .collect()
    }

    /// The tabs of an object of `kind` that is being deleted: those of
    /// [`DetailTab::for_kind`] and Why, which says what keeps it ([`crate::deletion`]),
    /// whatever its kind.
    pub fn for_deleted(kind: Kind) -> Vec<DetailTab> {
        let own = DetailTab::for_kind(kind);
        DetailTab::ALL
            .into_iter()
            .filter(|tab| *tab == DetailTab::Why || own.contains(tab))
            .collect()
    }

    /// Whether the reports of the scanners can be about an object of `kind`: a Pod, and what
    /// makes Pods. The tab shows where the cluster has such reports
    /// ([`crate::scans::ScanTools::any`]).
    pub fn has_scans(kind: Kind) -> bool {
        has_logs(kind)
            || kind == Kind::Resource(crate::resources::ResourceId::of("batch", "cronjobs"))
    }

    /// Whether objects of `kind` have a cause analysis, so a Why tab when they fail: a
    /// Pod and an ExternalSecret (the chain of the core), an Argo CD Application and a
    /// cert-manager Certificate (read from their detail), a Service, an Ingress and an
    /// HTTPRoute (the way of a request, [`crate::reach`]), an autoscaler and an object of KEDA
    /// (the road of a scale-up, [`crate::scaling`]). The other kinds show their relations in
    /// "Related" only; a workload that an autoscaler drives has the tab once the host followed
    /// its road ([`crate::scaling::may_scale`]).
    pub fn has_why(kind: Kind) -> bool {
        match kind {
            Kind::Pod | Kind::ExternalSecret => true,
            Kind::Resource(id) => {
                id == crate::resources::argo::applications()
                    || id == crate::resources::cert_manager::certificates()
                    || crate::reach::has_reach(kind)
                    || crate::scaling::has_scaling(kind)
            }
            _ => false,
        }
    }
}

/// The workloads whose Pods are read together: `(group, plural)`.
const LOG_WORKLOADS: [(&str, &str); 6] = [
    ("apps", "deployments"),
    ("apps", "statefulsets"),
    ("apps", "daemonsets"),
    ("apps", "replicasets"),
    ("batch", "jobs"),
    ("argoproj.io", "rollouts"),
];

/// Whether the logs of an object of `kind` are those of its Pods: a Deployment, a
/// StatefulSet, a DaemonSet, a ReplicaSet, a Job or a Rollout.
pub fn reads_pod_logs(kind: Kind) -> bool {
    LOG_WORKLOADS.iter().any(|(group, plural)| {
        kind == Kind::Resource(crate::resources::ResourceId::of(group, plural))
    })
}

/// Whether an object of `kind` has logs to read: a Pod, or a workload
/// ([`reads_pod_logs`]).
pub fn has_logs(kind: Kind) -> bool {
    kind == Kind::Pod || reads_pod_logs(kind)
}

/// Whether the object of a detail exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "presence", rename_all = "snake_case")]
pub enum DetailPresence {
    /// The object is in the state of the core.
    Present,
    /// The object was never seen: the detail is empty ("Objet introuvable").
    NotFound,
    /// The object was deleted at `at` while the detail was open: the last content
    /// stays readable, greyed ("{name} supprimé à {time}").
    Deleted {
        /// When the deletion was observed.
        at: UnixMillis,
    },
}

/// The detail of one object, computed by the core from its state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetailView {
    /// The object.
    pub key: ObjectKey,
    /// Whether it exists.
    pub presence: DetailPresence,
    /// The header line: kind, namespace and name, status, freshness.
    pub header: DetailHeader,
    /// Metadata shared by every kind.
    pub metadata: MetadataView,
    /// The "Résumé" tab.
    pub summary: DetailSummary,
    /// The "Événements" tab: the Events about the object, newest first, those known at least.
    pub events: Vec<DetailEvent>,
    /// Whether they are all there.
    pub events_read: EventsRead,
    /// The tabs to show, in order ([`DetailTab::for_object`]): Why only while the
    /// object fails, as its status says. The UI also shows it while a chain it holds
    /// for the object has a cause, and keeps it while it is the tab shown.
    pub tabs: Vec<DetailTab>,
    /// When the core computed this view.
    pub computed_at: UnixMillis,
}

/// How far the read of the Events of an object is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "read", rename_all = "snake_case")]
pub enum EventsRead {
    /// They were not read: that none is known says nothing.
    #[default]
    NotYet,
    /// All of them were read.
    Done,
    /// The last read failed; those known before it stay.
    Failed {
        /// Why: [`Code::RbacForbidden`] when the account may not read them.
        code: Code,
    },
}

/// The header of the detail.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetailHeader {
    /// Kind of the object.
    pub kind: Kind,
    /// Namespace, `None` for a cluster-scoped object.
    pub namespace: Option<String>,
    /// Name.
    pub name: String,
    /// The status of the object.
    pub status: DetailStatus,
    /// Freshness of the source of the object (its kind in its namespace).
    pub freshness: Freshness,
}

/// The status shown in the header.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status_of", rename_all = "snake_case")]
pub enum DetailStatus {
    /// No status for this kind (Secrets, ConfigMaps), or the object is not found.
    None,
    /// A Pod: the Status of `kubectl get pods` (a Kubernetes word, never translated).
    Pod {
        /// `Running`, `CrashLoopBackOff`, `Init:1/2`, ...
        status: String,
        /// Its severity (badge color).
        severity: Severity,
        /// Ready containers.
        ready: ReadyCount,
        /// Restarts, as `kubectl get pods` counts them.
        restarts: u32,
    },
    /// An ExternalSecret: its sync state.
    ExternalSecret {
        /// The sync state.
        state: EsoSyncState,
    },
    /// A SecretStore or ClusterSecretStore: its `Ready` condition.
    Store {
        /// `Ready` status, [`ConditionState::Unknown`] without the condition.
        ready: ConditionState,
    },
}

/// Metadata shown for every kind (a Secret shows its metadata too).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MetadataView {
    /// `metadata.creationTimestamp`.
    pub created_at: UnixMillis,
    /// `metadata.deletionTimestamp`.
    pub deleting_at: Option<UnixMillis>,
    /// Labels, sorted by key.
    pub labels: Vec<(String, String)>,
    /// Annotations of the allowlist only, sorted by key (never
    /// `last-applied-configuration`).
    pub annotations: Vec<(String, String)>,
    /// The direct owner (controller owner reference, else the first one).
    pub owner: Option<OwnerView>,
}

/// An owner reference.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnerView {
    /// Kubernetes kind of the owner (`ReplicaSet`, `Job`, `ExternalSecret`).
    pub kind: String,
    /// Name of the owner.
    pub name: String,
}

/// The `status` of a condition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConditionState {
    /// `True`.
    True,
    /// `False`.
    False,
    /// `Unknown`, or no condition.
    Unknown,
}

/// Whether `True` is the bad state of a condition type: the pressure conditions of a
/// Node (`MemoryPressure`, `DiskPressure`, `PIDPressure`), `NetworkUnavailable`,
/// `DisruptionTarget` of a Pod that is evicted and `PodResizePending` of one whose Node has no
/// room for its new size (never, or not yet: its reason says which), `ReplicaFailure` of a Deployment, `Failed` and `FailureTarget` of a
/// Job, `ErrorOccurred` and `InvalidRolloutConfig` of an ApplicationSet, `InvalidSpec` of a
/// Rollout, `Fallback` of KEDA.
pub fn true_is_bad(condition_type: &str) -> bool {
    condition_type.ends_with("Pressure")
        || matches!(
            condition_type,
            "NetworkUnavailable"
                | "DisruptionTarget"
                | "PodResizePending"
                | "ReplicaFailure"
                | "Failed"
                | "FailureTarget"
                | "ErrorOccurred"
                | "InvalidRolloutConfig"
                | "InvalidSpec"
                | "Fallback"
        )
}

/// One status condition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConditionView {
    /// `type` (`Ready`, `Initialized`), a Kubernetes word.
    pub condition_type: String,
    /// `status`.
    pub status: ConditionState,
    /// `reason`, a Kubernetes word.
    pub reason: Option<String>,
    /// `message`, sanitized. A Pod, an ExternalSecret and a store have none for a condition
    /// that is `True`, except where that is its bad state ([`true_is_bad`]).
    pub message: Option<String>,
    /// `lastTransitionTime`.
    pub last_transition_at: Option<UnixMillis>,
}

/// The "Overview" tab, by kind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "summary_of", rename_all = "snake_case")]
pub enum DetailSummary {
    /// The object is not found: nothing to summarize.
    Empty,
    /// A Pod: conditions and containers.
    Pod(PodSummary),
    /// An ExternalSecret: conditions and refresh fields.
    ExternalSecret(ExternalSecretSummary),
    /// A SecretStore or ClusterSecretStore: conditions and provider.
    Store(StoreSummary),
    /// A Secret or a ConfigMap: the names of its keys (never a value).
    Keys(KeysSummary),
    /// An Event or an owner: only the metadata.
    Other,
    /// Any kind of the generic browser: conditions, the fields its group adds, and its
    /// relations.
    Resource(crate::resources::ResourceSummary),
}

/// The summary of a Pod.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PodSummary {
    /// `status.phase`, a Kubernetes word.
    pub phase: Option<String>,
    /// `status.reason` (`Evicted`).
    pub reason: Option<String>,
    /// `spec.nodeName`.
    pub node: Option<String>,
    /// `status.conditions`.
    pub conditions: Vec<ConditionView>,
    /// Every container: init containers (sidecars marked), regular containers, then
    /// ephemeral containers. This is also the list of the container selector of the
    /// logs (and later of exec).
    pub containers: Vec<ContainerView>,
    /// The container the logs open on: the first that is not ready, among
    /// the init containers that did not complete and the regular containers; the first
    /// regular container when every one is ready.
    pub default_container: Option<String>,
    /// The Secrets and ConfigMaps the Pod references (`env[].valueFrom`, `envFrom`,
    /// volumes, `imagePullSecrets`), once each, in that order: names only, read from
    /// the spec the core holds.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub references: Vec<PodReference>,
    /// `spec.serviceAccountName`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_account: Option<String>,
    /// The CPU and memory the Pod asks for and may take. What it uses is in
    /// [`crate::usage::UsageSnapshot`].
    #[serde(default, skip_serializing_if = "Meters::is_empty")]
    pub meters: Meters,
    /// A container runs again soon after a crash: until when its Pod still counts
    /// as in its crash loop (the rule of its "Why?" and of the problems), while its Status is
    /// `Running`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crash_loop_until: Option<UnixMillis>,
}

/// A Secret or a ConfigMap a Pod references, in the namespace of the Pod.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PodReference {
    /// [`Kind::Secret`] or [`Kind::ConfigMap`].
    pub kind: Kind,
    /// Its name.
    pub name: String,
    /// The ExternalSecret of the namespace that writes this Secret, when the core holds
    /// one (`None` for a ConfigMap).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub produced_by: Option<String>,
}

/// What a container is in its Pod.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainerRole {
    /// `spec.initContainers`, runs to completion before the others.
    Init,
    /// An init container with `restartPolicy: Always` (a native sidecar).
    Sidecar,
    /// `spec.containers`.
    Regular,
    /// `spec.ephemeralContainers` (debug containers).
    Ephemeral,
}

/// One container of a Pod.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerView {
    /// Container name.
    pub name: String,
    /// Init, sidecar, regular or ephemeral.
    pub role: ContainerRole,
    /// `ready`.
    pub ready: bool,
    /// `started`.
    pub started: Option<bool>,
    /// `restartCount`.
    pub restart_count: u32,
    /// `state`.
    pub state: ContainerStateView,
    /// `lastState.terminated`.
    pub last_terminated: Option<LastTerminatedView>,
    /// Whether the logs of this container open on the previous instance
    /// (`--previous`): `restartCount` > 0 and the container is waiting.
    pub previous_by_default: bool,
    /// `image` (`registry.example.io/payments/api:2.14.3`), when the spec has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// `ports`: the ports the container declares, in spec order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ports: Vec<PortView>,
    /// `resources`: the CPU and memory it asks for and may take.
    #[serde(default, skip_serializing_if = "Meters::is_empty")]
    pub meters: Meters,
}

/// One declared port: a port of a Service (`spec.ports[]`), or a port of a container
/// (`ports[]` of a Pod, or of the Pod template of a Deployment or a StatefulSet).
/// Kubernetes words, never translated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortView {
    /// `name` (`http`), when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The port: `port` of a Service, `containerPort` of a container. A forward of the
    /// object asks for this port.
    pub port: u16,
    /// `targetPort` of a Service port (a number or the name of a container port), when
    /// it is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_port: Option<String>,
    /// `protocol`: `TCP` (the default), `UDP` or `SCTP`.
    pub protocol: String,
    /// `nodePort` of a Service port, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_port: Option<u16>,
    /// The container that declares it: set for a port of a Pod template (a Deployment,
    /// a StatefulSet); `None` for a Service port and in the containers of a Pod.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container: Option<String>,
}

impl PortView {
    /// Whether a forward can reach it: `kubectl port-forward` carries TCP only, so a
    /// UDP or SCTP port cannot be forwarded.
    pub fn forwardable(&self) -> bool {
        self.protocol == "TCP"
    }
}

/// The Pods of a workload ([`reads_pod_logs`]) as the core holds them, for its Logs tab:
/// no request is made for them.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct WorkloadPods {
    /// The Pods, in the order the host reads them: running before finished, then the
    /// newest first.
    pub pods: Vec<WorkloadPod>,
    /// The containers of its Pod template and of its Pods, once each: init containers
    /// (sidecars marked), regular containers, then ephemeral ones.
    pub containers: Vec<WorkloadContainer>,
    /// The container the logs open on: the first regular one.
    pub default_container: Option<String>,
}

/// One Pod of a workload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkloadPod {
    /// Its name (it is in the namespace of the workload).
    pub name: String,
    /// The names of its containers with a run before the current one to read.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub restarted: Vec<String>,
}

/// One container of the Pods of a workload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkloadContainer {
    /// Container name.
    pub name: String,
    /// Init, sidecar, regular or ephemeral.
    pub role: ContainerRole,
}

/// The `state` of a container.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ContainerStateView {
    /// `state.waiting`.
    Waiting {
        /// `reason` (`CrashLoopBackOff`, `CreateContainerConfigError`).
        reason: Option<String>,
        /// `message`, sanitized (the kubelet message).
        message: Option<String>,
    },
    /// `state.running`.
    Running,
    /// `state.terminated`.
    Terminated {
        /// `reason` (`Completed`, `Error`, `OOMKilled`).
        reason: Option<String>,
        /// `exitCode`.
        exit_code: i32,
        /// `signal`.
        signal: i32,
    },
    /// No state reported (no status yet, ephemeral containers).
    Unknown,
}

/// `lastState.terminated` of a container.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastTerminatedView {
    /// `reason`.
    pub reason: Option<String>,
    /// `exitCode`.
    pub exit_code: i32,
    /// `finishedAt`.
    pub finished_at: Option<UnixMillis>,
}

/// The summary of an ExternalSecret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalSecretSummary {
    /// `status.conditions`.
    pub conditions: Vec<ConditionView>,
    /// The main store (`spec.secretStoreRef`); `None` when every entry names its own.
    pub store: Option<StoreRefRow>,
    /// The Secret it writes.
    pub target_secret: String,
    /// The expected refresh interval: `spec.refreshInterval`, or the ESO default of one
    /// hour when absent; `None` when there is no periodic refresh (`0`).
    pub refresh_interval_ms: Option<DurationMillis>,
    /// `status.refreshTime`, the last successful sync; `None` shows "never".
    pub refresh_time: Option<UnixMillis>,
    /// `spec.data[].secretKey`: the keys it writes.
    pub data_keys: Vec<String>,
    /// `spec.dataFrom` is present.
    pub has_data_from: bool,
    /// `spec.target.template` is present (its body is never read).
    pub has_template: bool,
    /// The Pods of its namespace that reference the Secret it writes, as the core holds
    /// them: at most [`MAX_CONSUMERS`] names, sorted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub consumers: Vec<String>,
    /// How many Pods reference that Secret in all (`consumers` keeps the first ones).
    #[serde(default)]
    pub consumer_count: u32,
}

/// Most Pods an ExternalSecret summary names ([`ExternalSecretSummary::consumers`]), and most
/// ExternalSecrets the one of a store does ([`StoreSummary::readers`]).
pub const MAX_CONSUMERS: usize = 20;

/// The summary of a SecretStore or ClusterSecretStore.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreSummary {
    /// `status.conditions`.
    pub conditions: Vec<ConditionView>,
    /// Name of the provider (`aws`, `vault`); its configuration is never read.
    pub provider: Option<String>,
    /// The ExternalSecrets that read from it, as the core holds them: at most
    /// [`MAX_CONSUMERS`], sorted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub readers: Vec<ObjectKey>,
    /// How many read from it in all (`readers` keeps the first ones).
    #[serde(default)]
    pub reader_count: u32,
}

/// The keys of a Secret or a ConfigMap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeysSummary {
    /// Key names read from `managedFields`.
    pub keys: KeyList,
}

/// Key names of a Secret or a ConfigMap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "keys", content = "names", rename_all = "snake_case")]
pub enum KeyList {
    /// The key names, sorted.
    Known(Vec<String>),
    /// `managedFields` gives no key name.
    Unknown,
}

/// `type` of an Event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetailEventType {
    /// `Normal`.
    Normal,
    /// `Warning`.
    Warning,
    /// Any other value.
    Other(String),
}

/// One Event of the "Événements" tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetailEvent {
    /// `type`.
    pub event_type: DetailEventType,
    /// `reason`, a Kubernetes word.
    pub reason: Option<String>,
    /// `message`, sanitized.
    pub message: Option<String>,
    /// `count`.
    pub count: u32,
    /// First time seen.
    pub first_at: Option<UnixMillis>,
    /// Last time seen.
    pub last_at: Option<UnixMillis>,
}

// ------------------------------------------------------------------ YAML

/// The read-only YAML text of an object, ready to show.
///
/// Built by the core from one GET: no annotation outside the allowlist, never
/// `last-applied-configuration` nor `managedFields`, and every string cleaned by
/// [`crate::text::display_safe`]. A Secret's YAML holds its data in base64 when the
/// account may read it (one full GET). It is never stored, and never given to the
/// assistant. Its `Debug` form shows its length only, so that a log line never carries
/// the text.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct YamlText(String);

impl YamlText {
    /// Wraps a text built by the core.
    pub fn new(text: String) -> Self {
        YamlText(text)
    }

    /// The text.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The length of the text in bytes.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether the text is empty.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for YamlText {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "YamlText({} bytes)", self.0.len())
    }
}

// ------------------------------------------------------------------ logs

/// The container a log session reads.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LogTarget {
    /// The Pod, or the workload whose Pods are read ([`reads_pod_logs`]).
    pub object: ObjectKey,
    /// The container name.
    pub container: String,
    /// The previous instance of the container (`--previous`).
    pub previous: bool,
}

/// One log line.
///
/// Its `Debug` form shows the sequence number, time and length only: log text never
/// reaches a log file.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogLine {
    /// Number of the line in its session, from 1, without gaps except for the lines
    /// dropped by a full buffer (see [`crate::Event::LogLines`]).
    pub seq: u64,
    /// The timestamp the kubelet wrote (`timestamps=true`), `None` when it could not be
    /// read.
    pub at: Option<UnixMillis>,
    /// The text, cleaned by [`crate::text::log_safe`].
    pub text: String,
    /// The line was longer than [`MAX_LOG_LINE_BYTES`] and was cut.
    pub truncated: bool,
    /// The name of the Pod it comes from, in a session on a workload; `None` in a
    /// session on one Pod.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pod: Option<String>,
}

impl fmt::Debug for LogLine {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LogLine")
            .field("seq", &self.seq)
            .field("at", &self.at)
            .field("bytes", &self.text.len())
            .field("truncated", &self.truncated)
            .finish()
    }
}

/// The state of a log session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum LogState {
    /// The request is on its way ("Connexion au flux…").
    Connecting,
    /// The container has not started yet; the host asks again every few seconds.
    WaitingToStart {
        /// The waiting reason of the server (`ContainerCreating`,
        /// `CreateContainerConfigError`), when it gave one.
        reason: Option<String>,
    },
    /// The workload has no Pod now (none started yet, or scaled to zero): the host
    /// reads the first one that comes.
    NoPod,
    /// Lines arrive (with `follow`, new lines keep coming); on a workload, those of one
    /// Pod at least.
    Streaming,
    /// The user paused the stream (`PauseLogs`); `ResumeLogs` goes on after the last
    /// line received.
    Paused {
        /// Time of the last line received.
        last_at: Option<UnixMillis>,
    },
    /// The stream ended: the container stopped, or a stream without `follow` sent
    /// everything.
    Ended,
    /// The stream was cut (network, timeout, connection lost): "Reprendre"
    /// (`ResumeLogs`) goes on from the time of the cut (`sinceTime`).
    Cut {
        /// Time of the last line received before the cut.
        at: Option<UnixMillis>,
        /// What cut it (`watch.unreachable`, `read.failed`).
        code: Code,
        /// What the cluster answered, when it did: its HTTP status and its sentence.
        #[serde(default, skip_serializing_if = "Params::is_empty")]
        params: Params,
    },
    /// The logs cannot be read: 403 (`rbac.forbidden` with the verb `get` and the
    /// resource `pods/log`), no previous container (`logs.no_previous_container`),
    /// no connection (`detail.offline`), the Pod is gone (`detail.not_found`), or another
    /// answer (`read.failed`, with its HTTP status and the sentence of the cluster).
    Failed {
        /// The code.
        code: Code,
        /// Its parameters.
        params: Params,
    },
}

/// How the Pods of a workload are read, in a session on that workload.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LogPods {
    /// Pods of the workload now.
    pub total: u32,
    /// Those the session reads, or read to their end.
    pub read: u32,
    /// Those not read because [`MAX_LOG_STREAMS`] streams are open.
    pub over_limit: u32,
    /// Those whose container has not started.
    pub waiting: u32,
    /// Those whose stream was cut (`ResumeLogs` opens it again).
    pub cut: u32,
    /// Those whose logs could not be read, while others are.
    pub unreadable: u32,
    /// The Pods that came or went lately, since the session started.
    pub change: Option<LogPodsChange>,
}

/// Pods that joined or left a session on a workload (a rollout, a scale), those less
/// than a minute apart together.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LogPodsChange {
    /// When the last of them was seen.
    pub at: UnixMillis,
    /// The names of the Pods that joined.
    pub joined: Vec<String>,
    /// The names of the Pods that left (the lines already read stay).
    pub left: Vec<String>,
}

/// A bounded buffer of log lines: at most [`LOG_RING_MAX_LINES`] lines and
/// [`LOG_RING_MAX_BYTES`] bytes of text by default; the oldest lines go first.
///
/// The host keeps the lines not yet delivered in one, and a UI can keep the lines it
/// shows in another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogRing {
    lines: VecDeque<LogLine>,
    bytes: usize,
    max_lines: usize,
    max_bytes: usize,
    dropped: u64,
}

impl Default for LogRing {
    fn default() -> Self {
        LogRing::new()
    }
}

impl LogRing {
    /// An empty buffer with the default caps.
    pub fn new() -> Self {
        LogRing::with_caps(LOG_RING_MAX_LINES, LOG_RING_MAX_BYTES)
    }

    /// An empty buffer with other caps (tests); each cap is at least 1.
    pub fn with_caps(max_lines: usize, max_bytes: usize) -> Self {
        LogRing {
            lines: VecDeque::new(),
            bytes: 0,
            max_lines: max_lines.max(1),
            max_bytes: max_bytes.max(1),
            dropped: 0,
        }
    }

    /// Adds a line at the end, then drops the oldest lines until both caps hold (the
    /// newest line always stays). Returns how many lines were dropped.
    pub fn push(&mut self, line: LogLine) -> usize {
        self.bytes += line.text.len();
        self.lines.push_back(line);
        let mut dropped = 0;
        while self.lines.len() > 1
            && (self.lines.len() > self.max_lines || self.bytes > self.max_bytes)
        {
            if let Some(old) = self.lines.pop_front() {
                self.bytes -= old.text.len();
                dropped += 1;
            }
        }
        self.dropped += dropped as u64;
        dropped
    }

    /// An empty buffer with the caps of this one.
    pub fn emptied(&self) -> LogRing {
        LogRing::with_caps(self.max_lines, self.max_bytes)
    }

    /// The line at `index`, the oldest being 0.
    pub fn get(&self, index: usize) -> Option<&LogLine> {
        self.lines.get(index)
    }

    /// Takes up to `count` of the oldest lines out of the buffer.
    pub fn take_front(&mut self, count: usize) -> Vec<LogLine> {
        let count = count.min(self.lines.len());
        let taken: Vec<LogLine> = self.lines.drain(..count).collect();
        self.bytes -= taken.iter().map(|line| line.text.len()).sum::<usize>();
        taken
    }

    /// Takes the lines from `index` on out of the buffer, oldest first (a UI puts them
    /// back after lines that belong before them).
    pub fn take_back(&mut self, index: usize) -> Vec<LogLine> {
        let taken: Vec<LogLine> = self.lines.split_off(index.min(self.lines.len())).into();
        self.bytes -= taken.iter().map(|line| line.text.len()).sum::<usize>();
        taken
    }

    /// The lines, oldest first.
    pub fn iter(&self) -> impl Iterator<Item = &LogLine> {
        self.lines.iter()
    }

    /// Number of lines held.
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// Whether no line is held.
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// Bytes of text held.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Lines dropped by the caps since the buffer was made.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Empties the buffer (the dropped count stays).
    pub fn clear(&mut self) {
        self.lines.clear();
        self.bytes = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(seq: u64, text: &str) -> LogLine {
        LogLine {
            seq,
            at: None,
            text: text.to_string(),
            truncated: false,
            pod: None,
        }
    }

    #[test]
    fn the_ring_keeps_the_newest_lines_under_both_caps() {
        let mut ring = LogRing::with_caps(3, 1_000);
        for seq in 1..=5 {
            ring.push(line(seq, "ab"));
        }
        let kept: Vec<u64> = ring.iter().map(|line| line.seq).collect();
        assert_eq!(kept, [3, 4, 5]);
        assert_eq!(ring.dropped(), 2);
        assert_eq!(ring.bytes(), 6);

        let mut by_bytes = LogRing::with_caps(100, 10);
        by_bytes.push(line(1, "12345"));
        by_bytes.push(line(2, "12345"));
        assert_eq!(by_bytes.push(line(3, "123")), 1);
        assert_eq!(by_bytes.bytes(), 8);
        // A line larger than the byte cap alone still stays.
        by_bytes.push(line(4, "0123456789abc"));
        assert_eq!(by_bytes.len(), 1);
    }

    #[test]
    fn the_default_caps_are_the_plan_ones() {
        let mut ring = LogRing::new();
        for seq in 1..=10_050 {
            ring.push(line(seq, "x"));
        }
        assert_eq!(ring.len(), LOG_RING_MAX_LINES);
        assert_eq!(ring.iter().next().map(|line| line.seq), Some(51));
        assert_eq!(ring.get(0).map(|line| line.seq), Some(51));
        assert_eq!(ring.emptied().len(), 0);
        let taken = ring.take_front(10);
        assert_eq!(taken.len(), 10);
        assert_eq!(ring.bytes(), LOG_RING_MAX_LINES - 10);
        let taken = ring.take_back(LOG_RING_MAX_LINES - 15);
        assert_eq!(taken.len(), 5);
        assert_eq!(taken.last().map(|line| line.seq), Some(10_050));
        assert_eq!(ring.bytes(), LOG_RING_MAX_LINES - 15);
    }

    #[test]
    fn debug_forms_never_show_text() {
        let yaml = YamlText::new("password: hunter2".to_string());
        assert_eq!(format!("{yaml:?}"), "YamlText(17 bytes)");
        let line = line(4, "token=abc");
        assert!(!format!("{line:?}").contains("abc"));
    }

    #[test]
    fn tabs_follow_the_kind() {
        assert_eq!(
            DetailTab::for_kind(Kind::Pod),
            [
                DetailTab::Overview,
                DetailTab::Why,
                DetailTab::Events,
                DetailTab::Logs,
                DetailTab::Files,
                DetailTab::Yaml
            ]
        );
        assert_eq!(
            DetailTab::for_kind(Kind::Secret),
            [DetailTab::Overview, DetailTab::Events, DetailTab::Yaml]
        );
        assert!(DetailTab::for_kind(Kind::ExternalSecret).contains(&DetailTab::Why));
        // Of the generic kinds, only Applications, Certificates, Services, Ingresses, HTTPRoutes,
        // autoscalers and the objects of KEDA have a Why tab.
        let resource = |group: &str, plural: &str| {
            Kind::Resource(crate::resources::ResourceId::of(group, plural))
        };
        assert!(!DetailTab::for_kind(resource("apps", "deployments")).contains(&DetailTab::Why));
        assert!(
            DetailTab::for_kind(resource("argoproj.io", "applications")).contains(&DetailTab::Why)
        );
        // What it deploys and what it deployed: an Application only.
        assert_eq!(
            DetailTab::for_object(resource("argoproj.io", "applications"), false),
            [
                DetailTab::Overview,
                DetailTab::Resources,
                DetailTab::History,
                DetailTab::Events,
                DetailTab::Yaml
            ]
        );
        assert_eq!(
            DetailTab::for_object(resource("argoproj.io", "applicationsets"), false),
            [
                DetailTab::Overview,
                DetailTab::Applications,
                DetailTab::Events,
                DetailTab::Yaml
            ]
        );
        assert_eq!(
            DetailTab::for_object(resource("argoproj.io", "rollouts"), false),
            [
                DetailTab::Overview,
                DetailTab::Analyses,
                DetailTab::Events,
                DetailTab::Logs,
                DetailTab::Yaml
            ]
        );
        assert!(
            DetailTab::for_kind(resource("cert-manager.io", "certificates"))
                .contains(&DetailTab::Why)
        );
        for way in [
            crate::reach::services(),
            crate::reach::ingresses(),
            crate::reach::http_routes(),
        ] {
            assert!(
                DetailTab::for_object(Kind::Resource(way), false).contains(&DetailTab::Why),
                "the way of a request, broken or not"
            );
        }
        for road in [
            crate::scaling::autoscalers(),
            crate::scaling::scaled_objects(),
            crate::scaling::scaled_jobs(),
        ] {
            assert!(
                DetailTab::for_object(Kind::Resource(road), false).contains(&DetailTab::Why),
                "the road of a scale-up, blocked or not"
            );
        }
        // The logs of a workload are those of its Pods.
        for (group, plural) in LOG_WORKLOADS {
            assert!(DetailTab::for_kind(resource(group, plural)).contains(&DetailTab::Logs));
        }
        for (group, plural) in [("batch", "cronjobs"), ("example.com", "deployments")] {
            assert!(!DetailTab::for_kind(resource(group, plural)).contains(&DetailTab::Logs));
        }
        // A scanner speaks of what makes Pods; whether there is one is not known here.
        for kind in [
            Kind::Pod,
            resource("apps", "deployments"),
            resource("batch", "cronjobs"),
        ] {
            assert!(DetailTab::has_scans(kind));
            assert!(!DetailTab::for_kind(kind).contains(&DetailTab::Scans));
        }
        assert!(!DetailTab::has_scans(Kind::Secret));
        assert!(!DetailTab::has_scans(resource(
            "example.com",
            "deployments"
        )));
        // Only while the object fails.
        assert_eq!(
            DetailTab::for_deleted(resource("", "persistentvolumeclaims")),
            vec![
                DetailTab::Overview,
                DetailTab::Why,
                DetailTab::Events,
                DetailTab::Yaml
            ],
            "whatever the kind"
        );
        assert_eq!(
            DetailTab::for_deleted(Kind::Pod),
            DetailTab::for_kind(Kind::Pod)
        );
        assert_eq!(
            DetailTab::for_object(Kind::Pod, false),
            [
                DetailTab::Overview,
                DetailTab::Events,
                DetailTab::Logs,
                DetailTab::Files,
                DetailTab::Yaml
            ]
        );
        assert_eq!(
            DetailTab::for_object(Kind::Pod, true),
            DetailTab::for_kind(Kind::Pod)
        );
        assert_eq!(
            DetailTab::for_object(Kind::Secret, true),
            DetailTab::for_kind(Kind::Secret)
        );
    }

    #[test]
    fn views_round_trip_in_json() {
        let state = LogState::Cut {
            at: Some(5),
            code: Code::WatchUnreachable,
            params: Params::new(),
        };
        let json = serde_json::to_string(&state).unwrap_or_default();
        assert_eq!(json, r#"{"state":"cut","at":5,"code":"watch.unreachable"}"#);
        let keys = KeyList::Known(vec!["username".to_string()]);
        let json = serde_json::to_string(&keys).unwrap_or_default();
        assert_eq!(json, r#"{"keys":"known","names":["username"]}"#);
        let back: KeyList = serde_json::from_str(&json).unwrap_or(KeyList::Unknown);
        assert_eq!(back, keys);
    }
}
