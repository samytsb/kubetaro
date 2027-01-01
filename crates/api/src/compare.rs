//! The page "Compare": two namespaces side by side, of the open cluster or of the open one and
//! another (S1 to S10 of `docs/behaviour.md`).
//!
//! # What the UI sends and receives
//!
//! Every [`CompareRequest`] goes inside [`crate::Command::Compare`], and every answer is a whole
//! [`CompareReport`] inside [`crate::Event::CompareUpdated`]:
//! - [`CompareRequest::Ask`] opens the page or picks another side. Two namespaces of the open
//!   cluster are read at once. Another cluster is **not contacted**: the report only says how it
//!   would be reached ([`OtherCluster::Ask`]);
//! - [`CompareRequest::Read`] reads the other cluster once, beside the open one. An exec plugin
//!   that was never approved waits for [`CompareRequest::Approve`], as when a context is opened;
//! - [`CompareRequest::Refresh`] reads both sides again;
//! - [`CompareRequest::Stop`] gives up on the other cluster, [`CompareRequest::Leave`] closes the
//!   page.
//!
//! # What an answer is
//!
//! Facts, never a judgement: no side is said to be right. A value that somebody typed (a
//! variable, an argument, an annotation, a key of a ConfigMap) never leaves the core: it is
//! [`ComparedValue::Hidden`]. The content of a Secret is not even read.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::connection::{ConnectionFailure, ConnectionState, PluginApprovalRequest};
use crate::key::ObjectKey;
use crate::time::UnixMillis;
pub use crate::upgrade::GapWhy;

/// The most objects of one list of the answer; the totals count them all.
pub const COMPARE_MAX_OBJECTS: usize = 500;

/// The most lines of one object; [`ComparedObject::more`] counts the others.
pub const COMPARE_MAX_LINES: usize = 200;

/// The most characters of a value shown.
pub const COMPARE_MAX_TEXT: usize = 300;

/// The side on the right: the one on the left is a namespace of the open cluster.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct ComparedPlace {
    /// Its context. `None`: the open cluster.
    pub context: Option<String>,
    /// Its namespace.
    pub namespace: String,
}

/// What the page asks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompareRequest {
    /// These two sides.
    Ask {
        /// The namespace of the open cluster.
        left: String,
        /// The other side.
        right: ComparedPlace,
    },
    /// Read the other cluster, on a click of the user.
    Read {
        /// The namespace to read there.
        namespace: String,
    },
    /// Read both sides again.
    Refresh,
    /// The exec plugin of the other cluster may run.
    Approve {
        /// The fingerprint of the request.
        fingerprint: String,
    },
    /// It may not.
    Reject {
        /// The fingerprint of the request.
        fingerprint: String,
    },
    /// Give up on the other cluster: its plugin stops, and its connection closes.
    Stop,
    /// The page is closed: what is being read stops. Never stale.
    Leave,
}

/// One of the two sides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    /// The open cluster.
    Left,
    /// The other one.
    Right,
}

impl Side {
    /// Both, from left to right.
    pub const BOTH: [Side; 2] = [Side::Left, Side::Right];
}

/// The kinds the page compares, in the order it shows them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparedKind {
    /// Deployments.
    Deployment,
    /// StatefulSets.
    StatefulSet,
    /// DaemonSets.
    DaemonSet,
    /// CronJobs.
    CronJob,
    /// Ingresses.
    Ingress,
    /// Services.
    Service,
    /// ConfigMaps.
    ConfigMap,
    /// Secrets, by name and type.
    Secret,
    /// ExternalSecrets.
    ExternalSecret,
    /// The releases of Helm.
    Release,
}

impl ComparedKind {
    /// Every kind.
    pub const ALL: [ComparedKind; 10] = [
        ComparedKind::Deployment,
        ComparedKind::StatefulSet,
        ComparedKind::DaemonSet,
        ComparedKind::CronJob,
        ComparedKind::Ingress,
        ComparedKind::Service,
        ComparedKind::ConfigMap,
        ComparedKind::Secret,
        ComparedKind::ExternalSecret,
        ComparedKind::Release,
    ];

    /// The name Kubernetes gives it. A release of Helm has none: the UI words it.
    pub fn name(self) -> &'static str {
        match self {
            ComparedKind::Deployment => "Deployment",
            ComparedKind::StatefulSet => "StatefulSet",
            ComparedKind::DaemonSet => "DaemonSet",
            ComparedKind::CronJob => "CronJob",
            ComparedKind::Ingress => "Ingress",
            ComparedKind::Service => "Service",
            ComparedKind::ConfigMap => "ConfigMap",
            ComparedKind::Secret => "Secret",
            ComparedKind::ExternalSecret => "ExternalSecret",
            ComparedKind::Release => "Helm",
        }
    }
}

/// What a difference is about: the page can hide each of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompareGroup {
    /// The images and the charts.
    Versions,
    /// The number of Pods.
    Replicas,
    /// The CPU and the memory asked for.
    Resources,
    /// The variables, the arguments, the ConfigMaps, the Secrets.
    Configuration,
    /// The volumes.
    Volumes,
    /// The ports, the hosts, the paths.
    Network,
    /// Everything else.
    Other,
}

impl CompareGroup {
    /// Every group, in the order of the page.
    pub const ALL: [CompareGroup; 7] = [
        CompareGroup::Versions,
        CompareGroup::Replicas,
        CompareGroup::Resources,
        CompareGroup::Configuration,
        CompareGroup::Volumes,
        CompareGroup::Network,
        CompareGroup::Other,
    ];

    /// Its name in the preferences.
    pub fn id(self) -> &'static str {
        match self {
            CompareGroup::Versions => "versions",
            CompareGroup::Replicas => "replicas",
            CompareGroup::Resources => "resources",
            CompareGroup::Configuration => "configuration",
            CompareGroup::Volumes => "volumes",
            CompareGroup::Network => "network",
            CompareGroup::Other => "other",
        }
    }

    /// The group of an [`CompareGroup::id`].
    pub fn of_id(id: &str) -> Option<CompareGroup> {
        CompareGroup::ALL.into_iter().find(|own| own.id() == id)
    }
}

/// What a line is about, in the order of the lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparedField {
    /// The image of a container.
    Image,
    /// The version of the chart named by [`ComparedLine::name`].
    Chart,
    /// The number of Pods, or the bounds of the HorizontalPodAutoscaler.
    Replicas,
    /// The CPU a container asks for.
    CpuRequest,
    /// The memory a container asks for.
    MemoryRequest,
    /// Its limit of CPU.
    CpuLimit,
    /// Its limit of memory.
    MemoryLimit,
    /// Another resource: [`ComparedLine::name`] is its path.
    Resource,
    /// The type of a Secret.
    SecretType,
    /// The store of an ExternalSecret.
    Store,
    /// What an ExternalSecret reads for the key [`ComparedLine::name`].
    RemoteKey,
    /// A variable of a container.
    Variable,
    /// A ConfigMap or a Secret whose keys are all variables of a container.
    VariablesFrom,
    /// The command of a container.
    Command,
    /// The arguments of a container.
    Arguments,
    /// A key of a ConfigMap.
    Key,
    /// A volume of the Pods.
    Volume,
    /// The size of a volume a StatefulSet asks for.
    VolumeSize,
    /// Where a container mounts a volume.
    Mount,
    /// Another part of a volume: [`ComparedLine::name`] is its path.
    VolumePath,
    /// The hosts of an Ingress.
    Hosts,
    /// Where an Ingress sends a path.
    Route,
    /// The certificate of an Ingress, or of its host [`ComparedLine::name`].
    Certificates,
    /// The class of an Ingress.
    IngressClass,
    /// The type of a Service.
    ServiceType,
    /// A port.
    Port,
    /// The labels of the Pods a Service picks.
    Selector,
    /// Another part of the network: [`ComparedLine::name`] is its path.
    NetworkPath,
    /// A whole container that is on one side only.
    Container,
    /// The list of the Pod a container is in: `containers` or `initContainers`.
    ContainerList,
    /// When a CronJob runs.
    Schedule,
    /// Another field: [`ComparedLine::name`] is its path.
    Path,
    /// A label of the object.
    Label,
    /// A label of its Pods.
    PodLabel,
    /// An annotation of the object.
    Annotation,
    /// An annotation of its Pods.
    PodAnnotation,
}

impl ComparedField {
    /// The group it is in.
    pub fn group(self) -> CompareGroup {
        use ComparedField as F;
        match self {
            F::Image | F::Chart => CompareGroup::Versions,
            F::Replicas => CompareGroup::Replicas,
            F::CpuRequest | F::MemoryRequest | F::CpuLimit | F::MemoryLimit | F::Resource => {
                CompareGroup::Resources
            }
            F::SecretType
            | F::Store
            | F::RemoteKey
            | F::Variable
            | F::VariablesFrom
            | F::Command
            | F::Arguments
            | F::Key => CompareGroup::Configuration,
            F::Volume | F::VolumeSize | F::Mount | F::VolumePath => CompareGroup::Volumes,
            F::Hosts
            | F::Route
            | F::Certificates
            | F::IngressClass
            | F::ServiceType
            | F::Port
            | F::Selector
            | F::NetworkPath => CompareGroup::Network,
            F::Container
            | F::ContainerList
            | F::Schedule
            | F::Path
            | F::Label
            | F::PodLabel
            | F::Annotation
            | F::PodAnnotation => CompareGroup::Other,
        }
    }
}

/// What one side has.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparedValue {
    /// Nothing.
    Absent,
    /// Something, whose value is not shown: the other side has nothing.
    Present,
    /// A value that is not shown: the other side has another one.
    Hidden,
    /// A name, a number, a quantity, a host.
    Text(String),
    /// The bounds of a HorizontalPodAutoscaler.
    Range {
        /// The fewest Pods.
        min: u32,
        /// The most Pods.
        max: u32,
    },
    /// Another object, by name.
    Reference {
        /// Its kind.
        kind: String,
        /// Its name.
        name: String,
        /// The key read in it.
        key: Option<String>,
    },
    /// A certificate that names no Secret: the controller has its own.
    NoSecret,
}

impl fmt::Debug for ComparedValue {
    /// The shape only: a log line never carries what a cluster holds.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            ComparedValue::Absent => "Absent",
            ComparedValue::Present => "Present",
            ComparedValue::Hidden => "Hidden",
            ComparedValue::Text(_) => "Text",
            ComparedValue::Range { .. } => "Range",
            ComparedValue::Reference { .. } => "Reference",
            ComparedValue::NoSecret => "NoSecret",
        })
    }
}

/// One thing that is not the same.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComparedLine {
    /// What.
    pub field: ComparedField,
    /// Which one: the variable, the port, the path of the field.
    pub name: Option<String>,
    /// The container it is in.
    pub container: Option<String>,
    /// What the left side has.
    pub left: ComparedValue,
    /// What the right side has.
    pub right: ComparedValue,
}

/// An object that is on both sides and is not the same.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComparedObject {
    /// Its kind.
    pub kind: ComparedKind,
    /// The one of the left side.
    pub left: ObjectKey,
    /// The one of the right side: another name when a label paired them.
    pub right: ObjectKey,
    /// What differs.
    pub lines: Vec<ComparedLine>,
    /// The lines that are not in [`ComparedObject::lines`].
    pub more: usize,
    /// How many lines are the same.
    pub same: usize,
}

/// An object that is on one side only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoneObject {
    /// Its kind.
    pub kind: ComparedKind,
    /// The side that has it.
    pub side: Side,
    /// The object.
    pub key: ObjectKey,
    /// The type of a Secret.
    pub detail: Option<String>,
}

/// The objects of a kind that are the same.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SameObjects {
    /// The kind.
    pub kind: ComparedKind,
    /// How many there are.
    pub total: usize,
    /// Their names on the left side.
    pub names: Vec<String>,
}

/// What could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparedRead {
    /// The objects of a kind: it is not compared at all.
    Kind(ComparedKind),
    /// The HorizontalPodAutoscalers: the replicas shown may be the ones they chose.
    Autoscalers,
}

/// Something that was not read on a side.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompareGap {
    /// The side.
    pub side: Side,
    /// What.
    pub read: ComparedRead,
    /// Why.
    pub why: GapWhy,
    /// For a refusal: the `kubectl auth can-i` that says the same.
    pub command: Option<String>,
    /// For a refusal: the account, when it is known.
    pub user: Option<String>,
    /// Two names of such objects could not be told to be one object: they are shown as a
    /// difference. Said once for a kind.
    pub unchecked: bool,
}

/// How many objects have a difference of a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupTotal {
    /// The group.
    pub group: CompareGroup,
    /// The objects, those that are not in [`Comparison::differ`] too.
    pub total: usize,
}

/// The ConfigMaps and the Secrets of Kustomize that no object of a side uses, beside another
/// version that one uses, or else that is newer. They are not compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetAside {
    /// The side.
    pub side: Side,
    /// How many there are.
    pub total: usize,
}

/// The two sides, compared.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Comparison {
    /// The objects that are not the same.
    pub differ: Vec<ComparedObject>,
    /// How many there are.
    pub differ_total: usize,
    /// How many of them each group has, in the order of the page; a group without any is not
    /// there.
    pub groups: Vec<GroupTotal>,
    /// The objects of one side only.
    pub lone: Vec<LoneObject>,
    /// How many there are.
    pub lone_total: usize,
    /// The objects that are the same, by kind.
    pub same: Vec<SameObjects>,
    /// The releases of both sides whose chart is not known on one of them: nothing says whether
    /// they are the same.
    pub unknown: Vec<String>,
    /// How many there are.
    pub unknown_total: usize,
    /// The old objects of Kustomize, by side.
    pub aside: Vec<SetAside>,
    /// What was not compared.
    pub gaps: Vec<CompareGap>,
    /// Nothing could be read, on either side.
    pub nothing_read: bool,
}

impl Comparison {
    /// How many objects are the same.
    pub fn same_total(&self) -> usize {
        self.same.iter().map(|own| own.total).sum()
    }
}

/// How the other cluster would be reached, before anything contacts it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OtherAccess {
    /// The host of its API server.
    pub server: String,
    /// The exec plugin that would run.
    pub plugin: Option<String>,
    /// The user already approved it.
    pub approved: bool,
}

/// Where the other cluster stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OtherCluster {
    /// Not contacted: the page asks first.
    Ask,
    /// Its exec plugin waits for the user's approval.
    Approval(PluginApprovalRequest),
    /// Its credentials are being obtained ([`ConnectionState::Connecting`], or
    /// [`ConnectionState::Interactive`] for a login).
    Connecting(ConnectionState),
    /// It is being read.
    Reading,
    /// It was read, and its connection is closed.
    Closed,
    /// It could not be reached.
    Failed(ConnectionFailure),
}

/// What the page shows.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CompareReport {
    /// The namespace of the open cluster.
    pub left: String,
    /// The other side.
    pub right: ComparedPlace,
    /// Where the other cluster stands. `None`: both sides are in the open one.
    pub other: Option<OtherCluster>,
    /// How it would be reached, once looked up in the kubeconfig.
    pub access: Option<OtherAccess>,
    /// The other cluster was not read, for the open one is not connected: the page says so, and
    /// nothing is read before another click.
    pub not_connected: bool,
    /// The two sides are being read.
    pub reading: bool,
    /// When they were read.
    pub read_at: Option<UnixMillis>,
    /// The sides whose namespace does not exist: nothing was compared.
    pub absent: Vec<Side>,
    /// The comparison, of the last reading of these two sides.
    pub answer: Option<Comparison>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_group_is_found_by_the_name_of_the_preferences() {
        for group in CompareGroup::ALL {
            assert_eq!(CompareGroup::of_id(group.id()), Some(group));
        }
        assert_eq!(CompareGroup::of_id("colour"), None);
    }

    #[test]
    fn a_log_line_never_carries_a_value() {
        let line = ComparedLine {
            field: ComparedField::Image,
            name: None,
            container: Some("api".to_string()),
            left: ComparedValue::Text("registry.internal/api:1".to_string()),
            right: ComparedValue::Reference {
                kind: "Secret".to_string(),
                name: "vault-token".to_string(),
                key: None,
            },
        };
        let logged = format!("{line:?}");
        assert!(!logged.contains("registry"), "{logged}");
        assert!(!logged.contains("vault"), "{logged}");
    }
}
