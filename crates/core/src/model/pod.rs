//! The compact Pod.
//!
//! A Pod is reduced at deserialization to the fields below. Never kept: env literal
//! `value`s, the rest of the spec, probes, annotations outside the allowlist. Kept for
//! the detail: the image, the declared ports, the requests and the limits of each
//! container. Kept for the free room of the Overview: the sum of the requests.

use kd_api::UnixMillis;
use kd_api::usage::{Meter, Meters};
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
    /// `resources`: the CPU and memory it asks for and may take.
    #[serde(skip_serializing_if = "ContainerResources::is_empty")]
    pub resources: ContainerResources,
}

/// The CPU and memory of `resources` of a container. `None`: not written, or not
/// understood. A limit of 0 is no limit, as for the kubelet. While a new size of the Pod is not
/// applied, the limits are those the container runs with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ContainerResources {
    /// `requests.cpu`, in thousandths of a core.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu_request: Option<u32>,
    /// `limits.cpu`, in thousandths of a core.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu_limit: Option<u32>,
    /// `requests.memory`, in MiB.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_request: Option<u32>,
    /// `limits.memory`, in MiB.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_limit: Option<u32>,
}

impl ContainerResources {
    /// Whether nothing is written.
    pub fn is_empty(&self) -> bool {
        *self == ContainerResources::default()
    }

    /// The same numbers for the UI; what is used is not known here.
    pub fn meters(&self) -> Meters {
        let meter = |request, limit| Meter {
            used: None,
            request,
            limit,
        };
        Meters {
            cpu: meter(self.cpu_request, self.cpu_limit),
            memory: meter(self.memory_request, self.memory_limit),
        }
    }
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

/// One entry of `containerStatuses`, `initContainerStatuses` or `ephemeralContainerStatuses`.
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
    /// `status.message`, sanitized: why a Pod was evicted or refused by its Node.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<RawMessage>,
    /// `status.conditions`, without the messages of the good `True` ones.
    pub conditions: Vec<Condition>,
    /// `status.containerStatuses`.
    pub container_statuses: Vec<ContainerStatus>,
    /// `status.initContainerStatuses`.
    pub init_container_statuses: Vec<ContainerStatus>,
    /// `status.ephemeralContainerStatuses`. They say nothing of the health of the Pod: no rule
    /// of a chain nor of an issue reads them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ephemeral_container_statuses: Vec<ContainerStatus>,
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

    /// What the Pod asks for and may take. The requests are those the scheduler adds up;
    /// the limit is the sum of the containers that run together (the sidecars too), and
    /// there is none when one of them has none.
    pub fn meters(&self) -> Meters {
        let limit = |of: fn(&ContainerResources) -> Option<u32>| {
            let mut running = self
                .containers
                .iter()
                .chain(
                    self.init_containers
                        .iter()
                        .filter(|container| container.is_restartable_init()),
                )
                .map(|container| of(&container.resources))
                .peekable();
            running.peek()?;
            running.try_fold(0u32, |sum, own| Some(sum.saturating_add(own?)))
        };
        let asked = |of: fn(&PodRequests) -> u32| {
            self.requests
                .as_ref()
                .map(of)
                .filter(|request| *request > 0)
        };
        Meters {
            cpu: Meter {
                used: None,
                request: asked(|requests| requests.cpu_milli),
                limit: limit(|resources| resources.cpu_limit),
            },
            memory: Meter {
                used: None,
                request: asked(|requests| requests.memory_mib),
                limit: limit(|resources| resources.memory_limit),
            },
        }
    }

    /// Whether the Pod ended: it uses nothing and asks for nothing any more.
    pub fn has_ended(&self) -> bool {
        matches!(self.phase, Some(PodPhase::Succeeded | PodPhase::Failed))
    }

    /// Whether it asks for the same as `other`, each container too.
    pub fn has_same_size(&self, other: &Pod) -> bool {
        self.requests == other.requests
            && self
                .all_containers()
                .map(|container| container.resources)
                .eq(other.all_containers().map(|container| container.resources))
    }

    /// Every container spec: init, regular, then ephemeral.
    pub fn all_containers(&self) -> impl Iterator<Item = &ContainerSpec> {
        self.init_containers
            .iter()
            .chain(self.containers.iter())
            .chain(self.ephemeral_containers.iter())
    }
}
