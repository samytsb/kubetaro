//! The compact Pod.
//!
//! A Pod is reduced at deserialization to the fields below. Never kept: env literal
//! `value`s, the rest of the spec, probes, annotations outside the allowlist. Kept for
//! the detail: the image and the declared ports of each container. Kept for the free
//! room of the Overview: the sum of the requests.

use kd_api::UnixMillis;
use serde::{Deserialize, Serialize};

use super::condition::{Condition, find_condition};
use super::interner::Sym;
use super::meta::Meta;
use super::text::RawMessage;

/// `status.phase`. Unknown values are kept in `Other`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PodPhase {
    /// `Pending`.
    Pending,
    /// `Running`.
    Running,
    /// `Succeeded`.
    Succeeded,
    /// `Failed`.
    Failed,
    /// `Unknown`.
    Unknown,
    /// Any other value.
    #[serde(untagged)]
    Other(Sym),
}

impl PodPhase {
    /// The phase as Kubernetes writes it.
    pub fn as_str(&self) -> &str {
        match self {
            PodPhase::Pending => "Pending",
            PodPhase::Running => "Running",
            PodPhase::Succeeded => "Succeeded",
            PodPhase::Failed => "Failed",
            PodPhase::Unknown => "Unknown",
            PodPhase::Other(text) => text.as_str(),
        }
    }

    /// `Succeeded` or `Failed`.
    pub fn is_terminal(&self) -> bool {
        matches!(self, PodPhase::Succeeded | PodPhase::Failed)
    }
}

/// What a reference points to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RefKind {
    /// A Secret.
    #[default]
    Secret,
    /// A ConfigMap.
    ConfigMap,
}

/// `env[].valueFrom.secretKeyRef` or `env[].valueFrom.configMapKeyRef`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EnvKeyRef {
    /// Secret or ConfigMap.
    pub kind: RefKind,
    /// Name of the Secret or ConfigMap.
    pub name: Sym,
    /// Key read.
    pub key: Sym,
    /// `optional: true`.
    pub optional: bool,
}

/// `envFrom[].secretRef` or `envFrom[].configMapRef`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EnvFromRef {
    /// Secret or ConfigMap.
    pub kind: RefKind,
    /// Name of the Secret or ConfigMap.
    pub name: Sym,
    /// `optional: true`.
    pub optional: bool,
}

/// A `secret` or `configMap` volume, or one source of a `projected` volume.
/// A projected volume with two sources gives two `VolumeRef`s with the same `volume`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct VolumeRef {
    /// Name of the volume in the Pod spec.
    pub volume: Sym,
    /// Secret or ConfigMap.
    pub kind: RefKind,
    /// Name of the Secret (`secretName`) or ConfigMap (`name`).
    pub name: Sym,
    /// `items[].key`; empty when the whole object is mounted.
    pub items: Vec<Sym>,
    /// `optional: true`.
    pub optional: bool,
    /// The reference comes from a `projected` volume.
    pub projected: bool,
}

/// The references of one container of the spec (regular, init or ephemeral).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ContainerSpec {
    /// Container name.
    pub name: Sym,
    /// `restartPolicy` of an init container (`Always` makes it a sidecar).
    pub restart_policy: Option<Sym>,
    /// `env[].valueFrom.secretKeyRef` and `configMapKeyRef`. Literal `value`s are never kept.
    pub env_key_refs: Vec<EnvKeyRef>,
    /// `envFrom[]`.
    pub env_from: Vec<EnvFromRef>,
    /// `image` (`nginx:1.27`), for the groups of the generic browser.
    pub image: Option<Sym>,
    /// `ports[]`, in spec order (the Forward buttons of the detail).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ports: Vec<ContainerPort>,
}

/// One `ports[]` entry of a container.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ContainerPort {
    /// `name` (`http`).
    pub name: Option<Sym>,
    /// `containerPort` (1 to 65535).
    pub port: u16,
    /// `protocol` (`TCP` when absent).
    pub protocol: Option<Sym>,
}

impl ContainerSpec {
    /// An init container with `restartPolicy: Always` (a sidecar).
    pub fn is_restartable_init(&self) -> bool {
        self.restart_policy.as_deref() == Some("Always")
    }
}

/// `state` of a container status.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainerState {
    /// `state.waiting`.
    Waiting {
        /// `state.waiting.reason`.
        #[serde(default)]
        reason: Option<Sym>,
        /// `state.waiting.message`, sanitized (the kubelet message of the chain).
        #[serde(default)]
        message: Option<RawMessage>,
    },
    /// `state.running`.
    Running,
    /// `state.terminated`.
    Terminated {
        /// `state.terminated.reason`.
        #[serde(default)]
        reason: Option<Sym>,
        /// `state.terminated.exitCode`.
        #[serde(default)]
        exit_code: i32,
        /// `state.terminated.signal`.
        #[serde(default)]
        signal: i32,
    },
    /// No state reported.
    #[default]
    Unknown,
}

/// `lastState.terminated` of a container status.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LastTerminated {
    /// `lastState.terminated.reason`.
    pub reason: Option<Sym>,
    /// `lastState.terminated.exitCode`.
    pub exit_code: i32,
    /// `lastState.terminated.finishedAt`.
    pub finished_at: Option<UnixMillis>,
}

/// One entry of `containerStatuses` or `initContainerStatuses`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ContainerStatus {
    /// Container name.
    pub name: Sym,
    /// `ready`.
    pub ready: bool,
    /// `started`.
    pub started: Option<bool>,
    /// `restartCount`.
    pub restart_count: u32,
    /// `state`.
    pub state: ContainerState,
    /// `lastState.terminated`.
    pub last_terminated: Option<LastTerminated>,
}

/// What a Pod asks for, added up as the scheduler does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PodRequests {
    /// Thousandths of a core.
    pub cpu_milli: u32,
    /// MiB of memory.
    pub memory_mib: u32,
}

/// The compact Pod.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Pod {
    /// Metadata.
    pub meta: Meta,
    /// `spec.nodeName`.
    pub node_name: Option<Sym>,
    /// `spec.containers`.
    pub containers: Vec<ContainerSpec>,
    /// `spec.initContainers`.
    pub init_containers: Vec<ContainerSpec>,
    /// `spec.ephemeralContainers`.
    pub ephemeral_containers: Vec<ContainerSpec>,
    /// `spec.volumes` that reference a Secret or a ConfigMap.
    pub volumes: Vec<VolumeRef>,
    /// `spec.imagePullSecrets[].name`.
    pub image_pull_secrets: Vec<Sym>,
    /// `spec.serviceAccountName` (the generic browser links a ServiceAccount to its
    /// Pods).
    pub service_account: Option<Sym>,
    /// `spec.volumes[].persistentVolumeClaim.claimName`, in the order of the volumes.
    pub pvc_claims: Vec<Sym>,
    /// `status.phase`.
    pub phase: Option<PodPhase>,
    /// `status.reason` (for example `Evicted`, `NodeLost`).
    pub reason: Option<Sym>,
    /// `status.conditions`; messages are kept only for conditions that are not `True`.
    pub conditions: Vec<Condition>,
    /// `status.containerStatuses`.
    pub container_statuses: Vec<ContainerStatus>,
    /// `status.initContainerStatuses`.
    pub init_container_statuses: Vec<ContainerStatus>,
    /// The CPU and memory requests of the whole Pod; `None` when it asks for nothing, and
    /// for a Pod of a snapshot written before this field.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requests: Option<PodRequests>,
}

impl Pod {
    /// The condition of a type (`Ready`, `Initialized`).
    pub fn condition(&self, condition_type: &str) -> Option<&Condition> {
        find_condition(&self.conditions, condition_type)
    }

    /// Whether the `Ready` condition is `True`.
    pub fn is_ready(&self) -> bool {
        self.condition("Ready")
            .is_some_and(|condition| condition.is_true("Ready"))
    }

    /// Every container spec: init, regular, then ephemeral.
    pub fn all_containers(&self) -> impl Iterator<Item = &ContainerSpec> {
        self.init_containers
            .iter()
            .chain(self.containers.iter())
            .chain(self.ephemeral_containers.iter())
    }
}
