//! The periodic readings of the live host (the kinds the engine does not watch):
//! light LISTs, one at a time, through the transport and the LIST scheduler of the
//! session, never a GET per object ([`crate::changes`] asks for a few Applications after
//! their reading, when they moved).
//!
//! | Probe | Request | Read |
//! |---|---|---|
//! | Nodes | `Table`, pages of 500, `includeObject=None`, sometimes `Object` (below) | `Status`: Ready, NotReady, SchedulingDisabled; from the full object the zone, the creation time and `status.allocatable` |
//! | Deployments | `Table`, pages of 500, `includeObject=Metadata` | `Ready` (desired) and `Available`, by namespace; the annotation `deployment.kubernetes.io/revision` |
//! | PersistentVolumeClaims | `Table`, pages of 500, `includeObject=Metadata` | `Status`, names of pending claims |
//! | Services | `Table`, pages of 500, `includeObject=None` | `Type` |
//! | Endpoints | `Table`, pages of 500, `includeObject=None` | `Endpoints` (ready addresses only) |
//! | Ingresses, ConfigMaps, ServiceAccounts, Roles, RoleBindings, ClusterRoles, ClusterRoleBindings | metadata list, `limit=1` | `remainingItemCount` + 1 |
//! | Argo CD Applications (when served) | `Table`, pages of 500, `includeObject=Metadata` | `Sync Status`, `Health Status`, `Revision`, names of those not synced and healthy |
//! | cert-manager Certificates (when served) | `Table`, pages of 500, `includeObject=Object`, `status` only read | `Ready`, `Secret`, `Status`, `status.notBefore`, `status.notAfter`, `status.renewalTime`, whether `status.revision` is there, names of those not ready or ending within 30 days |
//!
//! The two CRD readings ([`Probe::CRDS`]) are asked only when discovery found their
//! kind at the version of their path ([`ServedCrds`]); a cluster without Argo CD or
//! cert-manager never sees them. Certificates are listed like the generic table lists
//! them: with the full objects, of which only the metadata and the two `status` paths
//! of their columns are read ([`crate::resources::parse_table_with`]).
//!
//! The Nodes reading has two forms (`NodeReads`). An ordinary turn reads the cells only.
//! A full turn asks for the objects, to learn what the Overview needs once per Node:
//! its zone, its creation time and what it offers. A turn is full when nothing was read
//! yet, while at most [`NODES_ALWAYS_FULL`] Nodes are known, when the last ordinary turn
//! named an unknown Node and the last full one is [`NODES_FULL_AFTER_MS`] old, and when it
//! is [`NODES_FULL_EVERY_MS`] old. After a full turn that failed comes an ordinary one: a
//! slow answer never costs the counts.
//!
//! The `Table` probes keep, besides their counts, a bounded list of the objects
//! concerned (pending claims, `NotReady` nodes, Deployments with unavailable replicas,
//! Applications and Certificates that need attention, and those that are being deleted with
//! the claims that are): the issue list of the host is
//! built from them ([`crate::issues`]), never from a request of its own.
//!
//! Secrets are never probed: the app never lists them cluster-wide on its own. Their count comes from the per-namespace metadata watches of the engine
//! ([`crate::overview::secrets_overview`]).
//!
//! A `Table` probe reads at most [`PROBE_MAX_PAGES`] pages (then the reading is
//! `truncated`). A count without `remainingItemCount` pages through the metadata list
//! the same way. A page over 64 MiB (as in the generic browser) is asked again with half
//! the rows, down to [`MIN_PAGE_SIZE`], as the watches do.
//!
//! A count is read in metadata form only: the `Content-Type` is checked
//! before the body is read, then the `kind` of the list. A 406, a 415 or an answer in
//! another form fails with `watch.metadata_unsupported` and stops that probe for the
//! rest of the session: it is never asked again, so never read as a full list.
//!
//! [`ProbeSchedule`] gives the order: a first pass over every built-in probe, with each
//! served CRD once right after the Nodes, the Deployments and the claims (or as soon as
//! discovery found it, at the pace of the first pass whenever that is: no page says that all is
//! well before the kinds of the issues have answered), then a rotation where Nodes and claims
//! come every minute, Deployments every two minutes, the served CRDs in turn every two minutes (each one every four minutes when
//! both are served) and each other kind every six minutes (every nine when a CRD takes its
//! slot), at the default pace of one probe every 15 s: 4 requests per minute plus the extra
//! pages of big lists. The CRD
//! slot of a cluster that serves none goes to the other kinds, so its rotation is the
//! same as before the CRD readings. A refused kind (403) is asked again after ten turns
//! only.
//!
//! A kind that the server answers with a push back (429, 5xx) is asked again after a pause of its
//! own ([`Pauses`]): at least the `Retry-After` of a 429 or 503 (at most five minutes), and twice
//! the pace per consecutive push back, with jitter, up to five minutes. Its turns are skipped
//! meanwhile and the other kinds keep theirs, in the first pass too: one that fails hides nothing
//! of the others, and a server in trouble gets one failing request per kind and per pause at most.
//! Without an answer (no connection, or none within the page deadline) no kind would have one: the
//! whole loop waits as long as that. Any other answer brings the normal pace back.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

use bytes::Bytes;
use http::{HeaderValue, StatusCode, header};
use kd_api::fleet::NodeAllocatable;
use kd_api::overview::{
    ApplicationCounts, ApplicationState, CertificateCounts, CertificateState, DeletingObject,
    DeploymentCounts, EndpointCounts, KindReadings, NamespaceCount, NodeCounts,
    OVERVIEW_MAX_APPLICATIONS, OVERVIEW_MAX_CERTIFICATES, OVERVIEW_MAX_DELETING,
    OVERVIEW_MAX_NOT_READY_NODES, OVERVIEW_MAX_PENDING_CLAIMS,
    OVERVIEW_MAX_UNAVAILABLE_DEPLOYMENTS, OVERVIEW_TOP_NAMESPACES, PvcCounts, Reading,
    ServiceCounts, UnavailableDeployment, certificate_fails,
};
use kd_api::resources::{ColumnDef, ColumnType, ResourceId, ResourceKind, argo, cert_manager};
use kd_api::time::DurationMillis;
use kd_api::{Code, Kind, ObjectKey, UnixMillis};
use serde::Deserialize;
use serde::de::IgnoredAny;
use serde_json::Value;
use tokio::sync::Notify;
use tokio::time::Instant;

use crate::changes::{ApplicationReading, DeploymentReading};
use crate::decode_meta::METADATA_MEDIA_TYPE;
use crate::kinds::StatusColumn;
use crate::kinds::cert_manager::CERTIFICATE_STATUS_COLUMNS;
use crate::live::{
    ApiRequest, ApiResponse, ApiTransport, HasCode, TransportError, asked_again, code_for_status,
    retry_after,
};
use crate::model::quantity::{cpu_milli, memory_mib};
use crate::model::text::clean_message;
use crate::model::time::parse_rfc3339_millis;
use crate::resources::{RawRow, TABLE_MEDIA_TYPE, TablePage, parse_table_with};
use crate::watch::backoff::{clamp_retry_after, jittered};
use crate::watch::media::{
    is_metadata_list_kind, is_metadata_refusal_status, metadata_media_type_ok,
};
use crate::watch::{ListPriority, ListScheduler, MIN_PAGE_SIZE};

/// Most pages one probe reads.
pub const PROBE_MAX_PAGES: usize = 10;

/// Rows of one page.
const PAGE_ROWS: u32 = 500;

/// Largest page body: the size of the same `Table` page in the generic browser (500
/// rows of cells and metadata, `resources::fetch`). A larger page is asked again with
/// fewer rows.
const MAX_PAGE_BYTES: usize = 64 * 1024 * 1024;

/// Deadline of one page.
const PAGE_DEADLINE: Duration = Duration::from_secs(30);

/// Turns a refused probe waits before it is asked again.
const FORBIDDEN_TURNS: u32 = 10;

/// Longest wait between two probes after consecutive push backs (before jitter).
const BACKOFF_MAX: Duration = Duration::from_secs(300);

/// Up to this many Nodes, every turn of the Nodes reading is full.
pub const NODES_ALWAYS_FULL: usize = 50;

/// How old the last full turn must be before an unknown Node asks for another.
pub const NODES_FULL_AFTER_MS: DurationMillis = 5 * 60_000;

/// How old the last full turn may get.
pub const NODES_FULL_EVERY_MS: DurationMillis = 60 * 60_000;

/// The labels that name the zone of a Node, the present one first.
const ZONE_LABELS: [&str; 2] = [
    "topology.kubernetes.io/zone",
    "failure-domain.beta.kubernetes.io/zone",
];

/// The headers of [`NODE_STATUS_COLUMNS`] (no server column has a dot in its name).
mod allocatable {
    pub(super) const PODS: &str = "allocatable.pods";
    pub(super) const CPU: &str = "allocatable.cpu";
    pub(super) const MEMORY: &str = "allocatable.memory";
}

/// What a full turn reads from the `status` of a Node.
const NODE_STATUS_COLUMNS: &[StatusColumn] = &[
    StatusColumn {
        name: allocatable::PODS,
        column_type: ColumnType::String,
        path: &["allocatable", "pods"],
        priority: 1,
        cell: None,
    },
    StatusColumn {
        name: allocatable::CPU,
        column_type: ColumnType::String,
        path: &["allocatable", "cpu"],
        priority: 1,
        cell: None,
    },
    StatusColumn {
        name: allocatable::MEMORY,
        column_type: ColumnType::String,
        path: &["allocatable", "memory"],
        priority: 1,
        cell: None,
    },
];

/// One periodic reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Probe {
    /// Nodes by state.
    Nodes,
    /// Deployments and unavailable replicas.
    Deployments,
    /// PersistentVolumeClaims by phase.
    PersistentVolumeClaims,
    /// Services by type.
    Services,
    /// Endpoints with a ready address.
    Endpoints,
    /// Ingresses (count).
    Ingresses,
    /// ConfigMaps (count).
    ConfigMaps,
    /// ServiceAccounts (count).
    ServiceAccounts,
    /// Roles (count).
    Roles,
    /// RoleBindings (count).
    RoleBindings,
    /// ClusterRoles (count).
    ClusterRoles,
    /// ClusterRoleBindings (count).
    ClusterRoleBindings,
    /// Argo CD Applications (when the cluster serves their CRD).
    Applications,
    /// cert-manager Certificates (when the cluster serves their CRD).
    Certificates,
}

impl Probe {
    /// The readings of a CRD: asked only when the cluster serves it ([`ServedCrds`]),
    /// after the first [`Probe::OF_ISSUES`] of the first pass, in turn in the CRD slot of the
    /// rotation.
    pub const CRDS: [Probe; 2] = [Probe::Applications, Probe::Certificates];

    /// How many of [`Probe::ALL`] the issues are read from: the first ones.
    const OF_ISSUES: usize = 3;

    /// Every built-in probe, in the order of the first pass.
    pub const ALL: [Probe; 12] = [
        Probe::Nodes,
        Probe::Deployments,
        Probe::PersistentVolumeClaims,
        Probe::Services,
        Probe::Endpoints,
        Probe::Ingresses,
        Probe::ConfigMaps,
        Probe::ServiceAccounts,
        Probe::Roles,
        Probe::RoleBindings,
        Probe::ClusterRoles,
        Probe::ClusterRoleBindings,
    ];

    /// The probes of the slow part of the rotation.
    const OTHERS: [Probe; 9] = [
        Probe::Services,
        Probe::Endpoints,
        Probe::Ingresses,
        Probe::ConfigMaps,
        Probe::ServiceAccounts,
        Probe::Roles,
        Probe::RoleBindings,
        Probe::ClusterRoles,
        Probe::ClusterRoleBindings,
    ];

    /// The cluster-wide collection path.
    pub fn collection(self) -> &'static str {
        match self {
            Probe::Nodes => "/api/v1/nodes",
            Probe::Deployments => "/apis/apps/v1/deployments",
            Probe::PersistentVolumeClaims => "/api/v1/persistentvolumeclaims",
            Probe::Services => "/api/v1/services",
            Probe::Endpoints => "/api/v1/endpoints",
            Probe::Ingresses => "/apis/networking.k8s.io/v1/ingresses",
            Probe::ConfigMaps => "/api/v1/configmaps",
            Probe::ServiceAccounts => "/api/v1/serviceaccounts",
            Probe::Roles => "/apis/rbac.authorization.k8s.io/v1/roles",
            Probe::RoleBindings => "/apis/rbac.authorization.k8s.io/v1/rolebindings",
            Probe::ClusterRoles => "/apis/rbac.authorization.k8s.io/v1/clusterroles",
            Probe::ClusterRoleBindings => "/apis/rbac.authorization.k8s.io/v1/clusterrolebindings",
            Probe::Applications => "/apis/argoproj.io/v1alpha1/applications",
            Probe::Certificates => "/apis/cert-manager.io/v1/certificates",
        }
    }

    /// The group, version and plural of a CRD probe, as discovery lists the kind.
    fn crd(self) -> Option<(&'static str, &'static str, &'static str)> {
        match self {
            Probe::Applications => Some((argo::GROUP, argo::VERSION, argo::APPLICATIONS)),
            Probe::Certificates => Some((
                cert_manager::GROUP,
                cert_manager::VERSION,
                cert_manager::CERTIFICATES,
            )),
            _ => None,
        }
    }

    /// Whether the probe reads `Table` pages (else it counts a metadata list).
    pub fn reads_table(self) -> bool {
        matches!(
            self,
            Probe::Nodes
                | Probe::Deployments
                | Probe::PersistentVolumeClaims
                | Probe::Services
                | Probe::Endpoints
                | Probe::Applications
                | Probe::Certificates
        )
    }

    /// The usual form of its pages: the `Table` probes that read no row metadata
    /// (namespace, name) ask for the cells only. Nodes have another one now and then
    /// ([`ProbeSchedule::form_of`]).
    fn form(self) -> Form {
        match self {
            Probe::Deployments | Probe::PersistentVolumeClaims | Probe::Applications => {
                Form::CellsAndMetadata
            }
            Probe::Certificates => Form::CellsAndStatus,
            Probe::Nodes | Probe::Services | Probe::Endpoints => Form::Cells,
            _ => Form::Metadata,
        }
    }
}

/// The form of a LIST page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    /// `Table`, cells only (`includeObject=None`).
    Cells,
    /// `Table`, cells and the metadata of each row (`includeObject=Metadata`).
    CellsAndMetadata,
    /// `Table` with the full objects (`includeObject=Object`), of which only the metadata
    /// and the paths of the `status` columns are read: the exception of the
    /// Certificates, as in the generic table ([`crate::kinds::StatusColumn`]), and of the
    /// full turns of the Nodes.
    CellsAndStatus,
    /// The metadata list (`PartialObjectMetadataList`), never another form.
    Metadata,
}

/// What a probe read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeValue {
    /// Nodes.
    Nodes {
        /// By state: what the readings and the store keep.
        counts: NodeCounts,
        /// One by one, for the seats of the Overview: never stored.
        rows: Vec<NodeRow>,
    },
    /// Deployments.
    Deployments {
        /// What the readings and the store keep.
        counts: DeploymentCounts,
        /// One by one, for what changed ([`crate::changes`]) and for the palette.
        rows: Vec<DeploymentReading>,
    },
    /// Claims by phase.
    Claims(PvcCounts),
    /// Services by type.
    Services(ServiceCounts),
    /// Endpoints.
    Endpoints(EndpointCounts),
    /// A count.
    Count(u32),
    /// Argo CD Applications.
    Applications {
        /// What the readings and the store keep.
        counts: ApplicationCounts,
        /// One by one, for what changed ([`crate::changes`]) and for the palette.
        rows: Vec<ApplicationReading>,
    },
    /// cert-manager Certificates.
    Certificates(CertificateCounts),
}

/// One Node of a turn of the Nodes reading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeRow {
    /// Its name.
    pub name: String,
    /// `Ready` (an unknown state is not).
    pub ready: bool,
    /// `SchedulingDisabled`.
    pub cordoned: bool,
    /// What only a full turn reads.
    pub facts: Option<NodeFacts>,
}

/// What a full turn reads of a Node.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NodeFacts {
    /// The label of its zone, if it has one.
    pub zone: Option<String>,
    /// `metadata.creationTimestamp`.
    pub created_at: Option<UnixMillis>,
    /// `status.allocatable`.
    pub allocatable: NodeAllocatable,
}

/// Which CRD readings the cluster serves ([`Probe::CRDS`]), shared by discovery (which
/// sets it) and the probe loop (which reads it at each slot). Nothing is served before
/// discovery answered, nor after a failed discovery: a CRD reading is never asked
/// blindly.
#[derive(Debug, Clone, Default)]
pub struct ServedCrds(Arc<Served>);

#[derive(Debug, Default)]
struct Served {
    bits: AtomicU8,
    /// One more is served.
    more: Notify,
}

impl ServedCrds {
    /// Nothing served yet.
    pub fn new() -> Self {
        ServedCrds::default()
    }

    fn bit(probe: Probe) -> u8 {
        match probe {
            Probe::Applications => 1,
            Probe::Certificates => 2,
            _ => 0,
        }
    }

    /// Records whether the CRD of `probe` is served (a probe that reads no CRD is
    /// ignored).
    pub fn set(&self, probe: Probe, served: bool) {
        let bit = ServedCrds::bit(probe);
        if served {
            if self.0.bits.fetch_or(bit, Ordering::SeqCst) & bit != bit {
                self.0.more.notify_one();
            }
        } else {
            self.0.bits.fetch_and(!bit, Ordering::SeqCst);
        }
    }

    /// Waits until `schedule` has a first reading to ask for.
    async fn first_read_due(&self, schedule: &ProbeSchedule) {
        while schedule.first_read(self).is_none() {
            self.0.more.notified().await;
        }
    }

    /// Whether `probe` may run: always for a built-in kind, only when served for a CRD.
    pub fn serves(&self, probe: Probe) -> bool {
        let bit = ServedCrds::bit(probe);
        bit == 0 || self.0.bits.load(Ordering::SeqCst) & bit != 0
    }

    /// Records what discovery found: a CRD reading is served when its kind is listed at
    /// the version of its path.
    pub fn note_kinds(&self, kinds: &[ResourceKind]) {
        for probe in Probe::CRDS {
            let served = probe.crd().is_some_and(|(group, version, plural)| {
                kinds.iter().any(|kind| {
                    kind.group == group && kind.version == version && kind.plural == plural
                })
            });
            self.set(probe, served);
        }
    }
}

/// How a probe ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeResult {
    /// Read; `truncated` when the list was cut.
    Ready {
        /// What was read.
        value: ProbeValue,
        /// The list was cut: counts are lower bounds.
        truncated: bool,
    },
    /// 403.
    Forbidden,
    /// Another failure (`watch.metadata_unsupported`: stopped for the session).
    Failed(Code),
}

/// One probe and its result, dated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeOutcome {
    /// Which probe.
    pub probe: Probe,
    /// When it ended.
    pub at: UnixMillis,
    /// What it gave.
    pub result: ProbeResult,
}

/// Puts an outcome into the readings: a success or a refusal replaces the reading, a
/// failure keeps an earlier success. Returns whether the readings changed.
pub fn apply_outcome(readings: &mut KindReadings, outcome: &ProbeOutcome) -> bool {
    let before = readings.clone();
    let at = outcome.at;
    match (outcome.probe, &outcome.result) {
        (probe, ProbeResult::Ready { value, truncated }) => {
            let truncated = *truncated;
            match (probe, value) {
                (Probe::Nodes, ProbeValue::Nodes { counts, .. }) => {
                    readings.nodes = ready(counts.clone(), at, truncated);
                }
                (Probe::Deployments, ProbeValue::Deployments { counts, .. }) => {
                    readings.deployments = ready(counts.clone(), at, truncated);
                }
                (Probe::PersistentVolumeClaims, ProbeValue::Claims(value)) => {
                    readings.persistent_volume_claims = ready(value.clone(), at, truncated);
                }
                (Probe::Services, ProbeValue::Services(value)) => {
                    readings.services = ready(*value, at, truncated);
                }
                (Probe::Endpoints, ProbeValue::Endpoints(value)) => {
                    readings.endpoints = ready(*value, at, truncated);
                }
                (Probe::Applications, ProbeValue::Applications { counts, .. }) => {
                    readings.applications = ready(counts.clone(), at, truncated);
                }
                (Probe::Certificates, ProbeValue::Certificates(value)) => {
                    readings.certificates = ready(value.clone(), at, truncated);
                }
                (probe, ProbeValue::Count(count)) => {
                    if let Some(slot) = count_slot(readings, probe) {
                        *slot = ready(*count, at, truncated);
                    }
                }
                _ => {}
            }
        }
        (probe, ProbeResult::Forbidden) => refuse(readings, probe, at, None),
        (probe, ProbeResult::Failed(code)) => refuse(readings, probe, at, Some(*code)),
    }
    *readings != before
}

fn ready<T>(value: T, at: UnixMillis, truncated: bool) -> Reading<T> {
    Reading::Ready {
        value,
        at,
        truncated,
    }
}

/// The reading of a count probe.
fn count_slot(readings: &mut KindReadings, probe: Probe) -> Option<&mut Reading<u32>> {
    match probe {
        Probe::Ingresses => Some(&mut readings.ingresses),
        Probe::ConfigMaps => Some(&mut readings.config_maps),
        Probe::ServiceAccounts => Some(&mut readings.service_accounts),
        Probe::Roles => Some(&mut readings.roles),
        Probe::RoleBindings => Some(&mut readings.role_bindings),
        Probe::ClusterRoles => Some(&mut readings.cluster_roles),
        Probe::ClusterRoleBindings => Some(&mut readings.cluster_role_bindings),
        Probe::Nodes
        | Probe::Deployments
        | Probe::PersistentVolumeClaims
        | Probe::Services
        | Probe::Endpoints
        | Probe::Applications
        | Probe::Certificates => None,
    }
}

/// A refusal (`code` `None`) or a failure.
fn refuse(readings: &mut KindReadings, probe: Probe, at: UnixMillis, code: Option<Code>) {
    fn put<T>(slot: &mut Reading<T>, at: UnixMillis, code: Option<Code>) {
        match code {
            None => *slot = Reading::Forbidden { at },
            Some(_) if matches!(slot, Reading::Ready { .. }) => {}
            Some(code) => *slot = Reading::Failed { code, at },
        }
    }
    match probe {
        Probe::Nodes => put(&mut readings.nodes, at, code),
        Probe::Deployments => put(&mut readings.deployments, at, code),
        Probe::PersistentVolumeClaims => put(&mut readings.persistent_volume_claims, at, code),
        Probe::Services => put(&mut readings.services, at, code),
        Probe::Endpoints => put(&mut readings.endpoints, at, code),
        Probe::Applications => put(&mut readings.applications, at, code),
        Probe::Certificates => put(&mut readings.certificates, at, code),
        count => {
            if let Some(slot) = count_slot(readings, count) {
                put(slot, at, code);
            }
        }
    }
}

// ---------------------------------------------------------------- schedule

/// The order of the probes ([`ProbeSchedule::next_probe`]).
#[derive(Debug, Clone, Default)]
pub struct ProbeSchedule {
    /// Probes given so far (the first pass, then the rotation).
    given: usize,
    /// Position in [`Probe::OTHERS`].
    other: usize,
    /// Position in [`Probe::CRDS`].
    crd: usize,
    /// The CRD readings asked at least once in this session.
    crds_asked: BTreeSet<Probe>,
    /// Turns left before a refused probe is asked again.
    waiting: BTreeMap<Probe, u32>,
    /// Probes the server cannot answer in metadata form: never asked again in this
    /// session.
    stopped: BTreeSet<Probe>,
    /// What the Nodes readings gave so far.
    nodes: NodeReads,
}

/// What the Nodes readings of the session gave: it chooses the form of the next turn.
#[derive(Debug, Clone, Default)]
struct NodeReads {
    /// The Nodes of the last full turn.
    known: BTreeSet<String>,
    /// The end of the last full turn.
    full_at: Option<UnixMillis>,
    /// The last ordinary turn named a Node that is not known.
    unknown: bool,
    /// The last turn was full and failed.
    full_failed: bool,
}

impl NodeReads {
    /// Whether the turn at `now` asks for the full objects.
    fn is_full_turn(&self, now: UnixMillis) -> bool {
        if self.full_failed {
            return false;
        }
        let Some(full_at) = self.full_at else {
            return true;
        };
        // A clock set back counts as old: the age is not known any more.
        let older_than = |age: DurationMillis| now < full_at || now - full_at >= age;
        self.known.len() <= NODES_ALWAYS_FULL
            || (self.unknown && older_than(NODES_FULL_AFTER_MS))
            || older_than(NODES_FULL_EVERY_MS)
    }

    fn note(&mut self, form: Form, result: &ProbeResult, now: UnixMillis) {
        let full = form == Form::CellsAndStatus;
        self.full_failed = full && matches!(result, ProbeResult::Failed(_));
        if matches!(result, ProbeResult::Forbidden) {
            // What the full turns taught was given up: the first one allowed is full.
            self.full_at = None;
        }
        let ProbeResult::Ready {
            value: ProbeValue::Nodes { rows, .. },
            ..
        } = result
        else {
            return;
        };
        if full {
            self.known = rows.iter().map(|row| row.name.clone()).collect();
            self.full_at = Some(now);
            self.unknown = false;
        } else {
            self.unknown = rows.iter().any(|row| !self.known.contains(&row.name));
        }
    }
}

/// One turn of the rotation (8 slots).
#[derive(Debug, Clone, Copy)]
enum Slot {
    Fixed(Probe),
    Other,
    /// The next served CRD reading, else the next other kind.
    Crd,
}

const ROTATION: [Slot; 8] = [
    Slot::Fixed(Probe::Nodes),
    Slot::Fixed(Probe::PersistentVolumeClaims),
    Slot::Fixed(Probe::Deployments),
    Slot::Other,
    Slot::Fixed(Probe::Nodes),
    Slot::Fixed(Probe::PersistentVolumeClaims),
    Slot::Crd,
    Slot::Other,
];

impl ProbeSchedule {
    /// A schedule that starts with the first pass.
    pub fn new() -> Self {
        ProbeSchedule::default()
    }

    /// Whether the first pass over every built-in probe is still running.
    pub fn in_first_pass(&self) -> bool {
        self.given < Probe::ALL.len()
    }

    /// The next probe to run when the cluster serves no CRD reading; `None` when the
    /// probe of this slot waits after a refusal or was stopped (the caller just waits for
    /// the next slot).
    pub fn next_probe(&mut self) -> Option<Probe> {
        self.next_served(&ServedCrds::new())
    }

    /// The next probe to run, the CRD readings `served` allows included; `None` when
    /// the probe of this slot waits after a refusal, was stopped, or reads a CRD the
    /// cluster does not serve (the caller just waits for the next slot).
    pub fn next_served(&mut self, served: &ServedCrds) -> Option<Probe> {
        // One that went away is read first again when it comes back.
        self.crds_asked.retain(|probe| served.serves(*probe));
        if let Some(probe) = self.first_read(served) {
            self.crds_asked.insert(probe);
            return Some(probe);
        }
        let candidate = if self.in_first_pass() {
            Probe::ALL[self.given]
        } else {
            match ROTATION[(self.given - Probe::ALL.len()) % ROTATION.len()] {
                Slot::Fixed(probe) => probe,
                Slot::Crd => match self.next_crd(served) {
                    Some(probe) => {
                        self.crds_asked.insert(probe);
                        probe
                    }
                    None => self.next_other(),
                },
                Slot::Other => self.next_other(),
            }
        };
        self.given += 1;
        if self.stopped.contains(&candidate) || !served.serves(candidate) {
            return None;
        }
        match self.waiting.get_mut(&candidate) {
            Some(turns) if *turns > 0 => {
                *turns -= 1;
                None
            }
            _ => Some(candidate),
        }
    }

    /// The served CRD to read before anything else: one not read since the cluster serves it,
    /// outside the first pass and the rotation, right after the built-in kinds that the issues
    /// are read from.
    fn first_read(&self, served: &ServedCrds) -> Option<Probe> {
        Probe::CRDS.into_iter().find(|probe| {
            self.given >= Probe::OF_ISSUES
                && served.serves(*probe)
                && !self.crds_asked.contains(probe)
                && !self.stopped.contains(probe)
        })
    }

    /// The next of the other kinds.
    fn next_other(&mut self) -> Probe {
        let probe = Probe::OTHERS[self.other % Probe::OTHERS.len()];
        self.other += 1;
        probe
    }

    /// The next served CRD reading, in turn; `None` when none is served.
    fn next_crd(&mut self, served: &ServedCrds) -> Option<Probe> {
        for _ in 0..Probe::CRDS.len() {
            let probe = Probe::CRDS[self.crd % Probe::CRDS.len()];
            self.crd += 1;
            if served.serves(probe) {
                return Some(probe);
            }
        }
        None
    }

    /// The form of the turn of `probe` at `now`.
    fn form_of(&self, probe: Probe, now: UnixMillis) -> Form {
        if probe == Probe::Nodes && self.nodes.is_full_turn(now) {
            Form::CellsAndStatus
        } else {
            probe.form()
        }
    }

    /// Notes the result of a turn that asked for `form` and ended at `now`: a refusal
    /// makes the probe wait; an answer that is not in metadata form (406, 415, another
    /// media type or `kind`) stops it for the session.
    fn note(&mut self, probe: Probe, form: Form, result: &ProbeResult, now: UnixMillis) {
        if probe == Probe::Nodes {
            self.nodes.note(form, result, now);
        }
        match result {
            ProbeResult::Forbidden => {
                self.waiting.insert(probe, FORBIDDEN_TURNS);
            }
            ProbeResult::Failed(Code::WatchMetadataUnsupported) => {
                self.waiting.remove(&probe);
                self.stopped.insert(probe);
            }
            _ => {
                self.waiting.remove(&probe);
            }
        }
    }
}

/// The pace of the probe loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProbePacing {
    /// Between two probes of the first pass.
    pub first_pass_gap: Duration,
    /// Between two probes afterwards.
    pub every: Duration,
}

impl ProbePacing {
    /// One probe every `every` (15 s by default), the first pass at most one second
    /// apart.
    pub fn every(every: Duration) -> Self {
        ProbePacing {
            first_pass_gap: every.min(Duration::from_secs(1)),
            every,
        }
    }
}

impl Default for ProbePacing {
    fn default() -> Self {
        ProbePacing::every(Duration::from_secs(15))
    }
}

/// The server pushed back on a probe: 429, 5xx, or no answer within the deadline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pushback {
    /// The `Retry-After` of a 429 or a 503, at most five minutes.
    pub(crate) retry_after: Option<Duration>,
}

/// One run of a probe: its result, and whether the server pushed back.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ProbeRun {
    result: ProbeResult,
    pushback: Option<Pushback>,
}

impl ProbeRun {
    /// A run the server answered normally.
    fn answered(result: ProbeResult) -> Self {
        ProbeRun {
            result,
            pushback: None,
        }
    }

    /// The server gave no answer at all: another kind would have none either.
    fn is_lost(&self) -> bool {
        self.result == ProbeResult::Failed(Code::WatchUnreachable)
    }
}

/// How long to wait after a push back: of a kind, or of the whole loop ([`Pauses`]), and between
/// two readings of the usage ([`crate::usage`]).
#[derive(Debug, Default)]
pub(crate) struct ProbeBackoff {
    /// Consecutive runs the server pushed back.
    pushbacks: u32,
}

impl ProbeBackoff {
    /// The wait after a run: `gap` after an answer (which ends a series of push backs);
    /// after a push back, at least its `Retry-After` and `every` doubled per
    /// consecutive push back, jittered, at most [`BACKOFF_MAX`].
    pub(crate) fn wait(
        &mut self,
        pushback: Option<Pushback>,
        gap: Duration,
        every: Duration,
    ) -> Duration {
        let Some(pushback) = pushback else {
            self.pushbacks = 0;
            return gap;
        };
        self.pushbacks = self.pushbacks.saturating_add(1);
        let factor = 2u32.saturating_pow(self.pushbacks);
        let backoff = jittered(every.saturating_mul(factor).min(BACKOFF_MAX));
        gap.max(backoff)
            .max(pushback.retry_after.unwrap_or_default())
    }
}

/// The pauses of the loop.
#[derive(Debug, Default)]
struct Pauses {
    /// After the runs without an answer: every kind waits.
    lost: ProbeBackoff,
    /// The kinds the server pushed back on, and when each may be asked again.
    kinds: BTreeMap<Probe, (ProbeBackoff, Instant)>,
}

impl Pauses {
    /// Whether `probe` skips its turn at `now`.
    fn holds(&self, probe: Probe, now: Instant) -> bool {
        (self.kinds.get(&probe)).is_some_and(|(_, until)| now < *until)
    }

    /// Notes `run` of `probe`, which ended at `now`. Returns the wait before the next turn of the
    /// loop: `gap`, unless no answer came.
    fn wait_after(
        &mut self,
        probe: Probe,
        run: &ProbeRun,
        now: Instant,
        gap: Duration,
        every: Duration,
    ) -> Duration {
        if run.is_lost() {
            return self.lost.wait(run.pushback, gap, every);
        }
        if run.pushback.is_some() {
            let (backoff, until) =
                (self.kinds.entry(probe)).or_insert_with(|| (ProbeBackoff::default(), now));
            *until = now + backoff.wait(run.pushback, Duration::ZERO, every);
        } else {
            self.kinds.remove(&probe);
        }
        self.lost.wait(None, gap, every)
    }
}

/// Runs the probes forever, each outcome to `sink`; the CRD readings only while
/// `served` says the cluster serves them. Stop it by dropping (aborting) the task that
/// runs it.
pub async fn run_probes<F>(
    transport: Arc<dyn ApiTransport>,
    scheduler: Arc<ListScheduler>,
    pacing: ProbePacing,
    served: ServedCrds,
    mut sink: F,
) where
    F: FnMut(ProbeOutcome) + Send,
{
    let mut schedule = ProbeSchedule::new();
    let mut pauses = Pauses::default();
    loop {
        let gap = if schedule.in_first_pass() {
            pacing.first_pass_gap
        } else {
            pacing.every
        };
        let mut wait = gap;
        let mut lost = false;
        let turn = schedule.next_served(&served);
        if let Some(probe) = turn.filter(|probe| !pauses.holds(*probe, Instant::now())) {
            let form = schedule.form_of(probe, now_millis());
            let run = run_once(&*transport, &scheduler, probe, form).await;
            let at = now_millis();
            wait = pauses.wait_after(probe, &run, Instant::now(), gap, pacing.every);
            lost = run.is_lost();
            schedule.note(probe, form, &run.result, at);
            let result = match run.result {
                ProbeResult::Failed(code) => ProbeResult::Failed(asked_again(code)),
                result => result,
            };
            sink(ProbeOutcome { probe, at, result });
        }
        let ended = Instant::now();
        // A CRD that discovery finds meanwhile is read at the pace of the first pass, unless
        // nothing answers.
        tokio::select! {
            () = tokio::time::sleep_until(ended + wait) => {}
            () = served.first_read_due(&schedule), if !lost => {
                tokio::time::sleep_until(ended + pacing.first_pass_gap).await;
            }
        }
    }
}

/// The wall clock (outcome times, `Retry-After` given as an HTTP date).
pub(crate) fn now_millis() -> UnixMillis {
    jiff::Timestamp::now().as_millisecond()
}

// ---------------------------------------------------------------- one probe

/// Runs one probe, its pages in `form`.
async fn run_once(
    transport: &dyn ApiTransport,
    scheduler: &ListScheduler,
    probe: Probe,
    form: Form,
) -> ProbeRun {
    if probe.reads_table() {
        read_table(transport, scheduler, probe, form).await
    } else {
        count(transport, scheduler, probe).await
    }
}

/// Runs one probe once, in its usual form, for a reading that is no loop
/// ([`crate::clusters`]).
pub(crate) async fn read_once(
    transport: &dyn ApiTransport,
    scheduler: &ListScheduler,
    probe: Probe,
) -> ProbeResult {
    run_once(transport, scheduler, probe, probe.form())
        .await
        .result
}

/// What went wrong with one page.
pub(crate) enum Failure {
    /// 403.
    Forbidden,
    /// The body went over [`MAX_PAGE_BYTES`].
    TooLarge,
    /// Another failure, and whether the server pushed back.
    Failed(Code, Option<Pushback>),
}

impl Failure {
    fn into_run(self) -> ProbeRun {
        match self {
            Failure::Forbidden => ProbeRun::answered(ProbeResult::Forbidden),
            Failure::TooLarge => ProbeRun::answered(ProbeResult::Failed(Code::WatchError)),
            Failure::Failed(code, pushback) => ProbeRun {
                result: ProbeResult::Failed(code),
                pushback,
            },
        }
    }
}

/// The `status` columns read for the problems of the Certificates: those of their list, since
/// when the certificate in use is valid, and the number of the last one issued.
const CERTIFICATE_PROBE_COLUMNS: &[StatusColumn] = &[
    CERTIFICATE_STATUS_COLUMNS[0],
    CERTIFICATE_STATUS_COLUMNS[1],
    StatusColumn {
        name: VALID_FROM,
        column_type: ColumnType::Date,
        path: &["notBefore"],
        priority: 1,
        cell: None,
    },
    StatusColumn {
        name: REVISION,
        column_type: ColumnType::Integer,
        path: &["revision"],
        priority: 1,
        cell: None,
    },
];

/// The column of `status.notBefore`.
const VALID_FROM: &str = "Valid from";

/// The column of `status.revision`.
const REVISION: &str = "Revision";

/// The `status` columns of `probe`, when its pages carry the full objects.
fn status_columns(probe: Probe, form: Form) -> &'static [StatusColumn] {
    match (probe, form) {
        (Probe::Nodes, Form::CellsAndStatus) => NODE_STATUS_COLUMNS,
        (_, Form::CellsAndStatus) => CERTIFICATE_PROBE_COLUMNS,
        _ => &[],
    }
}

/// Lists `probe` in `Table` pages and tallies them.
async fn read_table(
    transport: &dyn ApiTransport,
    scheduler: &ListScheduler,
    probe: Probe,
    form: Form,
) -> ProbeRun {
    let mut tally = TableTally::new(probe, form, now_millis());
    let mut continue_token: Option<String> = None;
    let mut rows = PAGE_ROWS;
    for _ in 0..PROBE_MAX_PAGES {
        let body = match fetch_page(
            transport,
            scheduler,
            probe,
            form,
            &mut rows,
            continue_token.as_deref(),
        )
        .await
        {
            Ok(body) => body,
            Err(failure) => return failure.into_run(),
        };
        // Without a status column this is `parse_table`: metadata only.
        let Ok(page) = parse_table_with(&body, status_columns(probe, form)) else {
            return ProbeRun::answered(ProbeResult::Failed(Code::WatchError));
        };
        tally.add(&page);
        match page.continue_token {
            Some(token) => continue_token = Some(token),
            None => {
                return ProbeRun::answered(ProbeResult::Ready {
                    value: tally.finish(),
                    truncated: false,
                });
            }
        }
    }
    ProbeRun::answered(ProbeResult::Ready {
        value: tally.finish(),
        truncated: true,
    })
}

/// The metadata list of a count probe: only its size is read.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct CountList {
    kind: Option<String>,
    metadata: CountMeta,
    items: Vec<IgnoredAny>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct CountMeta {
    #[serde(rename = "continue")]
    continue_token: Option<String>,
    remaining_item_count: Option<u64>,
}

/// Counts `probe` with a metadata list of one item and `remainingItemCount`.
async fn count(transport: &dyn ApiTransport, scheduler: &ListScheduler, probe: Probe) -> ProbeRun {
    let mut total: u64 = 0;
    let mut continue_token: Option<String> = None;
    let mut rows = PAGE_ROWS;
    for page in 0..PROBE_MAX_PAGES {
        let mut first = 1;
        let limit = if page == 0 { &mut first } else { &mut rows };
        let body = match fetch_page(
            transport,
            scheduler,
            probe,
            Form::Metadata,
            limit,
            continue_token.as_deref(),
        )
        .await
        {
            Ok(body) => body,
            Err(failure) => return failure.into_run(),
        };
        let list = match parse_count(&body) {
            Ok(list) => list,
            Err(code) => return ProbeRun::answered(ProbeResult::Failed(code)),
        };
        total += list.items.len() as u64;
        let token = list
            .metadata
            .continue_token
            .filter(|token| !token.is_empty());
        let Some(token) = token else {
            return ProbeRun::answered(count_result(total, false));
        };
        if let Some(remaining) = list.metadata.remaining_item_count {
            return ProbeRun::answered(count_result(total + remaining, false));
        }
        continue_token = Some(token);
    }
    ProbeRun::answered(count_result(total, true))
}

/// Reads a count page: a list in another form than `PartialObjectMetadataList` is
/// dropped (`watch.metadata_unsupported`). Its items are skipped, never allocated.
fn parse_count(body: &[u8]) -> Result<CountList, Code> {
    let list: CountList = serde_json::from_slice(body).map_err(|_| Code::WatchError)?;
    if !is_metadata_list_kind(list.kind.as_deref()) {
        return Err(Code::WatchMetadataUnsupported);
    }
    Ok(list)
}

fn count_result(total: u64, truncated: bool) -> ProbeResult {
    ProbeResult::Ready {
        value: ProbeValue::Count(u32::try_from(total).unwrap_or(u32::MAX)),
        truncated,
    }
}

/// One page of `probe` in `form`, with `rows` rows. A body over [`MAX_PAGE_BYTES`] is asked again
/// with half the rows, down to [`MIN_PAGE_SIZE`], as the watches do; the `continue`
/// token does not encode the limit, so the smaller `rows` stays for the next pages.
async fn fetch_page(
    transport: &dyn ApiTransport,
    scheduler: &ListScheduler,
    probe: Probe,
    form: Form,
    rows: &mut u32,
    continue_token: Option<&str>,
) -> Result<Bytes, Failure> {
    loop {
        let request = list_request(probe, form, *rows, continue_token)
            .ok_or(Failure::Failed(Code::WatchError, None))?;
        match exchange(transport, scheduler, request, form == Form::Metadata).await {
            Err(Failure::TooLarge) if *rows > MIN_PAGE_SIZE => {
                *rows = (*rows / 2).max(MIN_PAGE_SIZE);
            }
            result => return result,
        }
    }
}

/// A LIST page request of `probe` in `form`.
fn list_request(
    probe: Probe,
    form: Form,
    limit: u32,
    continue_token: Option<&str>,
) -> Option<ApiRequest> {
    let mut query = format!("limit={limit}");
    match form {
        Form::Cells => query.push_str("&includeObject=None"),
        Form::CellsAndMetadata => query.push_str("&includeObject=Metadata"),
        Form::CellsAndStatus => query.push_str("&includeObject=Object"),
        Form::Metadata => {}
    }
    if let Some(token) = continue_token {
        query.push_str("&continue=");
        query.push_str(&percent_encode(token));
    }
    let accept = match form {
        Form::Cells | Form::CellsAndMetadata | Form::CellsAndStatus => TABLE_MEDIA_TYPE,
        Form::Metadata => METADATA_MEDIA_TYPE,
    };
    let mut request = http::Request::get(format!("{}?{query}", probe.collection()))
        .body(Vec::new())
        .ok()?;
    request
        .headers_mut()
        .insert(header::ACCEPT, HeaderValue::from_static(accept));
    Some(request)
}

/// Percent-encodes a query value (a continue token is opaque base64, a query of a Prometheus).
pub(crate) fn percent_encode(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

/// Sends a request with a permit of the LIST scheduler and reads its body. A `metadata`
/// page is checked before its body is read: 406 and 415, or a `Content-Type` that is not
/// JSON in metadata form, fail with `watch.metadata_unsupported`.
pub(crate) async fn exchange(
    transport: &dyn ApiTransport,
    scheduler: &ListScheduler,
    request: ApiRequest,
    metadata: bool,
) -> Result<Bytes, Failure> {
    let _permit = scheduler.acquire(ListPriority::Background).await;
    let read = async {
        let response = transport.send(request).await.map_err(|error| {
            let code = error.code();
            let pushback =
                (code == Code::WatchUnreachable).then_some(Pushback { retry_after: None });
            Failure::Failed(code, pushback)
        })?;
        let status = response.status();
        if status == StatusCode::FORBIDDEN {
            return Err(Failure::Forbidden);
        }
        if status == StatusCode::NOT_FOUND {
            return Err(Failure::Failed(Code::DetailNotFound, None));
        }
        if metadata && is_metadata_refusal_status(status) {
            return Err(Failure::Failed(Code::WatchMetadataUnsupported, None));
        }
        if !status.is_success() {
            return Err(Failure::Failed(
                code_for_status(status).unwrap_or(Code::WatchError),
                pushback_of(&response),
            ));
        }
        if metadata && !metadata_media_type_ok(content_type(&response)) {
            return Err(Failure::Failed(Code::WatchMetadataUnsupported, None));
        }
        response
            .into_body()
            .collect_limited(MAX_PAGE_BYTES)
            .await
            .map_err(|error| match error {
                TransportError::BodyTooLarge { .. } => Failure::TooLarge,
                error => Failure::Failed(error.code(), None),
            })
    };
    tokio::time::timeout(PAGE_DEADLINE, read)
        .await
        .unwrap_or(Err(Failure::Failed(
            Code::WatchUnreachable,
            Some(Pushback { retry_after: None }),
        )))
}

/// The push back of a failed answer: a 429 or a 5xx, with the `Retry-After` of a 429
/// or a 503 (at most five minutes); `None` for any other status.
fn pushback_of(response: &ApiResponse) -> Option<Pushback> {
    let status = response.status();
    if status != StatusCode::TOO_MANY_REQUESTS && !status.is_server_error() {
        return None;
    }
    let retry_after = matches!(
        status,
        StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE
    )
    .then(|| retry_after(response.headers(), now_millis()))
    .flatten()
    .map(clamp_retry_after);
    Some(Pushback { retry_after })
}

/// The `Content-Type` of a response, empty when absent or not text.
fn content_type(response: &ApiResponse) -> &str {
    response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
}

// ---------------------------------------------------------------- tallies

/// The counts of a `Table` probe while its pages arrive.
#[derive(Debug, Clone)]
struct TableTally {
    probe: Probe,
    form: Form,
    /// When the probe started (Certificates: what ends within 30 days).
    now: UnixMillis,
    columns: Vec<ColumnDef>,
    nodes: NodeCounts,
    node_rows: Vec<NodeRow>,
    deployments: DeploymentCounts,
    deployment_rows: Vec<DeploymentReading>,
    unavailable_by_namespace: BTreeMap<String, u32>,
    claims: PvcCounts,
    services: ServiceCounts,
    endpoints: EndpointCounts,
    applications: ApplicationCounts,
    application_rows: Vec<ApplicationReading>,
    certificates: CertificateCounts,
    deleting: Vec<DeletingObject>,
}

impl TableTally {
    fn new(probe: Probe, form: Form, now: UnixMillis) -> Self {
        TableTally {
            probe,
            form,
            now,
            columns: Vec::new(),
            nodes: NodeCounts::default(),
            node_rows: Vec::new(),
            deployments: DeploymentCounts::default(),
            deployment_rows: Vec::new(),
            unavailable_by_namespace: BTreeMap::new(),
            claims: PvcCounts::default(),
            services: ServiceCounts::default(),
            endpoints: EndpointCounts::default(),
            applications: ApplicationCounts::default(),
            application_rows: Vec::new(),
            certificates: CertificateCounts::default(),
            deleting: Vec::new(),
        }
    }

    /// Adds one page (its columns, when it has some, replace the earlier ones).
    fn add(&mut self, page: &TablePage) {
        if let Some(columns) = &page.columns {
            self.columns = columns.clone();
        }
        for row in &page.rows {
            self.add_row(row);
            self.add_deleting(row);
        }
    }

    fn column(&self, name: &str) -> Option<usize> {
        self.columns
            .iter()
            .position(|column| column.name.eq_ignore_ascii_case(name))
    }

    fn add_row(&mut self, row: &RawRow) {
        match self.probe {
            Probe::Nodes => self.add_node(row),
            Probe::Deployments => {
                let desired = self
                    .text(row, "Ready")
                    .and_then(|ready| ready.split('/').nth(1))
                    .and_then(|desired| desired.trim().parse::<u32>().ok());
                let ready = self
                    .text(row, "Ready")
                    .and_then(|ready| ready.split('/').next())
                    .and_then(|ready| ready.trim().parse::<u32>().ok());
                let available = self.integer(row, "Available").or(ready).unwrap_or(0);
                let unavailable = desired.unwrap_or(0).saturating_sub(available);
                self.deployments.total += 1;
                if !row.meta.name.is_empty() {
                    self.deployment_rows.push(DeploymentReading {
                        key: ObjectKey {
                            kind: Kind::Resource(ResourceId::of("apps", "deployments")),
                            namespace: row.meta.namespace.clone(),
                            name: row.meta.name.clone(),
                        },
                        revision: row.meta.revision,
                    });
                }
                if unavailable > 0 {
                    self.deployments.degraded += 1;
                    self.deployments.none_available += u32::from(available == 0);
                    self.deployments.unavailable_replicas += unavailable;
                    let namespace = row.meta.namespace.clone().unwrap_or_default();
                    *self.unavailable_by_namespace.entry(namespace).or_default() += unavailable;
                    if !row.meta.name.is_empty() {
                        self.deployments.unavailable.push(UnavailableDeployment {
                            key: ObjectKey {
                                kind: Kind::Resource(ResourceId::of("apps", "deployments")),
                                namespace: row.meta.namespace.clone(),
                                name: row.meta.name.clone(),
                            },
                            desired: desired.unwrap_or(0),
                            available,
                        });
                    }
                }
            }
            Probe::PersistentVolumeClaims => match self.text(row, "Status") {
                Some("Bound") => self.claims.bound += 1,
                Some("Pending") => {
                    self.claims.pending += 1;
                    self.claims.pending_claims.push(ObjectKey {
                        kind: Kind::Resource(ResourceId::of("", "persistentvolumeclaims")),
                        namespace: row.meta.namespace.clone(),
                        name: row.meta.name.clone(),
                    });
                }
                _ => self.claims.other += 1,
            },
            Probe::Services => match self.text(row, "Type") {
                Some("ClusterIP") => self.services.cluster_ip += 1,
                Some("NodePort") => self.services.node_port += 1,
                Some("LoadBalancer") => self.services.load_balancer += 1,
                Some("ExternalName") => self.services.external_name += 1,
                _ => self.services.other += 1,
            },
            Probe::Endpoints => {
                self.endpoints.total += 1;
                let addresses = self.text(row, "Endpoints").unwrap_or_default().trim();
                if !addresses.is_empty() && addresses != "<none>" {
                    self.endpoints.ready += 1;
                }
            }
            Probe::Applications => self.add_application(row),
            Probe::Certificates => self.add_certificate(row),
            _ => {}
        }
    }

    /// Keeps the object of `row` when it is being deleted, of the kinds whose issues say
    /// that it does not go away.
    fn add_deleting(&mut self, row: &RawRow) {
        let id = match self.probe {
            Probe::PersistentVolumeClaims => ResourceId::of("", "persistentvolumeclaims"),
            Probe::Applications => argo::applications(),
            Probe::Certificates => cert_manager::certificates(),
            _ => return,
        };
        if let Some(at) = row.meta.deleting_at.filter(|_| !row.meta.name.is_empty()) {
            let key = ObjectKey {
                kind: Kind::Resource(id),
                namespace: row.meta.namespace.clone(),
                name: row.meta.name.clone(),
            };
            self.deleting.push(DeletingObject { key, at });
        }
    }

    /// One Node: counted by state, named when it is not ready, and kept as a row.
    fn add_node(&mut self, row: &RawRow) {
        let status = self.text(row, "Status").unwrap_or_default();
        let ready = status.split(',').next() == Some("Ready");
        let cordoned = status.split(',').any(|part| part == "SchedulingDisabled");
        if cordoned {
            self.nodes.scheduling_disabled += 1;
        } else if ready {
            self.nodes.ready += 1;
        } else {
            self.nodes.not_ready += 1;
        }
        // `includeObject=None`: the name is the `Name` cell.
        let name = self
            .text(row, "Name")
            .filter(|name| !name.is_empty())
            .unwrap_or(row.meta.name.as_str());
        if name.is_empty() {
            return;
        }
        let name = name.to_string();
        // A node that is not ready is named, cordoned or not
        // ("NotReady,SchedulingDisabled": a failing node is often cordoned).
        if !ready {
            self.nodes.not_ready_nodes.push(name.clone());
        }
        let facts = (self.form == Form::CellsAndStatus).then(|| self.node_facts(row));
        self.node_rows.push(NodeRow {
            name,
            ready,
            cordoned,
            facts,
        });
    }

    /// What the object of a Node tells, in a full turn.
    fn node_facts(&self, row: &RawRow) -> NodeFacts {
        let zone = ZONE_LABELS.iter().find_map(|wanted| {
            row.meta
                .labels
                .iter()
                .find(|(label, zone)| label == wanted && !zone.is_empty())
                .map(|(_, zone)| zone.clone())
        });
        NodeFacts {
            zone,
            created_at: row.meta.created_at,
            allocatable: NodeAllocatable {
                pods: self
                    .integer(row, allocatable::PODS)
                    .and_then(|pods| u16::try_from(pods).ok()),
                cpu_milli: self.text(row, allocatable::CPU).and_then(cpu_milli),
                memory_mib: self.text(row, allocatable::MEMORY).and_then(memory_mib),
            },
        }
    }

    /// One Application: counted by state, kept when it is not synced and healthy.
    fn add_application(&mut self, row: &RawRow) {
        let sync = self.word(row, argo::columns::SYNC);
        let health = self.word(row, argo::columns::HEALTH);
        if !row.meta.name.is_empty() {
            let reading = ApplicationReading {
                key: ObjectKey {
                    kind: Kind::Resource(argo::applications()),
                    namespace: row.meta.namespace.clone(),
                    name: row.meta.name.clone(),
                },
                sync: sync.clone(),
                revision: self.word(row, argo::columns::REVISION),
            };
            self.application_rows.push(reading);
        }
        let counts = &mut self.applications;
        counts.total += 1;
        match health.as_deref() {
            Some("Degraded") => counts.degraded += 1,
            Some("Missing") => counts.missing += 1,
            Some("Progressing") => counts.progressing += 1,
            Some("Suspended") => counts.suspended += 1,
            _ => {}
        }
        let out_of_sync = sync.as_deref() == Some("OutOfSync");
        if out_of_sync {
            counts.out_of_sync += 1;
        }
        let troubled = matches!(
            health.as_deref(),
            Some("Degraded" | "Missing" | "Progressing" | "Suspended")
        );
        if (troubled || out_of_sync) && !row.meta.name.is_empty() {
            counts.attention.push(ApplicationState {
                key: ObjectKey {
                    kind: Kind::Resource(argo::applications()),
                    namespace: row.meta.namespace.clone(),
                    name: row.meta.name.clone(),
                },
                sync,
                health,
            });
        }
    }

    /// One Certificate: counted, kept when it is not ready or ends within 30 days.
    fn add_certificate(&mut self, row: &RawRow) {
        let ready = self.word(row, cert_manager::columns::READY);
        let not_after = self.date(row, cert_manager::columns::EXPIRES);
        let renewal_at = self.date(row, cert_manager::columns::RENEWS);
        let counts = &mut self.certificates;
        counts.total += 1;
        let not_ready = ready.as_deref() != Some("True");
        if not_ready {
            counts.not_ready += 1;
        }
        let ending = not_after.is_some_and(|end| end - self.now < cert_manager::SOON_MILLIS);
        if ending {
            counts.expiring += 1;
        }
        if (not_ready || ending) && !row.meta.name.is_empty() {
            let message = self
                .text(row, cert_manager::columns::STATUS)
                .map(|text| clean_message(text).trim().to_string())
                .filter(|text| !text.is_empty());
            let secret = self.word(row, cert_manager::columns::SECRET);
            let never_issued = not_after.is_none()
                && self.cell(row, REVISION).is_some()
                && self.integer(row, REVISION).is_none();
            self.certificates.attention.push(CertificateState {
                key: ObjectKey {
                    kind: Kind::Resource(cert_manager::certificates()),
                    namespace: row.meta.namespace.clone(),
                    name: row.meta.name.clone(),
                },
                ready,
                secret,
                message,
                not_before: self.date(row, VALID_FROM),
                not_after,
                renewal_at,
                never_issued,
            });
        }
    }

    /// A short text cell (a state, a name), sanitized; `None` when blank.
    fn word(&self, row: &RawRow, column: &str) -> Option<String> {
        let text = match self.cell(row, column)? {
            Value::String(text) => text.clone(),
            Value::Bool(true) => "True".to_string(),
            Value::Bool(false) => "False".to_string(),
            _ => return None,
        };
        let text = kd_api::text::display_safe(text.trim()).into_owned();
        (!text.is_empty()).then_some(text)
    }

    /// A date cell (RFC 3339).
    fn date(&self, row: &RawRow, column: &str) -> Option<UnixMillis> {
        self.text(row, column)
            .and_then(|text| parse_rfc3339_millis(text).ok())
    }

    fn cell<'r>(&self, row: &'r RawRow, column: &str) -> Option<&'r Value> {
        self.column(column).and_then(|index| row.cells.get(index))
    }

    fn text<'r>(&self, row: &'r RawRow, column: &str) -> Option<&'r str> {
        self.cell(row, column).and_then(Value::as_str)
    }

    fn integer(&self, row: &RawRow, column: &str) -> Option<u32> {
        let cell = self.cell(row, column)?;
        cell.as_u64()
            .and_then(|value| u32::try_from(value).ok())
            .or_else(|| cell.as_str().and_then(|text| text.trim().parse().ok()))
    }

    fn finish(mut self) -> ProbeValue {
        let mut deleting = std::mem::take(&mut self.deleting);
        deleting.sort_by(|a, b| (a.at, &a.key).cmp(&(b.at, &b.key)));
        deleting.truncate(OVERVIEW_MAX_DELETING);
        match self.probe {
            Probe::Nodes => {
                self.nodes.not_ready_nodes.sort();
                self.nodes.not_ready_nodes.dedup();
                self.nodes
                    .not_ready_nodes
                    .truncate(OVERVIEW_MAX_NOT_READY_NODES);
                ProbeValue::Nodes {
                    counts: self.nodes,
                    rows: self.node_rows,
                }
            }
            Probe::Deployments => {
                let mut namespaces: Vec<NamespaceCount> = self
                    .unavailable_by_namespace
                    .into_iter()
                    .map(|(namespace, count)| NamespaceCount { namespace, count })
                    .collect();
                namespaces.sort_by(|first, second| {
                    second
                        .count
                        .cmp(&first.count)
                        .then_with(|| first.namespace.cmp(&second.namespace))
                });
                namespaces.truncate(OVERVIEW_TOP_NAMESPACES);
                self.deployments.top_namespaces = namespaces;
                // Those without an available replica first, then the most unavailable.
                self.deployments.unavailable.sort_by(|a, b| {
                    (a.available > 0)
                        .cmp(&(b.available > 0))
                        .then_with(|| {
                            (b.desired.saturating_sub(b.available))
                                .cmp(&a.desired.saturating_sub(a.available))
                        })
                        .then_with(|| a.key.cmp(&b.key))
                });
                self.deployments
                    .unavailable
                    .truncate(OVERVIEW_MAX_UNAVAILABLE_DEPLOYMENTS);
                ProbeValue::Deployments {
                    counts: self.deployments,
                    rows: self.deployment_rows,
                }
            }
            Probe::PersistentVolumeClaims => {
                self.claims.pending_claims.sort();
                self.claims
                    .pending_claims
                    .truncate(OVERVIEW_MAX_PENDING_CLAIMS);
                self.claims.deleting = deleting;
                ProbeValue::Claims(self.claims)
            }
            Probe::Services => ProbeValue::Services(self.services),
            Probe::Endpoints => ProbeValue::Endpoints(self.endpoints),
            Probe::Applications => {
                let rank = |state: &ApplicationState| match state.health.as_deref() {
                    Some("Degraded" | "Missing") => 0,
                    _ if state.sync.as_deref() == Some("OutOfSync") => 1,
                    _ => 2,
                };
                self.applications
                    .attention
                    .sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| a.key.cmp(&b.key)));
                self.applications
                    .attention
                    .truncate(OVERVIEW_MAX_APPLICATIONS);
                self.applications.deleting = deleting;
                ProbeValue::Applications {
                    counts: self.applications,
                    rows: self.application_rows,
                }
            }
            Probe::Certificates => {
                let now = self.now;
                let rank = |state: &CertificateState| {
                    let left = state.not_after.map(|end| end - now);
                    let failing = certificate_fails(state.ready.as_deref(), left);
                    (!failing, state.not_after.unwrap_or(UnixMillis::MAX))
                };
                self.certificates
                    .attention
                    .sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| a.key.cmp(&b.key)));
                self.certificates
                    .attention
                    .truncate(OVERVIEW_MAX_CERTIFICATES);
                self.certificates.deleting = deleting;
                ProbeValue::Certificates(self.certificates)
            }
            _ => ProbeValue::Count(0),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use serde_json::json;

    use super::*;
    use crate::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
    use crate::resources::parse_table;

    fn table(columns: &[&str], rows: &[(Option<&str>, &str, Vec<Value>)]) -> Vec<u8> {
        let columns: Vec<Value> = columns
            .iter()
            .map(|name| json!({"name": name, "type": "string", "format": "", "priority": 0}))
            .collect();
        let rows: Vec<Value> = rows
            .iter()
            .map(|(namespace, name, cells)| {
                json!({"cells": cells, "object": {"kind": "PartialObjectMetadata",
                    "metadata": {"name": name, "namespace": namespace}}})
            })
            .collect();
        json!({"kind": "Table", "apiVersion": "meta.k8s.io/v1", "metadata": {},
            "columnDefinitions": columns, "rows": rows})
        .to_string()
        .into_bytes()
    }

    /// What one `Table` page of `probe` gives, read at `now`, as the live probe reads
    /// its pages.
    fn tally_page(probe: Probe, page: &TablePage, now: UnixMillis) -> ProbeValue {
        let mut tally = TableTally::new(probe, probe.form(), now);
        tally.add(page);
        tally.finish()
    }

    fn tally(probe: Probe, body: &[u8]) -> ProbeValue {
        tally_page(probe, &parse_table(body).unwrap(), 0)
    }

    #[test]
    fn nodes_are_read_from_their_status_column() {
        let body = table(
            &["Name", "Status", "Roles"],
            &[
                (None, "a", vec![json!("a"), json!("Ready"), json!("<none>")]),
                (None, "b", vec![json!("b"), json!("NotReady"), json!("")]),
                (
                    None,
                    "c",
                    vec![json!("c"), json!("Ready,SchedulingDisabled"), json!("")],
                ),
                (None, "d", vec![json!("d"), json!("Unknown"), json!("")]),
            ],
        );
        let row = |name: &str, ready, cordoned| NodeRow {
            name: name.to_string(),
            ready,
            cordoned,
            facts: None,
        };
        assert_eq!(
            tally(Probe::Nodes, &body),
            ProbeValue::Nodes {
                counts: NodeCounts {
                    ready: 1,
                    not_ready: 2,
                    scheduling_disabled: 1,
                    not_ready_nodes: vec!["b".to_string(), "d".to_string()],
                },
                rows: vec![
                    row("a", true, false),
                    row("b", false, false),
                    row("c", true, true),
                    row("d", false, false),
                ],
            }
        );
    }

    #[test]
    fn the_rows_say_the_revision_of_each_deployment_and_application() {
        let row = |name: &str, annotations: serde_json::Value, cells: serde_json::Value| {
            json!({"cells": cells, "object": {"kind": "PartialObjectMetadata",
                "apiVersion": "meta.k8s.io/v1", "metadata": {"name": name,
                    "namespace": "checkout", "annotations": annotations}}})
        };
        let body = |columns: &[&str], rows: Vec<serde_json::Value>| {
            let columns: Vec<_> = columns
                .iter()
                .map(|name| json!({"name": name, "type": "string", "format": "", "priority": 0}))
                .collect();
            json!({"kind": "Table", "apiVersion": "meta.k8s.io/v1", "metadata": {},
                "columnDefinitions": columns, "rows": rows})
            .to_string()
            .into_bytes()
        };
        let applied = json!({"deployment.kubernetes.io/revision": "12",
            "kubectl.kubernetes.io/last-applied-configuration": "KDCANARY"});
        let deployments = body(
            &["Name", "Ready", "Up-to-date", "Available"],
            vec![
                row("api", applied, json!(["api", "3/3", 3, 3])),
                row("web", json!(null), json!(["web", "1/1", 1, 1])),
            ],
        );
        let value = tally(Probe::Deployments, &deployments);
        assert!(!format!("{value:?}").contains("KDCANARY"));
        let ProbeValue::Deployments { rows, .. } = value else {
            panic!("deployments");
        };
        let told: Vec<_> = rows
            .iter()
            .map(|row| (row.key.name.as_str(), row.revision))
            .collect();
        assert_eq!(told, [("api", Some(12)), ("web", None)]);

        let applications = body(
            &["Name", "Sync Status", "Health Status", "Revision"],
            vec![row(
                "shop",
                json!({}),
                json!(["shop", "Synced", "Healthy", "3f2a91c"]),
            )],
        );
        let ProbeValue::Applications { rows, .. } = tally(Probe::Applications, &applications)
        else {
            panic!("applications");
        };
        assert_eq!(rows[0].key.kind, Kind::Resource(argo::applications()));
        assert_eq!(rows[0].sync.as_deref(), Some("Synced"));
        assert_eq!(rows[0].revision.as_deref(), Some("3f2a91c"));
    }

    #[test]
    fn deployments_give_unavailable_replicas_by_namespace() {
        let body = table(
            &["Name", "Ready", "Up-to-date", "Available"],
            &[
                (
                    Some("checkout"),
                    "api",
                    vec![json!("api"), json!("1/5"), json!(5), json!(1)],
                ),
                (
                    Some("search"),
                    "web",
                    vec![json!("web"), json!("2/3"), json!(3), json!(2)],
                ),
                (
                    Some("search"),
                    "ok",
                    vec![json!("ok"), json!("3/3"), json!(3), json!(3)],
                ),
                (
                    Some("search"),
                    "down",
                    vec![json!("down"), json!("0/1"), json!(1), json!(0)],
                ),
                (
                    Some("search"),
                    "off",
                    vec![json!("off"), json!("0/0"), json!(0), json!(0)],
                ),
            ],
        );
        let ProbeValue::Deployments { counts, .. } = tally(Probe::Deployments, &body) else {
            panic!("deployments");
        };
        assert_eq!(counts.total, 5);
        assert_eq!(counts.degraded, 3);
        assert_eq!(counts.none_available, 1, "one that wants none lacks none");
        assert_eq!(counts.unavailable_replicas, 6);
        assert_eq!(counts.top_namespaces[0].namespace, "checkout");
        assert_eq!(counts.top_namespaces[0].count, 4);
        assert_eq!(counts.top_namespaces[1].namespace, "search");
    }

    #[test]
    fn the_objects_that_are_being_deleted_are_kept_the_oldest_first() {
        let row = |name: &str, at: Option<&str>| {
            json!({"cells": [name, "Bound"], "object": {"kind": "PartialObjectMetadata",
                "metadata": {"name": name, "namespace": "shop", "deletionTimestamp": at}}})
        };
        let body = json!({"kind": "Table", "metadata": {}, "columnDefinitions": [
                {"name": "Name", "type": "string"}, {"name": "Status", "type": "string"}],
            "rows": [row("kept", None), row("late", Some("2026-12-26T10:00:00Z")),
                row("early", Some("2026-12-25T10:00:00Z"))]})
        .to_string();
        let names = |deleting: Vec<DeletingObject>| {
            let name = |object: DeletingObject| (object.key.name, object.at);
            deleting.into_iter().map(name).collect::<Vec<_>>()
        };
        let expected = [
            ("early".to_string(), 1_798_192_800_000),
            ("late".to_string(), 1_798_279_200_000),
        ];
        for probe in [
            Probe::PersistentVolumeClaims,
            Probe::Applications,
            Probe::Certificates,
        ] {
            let deleting = match tally(probe, body.as_bytes()) {
                ProbeValue::Claims(counts) => counts.deleting,
                ProbeValue::Applications { counts, .. } => counts.deleting,
                ProbeValue::Certificates(counts) => counts.deleting,
                other => panic!("{other:?}"),
            };
            assert_eq!(names(deleting), expected, "{probe:?}");
        }
    }

    #[test]
    fn claims_services_and_endpoints_are_tallied() {
        let body = table(
            &["Name", "Status"],
            &[
                (
                    Some("batch"),
                    "cache",
                    vec![json!("cache"), json!("Pending")],
                ),
                (
                    Some("analytics"),
                    "scratch",
                    vec![json!("scratch"), json!("Pending")],
                ),
                (Some("db"), "data", vec![json!("data"), json!("Bound")]),
            ],
        );
        let ProbeValue::Claims(claims) = tally(Probe::PersistentVolumeClaims, &body) else {
            panic!("claims");
        };
        assert_eq!((claims.bound, claims.pending), (1, 2));
        assert_eq!(
            claims.pending_claims[0].namespace.as_deref(),
            Some("analytics")
        );
        assert_eq!(
            claims.pending_claims[0].kind,
            Kind::Resource(ResourceId::of("", "persistentvolumeclaims"))
        );

        let body = table(
            &["Name", "Type"],
            &[
                (Some("a"), "x", vec![json!("x"), json!("ClusterIP")]),
                (Some("a"), "y", vec![json!("y"), json!("LoadBalancer")]),
            ],
        );
        let ProbeValue::Services(services) = tally(Probe::Services, &body) else {
            panic!("services");
        };
        assert_eq!(services.total(), 2);
        assert_eq!(services.load_balancer, 1);

        let body = table(
            &["Name", "Endpoints"],
            &[
                (Some("a"), "x", vec![json!("x"), json!("10.0.0.1:80")]),
                (Some("a"), "y", vec![json!("y"), json!("<none>")]),
                (Some("a"), "z", vec![json!("z"), json!("")]),
            ],
        );
        assert_eq!(
            tally(Probe::Endpoints, &body),
            ProbeValue::Endpoints(EndpointCounts { ready: 1, total: 3 })
        );
    }

    #[test]
    fn a_count_reads_the_remaining_items() {
        let body = br#"{"kind":"PartialObjectMetadataList","metadata":{"continue":"abc","remainingItemCount":17},"items":[{"metadata":{"name":"a"}}]}"#;
        let list = parse_count(body).unwrap();
        assert_eq!(list.items.len(), 1);
        assert_eq!(list.metadata.remaining_item_count, Some(17));
        // A list in another form is dropped, whatever its kind.
        for full in [
            &br#"{"kind":"SecretList","items":[{"data":{"password":"a2Qtd2l0bmVzcw=="}}]}"#[..],
            &br#"{"kind":"ConfigMapList","items":[{"data":{"password":"a2Qtd2l0bmVzcw=="}}]}"#[..],
            &br#"{"items":[]}"#[..],
        ] {
            assert_eq!(
                parse_count(full).err(),
                Some(Code::WatchMetadataUnsupported)
            );
        }
    }

    #[test]
    fn secrets_are_never_probed() {
        for probe in Probe::ALL.into_iter().chain(Probe::CRDS) {
            assert!(!probe.collection().contains("secrets"), "{probe:?}");
        }
        assert!(Probe::OTHERS.iter().all(|probe| Probe::ALL.contains(probe)));
        // The CRD readings are cluster-wide `Table` lists of their own kind, never a
        // metadata list (a count) and never a GET of one object.
        for probe in Probe::CRDS {
            assert!(probe.reads_table(), "{probe:?}");
            assert!(probe.collection().starts_with("/apis/"), "{probe:?}");
            assert!(!probe.collection().contains("/namespaces/"), "{probe:?}");
        }
    }

    #[test]
    fn a_probe_answered_in_another_form_is_never_asked_again() {
        let mut schedule = ProbeSchedule::new();
        schedule.note(
            Probe::ConfigMaps,
            Form::Metadata,
            &ProbeResult::Failed(Code::WatchMetadataUnsupported),
            0,
        );
        let asked: Vec<Probe> = (0..500).filter_map(|_| schedule.next_probe()).collect();
        assert!(!asked.contains(&Probe::ConfigMaps));
        assert!(asked.contains(&Probe::Ingresses));
        // Another failure is asked again at its next slot.
        schedule.note(
            Probe::Roles,
            Form::Metadata,
            &ProbeResult::Failed(Code::WatchUnreachable),
            0,
        );
        let asked: Vec<Probe> = (0..80).filter_map(|_| schedule.next_probe()).collect();
        assert!(asked.contains(&Probe::Roles));
        // A new session (a new schedule) asks it again.
        let mut next_session = ProbeSchedule::new();
        let first: Vec<Probe> = (0..Probe::ALL.len())
            .filter_map(|_| next_session.next_probe())
            .collect();
        assert!(first.contains(&Probe::ConfigMaps));
    }

    #[test]
    fn a_pause_grows_with_the_push_backs_and_honours_retry_after() {
        let every = Duration::from_secs(15);
        let gap = Duration::from_secs(1);
        let busy = |retry_after| Some(Pushback { retry_after });
        let mut backoff = ProbeBackoff::default();
        // The pace at least from the first one, never one second.
        let first = backoff.wait(busy(None), gap, every);
        assert!(first >= every && first <= 2 * every, "{first:?}");
        let second = backoff.wait(busy(None), gap, every);
        assert!(second >= 2 * every && second <= 4 * every, "{second:?}");
        for _ in 0..40 {
            let wait = backoff.wait(busy(None), every, every);
            assert!(wait >= every && wait <= BACKOFF_MAX, "{wait:?}");
        }
        // A Retry-After longer than the backoff wins.
        let mut backoff = ProbeBackoff::default();
        let wait = backoff.wait(busy(Some(Duration::from_secs(120))), gap, every);
        assert!(wait >= Duration::from_secs(120), "{wait:?}");
        // An answer brings the pace back, and the next push back starts over.
        assert_eq!(backoff.wait(None, gap, every), gap);
        let again = backoff.wait(busy(None), every, every);
        assert!(again <= 2 * every, "{again:?}");
    }

    /// Runs the probe loop over `server` for `time` (paused clock); its outcomes.
    async fn run_for(
        server: &FakeApiServer,
        pacing: ProbePacing,
        time: Duration,
    ) -> Vec<ProbeOutcome> {
        let outcomes = Arc::new(Mutex::new(Vec::new()));
        let sink = {
            let outcomes = Arc::clone(&outcomes);
            move |outcome| outcomes.lock().unwrap().push(outcome)
        };
        let transport: Arc<dyn ApiTransport> = Arc::new(server.clone());
        let scheduler = Arc::new(ListScheduler::new(6));
        let run = run_probes(transport, scheduler, pacing, ServedCrds::new(), sink);
        assert!(
            tokio::time::timeout(time, run).await.is_err(),
            "the loop never ends"
        );
        outcomes.lock().unwrap().clone()
    }

    #[tokio::test(start_paused = true)]
    async fn a_count_in_another_form_is_asked_once_per_session() {
        let server = FakeApiServer::new();
        // A proxy that drops the `as=` parameters: a full list in plain JSON.
        server.always(
            RouteMatch::get(Probe::ConfigMaps.collection()),
            FakeResponse::json(
                200,
                r#"{"kind":"ConfigMapList","apiVersion":"v1","metadata":{},"items":[{"metadata":{"name":"a"},"data":{"password":"a2Qtd2l0bmVzcw=="}}]}"#,
            ),
        );
        // A server that cannot answer in metadata form.
        server.always(
            RouteMatch::get(Probe::ServiceAccounts.collection()),
            FakeResponse::status(406),
        );
        // Another media type: never read, even with a body that would count (it would
        // read 4 without the Content-Type check).
        let counted = r#"{"kind":"PartialObjectMetadataList","apiVersion":"meta.k8s.io/v1","metadata":{"remainingItemCount":3},"items":[{}]}"#;
        server.always(
            RouteMatch::get(Probe::Roles.collection()),
            FakeResponse::json(200, counted).content_type("application/yaml"),
        );
        server.always(
            RouteMatch::get(Probe::RoleBindings.collection()),
            FakeResponse::json(200, counted)
                .content_type("application/json;as=Table;g=meta.k8s.io;v=v1"),
        );
        let pacing = ProbePacing::every(Duration::from_millis(20));
        let outcomes = run_for(&server, pacing, Duration::from_secs(60)).await;
        for probe in [
            Probe::ConfigMaps,
            Probe::ServiceAccounts,
            Probe::Roles,
            Probe::RoleBindings,
        ] {
            assert_eq!(
                server.requests_to(probe.collection()).len(),
                1,
                "{probe:?} was asked again"
            );
            let results: Vec<&ProbeResult> = outcomes
                .iter()
                .filter(|outcome| outcome.probe == probe)
                .map(|outcome| &outcome.result)
                .collect();
            assert_eq!(
                results,
                [&ProbeResult::Failed(Code::WatchMetadataUnsupported)]
            );
        }
        // The other kinds go on (404 here: not served).
        assert!(server.requests_to(Probe::Ingresses.collection()).len() > 10);
        assert!(
            server
                .requests()
                .iter()
                .all(|request| !request.path.contains("secrets"))
        );
    }

    /// The first pass goes through every kind, and the one that fails is asked less and less.
    #[tokio::test(start_paused = true)]
    async fn a_kind_that_fails_does_not_hold_back_the_others() {
        let server = FakeApiServer::new();
        server.always(
            RouteMatch::get(Probe::Deployments.collection()),
            FakeResponse::kube_status(500, "InternalError", "etcd is gone"),
        );
        let outcomes = run_for(
            &server,
            ProbePacing::default(),
            Duration::from_millis(11_500),
        )
        .await;
        let read: Vec<Probe> = outcomes.iter().map(|outcome| outcome.probe).collect();
        assert_eq!(read, Probe::ALL);

        // Each other slot keeps its turn. A turn of the Deployments comes every 8 s here, and
        // their pause gets to five minutes, or half of it with the jitter.
        let pacing = ProbePacing::every(Duration::from_secs(1));
        let half_an_hour = Duration::from_secs(1_800);
        let before = server.requests_to(Probe::Deployments.collection()).len();
        let nodes = server.requests_to(Probe::Nodes.collection()).len();
        run_for(&server, pacing, half_an_hour).await;
        let asked = server.requests_to(Probe::Deployments.collection()).len() - before;
        assert!((6..=20).contains(&asked), "{asked}");
        let nodes = server.requests_to(Probe::Nodes.collection()).len() - nodes;
        assert!(nodes > 400, "{nodes}");
    }

    /// Without an answer no other kind would have one: they all wait.
    #[tokio::test(start_paused = true)]
    async fn a_connection_that_fails_holds_back_every_kind() {
        let server = FakeApiServer::new();
        for probe in Probe::ALL {
            let lost = TransportError::Unreachable {
                server: "https://kd.example".to_string(),
                reason: "no route to host".to_string(),
            };
            server.always(
                RouteMatch::get(probe.collection()),
                FakeResponse::fail(lost),
            );
        }
        run_for(&server, ProbePacing::default(), Duration::from_secs(14)).await;
        assert_eq!(server.requests().len(), 1, "{:?}", server.requests());
        // The next pauses are longer.
        run_for(&server, ProbePacing::default(), Duration::from_secs(600)).await;
        assert!(server.requests().len() < 12, "{:?}", server.requests());
    }

    #[tokio::test(start_paused = true)]
    async fn a_throttled_first_pass_waits_for_retry_after() {
        let server = FakeApiServer::new();
        for probe in Probe::ALL {
            server.always(
                RouteMatch::get(probe.collection()),
                FakeResponse::kube_status(429, "TooManyRequests", "slow down")
                    .retry_after_seconds(30),
            );
        }
        let outcomes = run_for(&server, ProbePacing::default(), Duration::from_secs(29)).await;
        // The first pass sends all twelve, and the turns that come next are those of kinds that
        // were asked less than thirty seconds ago.
        assert_eq!(server.requests().len(), 12, "{:?}", server.requests());
        assert!(
            outcomes
                .iter()
                .all(|outcome| outcome.result == ProbeResult::Failed(Code::WatchThrottled))
        );
    }

    /// The loop asks again by itself, a reading made once does not.
    #[tokio::test(start_paused = true)]
    async fn a_list_that_fails_says_whether_it_is_asked_again() {
        let server = FakeApiServer::new();
        for probe in Probe::ALL {
            let broken = FakeResponse::kube_status(500, "InternalError", "etcd is gone");
            server.always(RouteMatch::get(probe.collection()), broken);
        }
        let outcomes = run_for(&server, ProbePacing::default(), Duration::from_secs(9)).await;
        assert_eq!(
            outcomes.first().map(|outcome| &outcome.result),
            Some(&ProbeResult::Failed(Code::WatchError))
        );
        let once = read_once(&server, &ListScheduler::new(6), Probe::Nodes).await;
        assert_eq!(once, ProbeResult::Failed(Code::ReadFailed));
    }

    #[tokio::test(start_paused = true)]
    async fn a_page_over_the_cap_is_asked_again_with_fewer_rows() {
        let server = FakeApiServer::new();
        let path = Probe::Deployments.collection();
        server.always(
            RouteMatch::get(path).query("limit", "500"),
            FakeResponse::status(200)
                .content_type("application/json")
                .chunk(vec![b' '; MAX_PAGE_BYTES + 1]),
        );
        let page = table(
            &["Name", "Ready", "Up-to-date", "Available"],
            &[(
                Some("payments"),
                "api",
                vec![json!("api"), json!("1/3"), json!(3), json!(1)],
            )],
        );
        server.always(
            RouteMatch::get(path).query("limit", "250"),
            FakeResponse::json(200, std::str::from_utf8(&page).unwrap()),
        );
        let scheduler = ListScheduler::new(6);
        let result = run_once(
            &server,
            &scheduler,
            Probe::Deployments,
            Probe::Deployments.form(),
        )
        .await
        .result;
        let ProbeResult::Ready {
            value: ProbeValue::Deployments { counts, .. },
            truncated: false,
        } = result
        else {
            panic!("{result:?}");
        };
        assert_eq!(counts.top_namespaces[0].namespace, "payments");
        let requests = server.requests_to(path);
        let limits: Vec<Option<String>> = requests
            .iter()
            .map(|request| request.query_value("limit"))
            .collect();
        assert_eq!(limits, [Some("500".to_string()), Some("250".to_string())]);
        assert!(
            requests
                .iter()
                .all(|request| request.query_value("includeObject").as_deref() == Some("Metadata"))
        );
    }

    #[test]
    fn the_schedule_does_a_first_pass_then_rotates() {
        let mut schedule = ProbeSchedule::new();
        let first: Vec<Probe> = (0..Probe::ALL.len())
            .filter_map(|_| schedule.next_probe())
            .collect();
        assert_eq!(first, Probe::ALL);
        let turn: Vec<Probe> = (0..16).filter_map(|_| schedule.next_probe()).collect();
        assert_eq!(
            turn.iter().filter(|probe| **probe == Probe::Nodes).count(),
            4
        );
        assert_eq!(
            turn.iter()
                .filter(|probe| **probe == Probe::Deployments)
                .count(),
            2
        );
        assert_eq!(turn[3], Probe::Services);
        // A refused probe waits ten turns.
        schedule.note(Probe::Nodes, Form::Cells, &ProbeResult::Forbidden, 0);
        let next: Vec<Option<Probe>> = (0..8).map(|_| schedule.next_probe()).collect();
        assert_eq!(next[0], None);
        assert_eq!(next[4], None);
    }

    #[test]
    fn a_failure_keeps_an_earlier_reading() {
        let mut readings = KindReadings::default();
        let outcome = |result| ProbeOutcome {
            probe: Probe::Ingresses,
            at: 10,
            result,
        };
        assert!(apply_outcome(
            &mut readings,
            &outcome(ProbeResult::Failed(Code::WatchUnreachable))
        ));
        assert!(matches!(readings.ingresses, Reading::Failed { .. }));
        apply_outcome(
            &mut readings,
            &outcome(ProbeResult::Ready {
                value: ProbeValue::Count(18),
                truncated: false,
            }),
        );
        assert!(!apply_outcome(
            &mut readings,
            &outcome(ProbeResult::Failed(Code::WatchUnreachable))
        ));
        assert_eq!(readings.ingresses.value(), Some(&18));
        apply_outcome(&mut readings, &outcome(ProbeResult::Forbidden));
        assert_eq!(readings.ingresses, Reading::Forbidden { at: 10 });
    }

    #[test]
    fn continue_tokens_are_encoded() {
        assert_eq!(percent_encode("a+b/c="), "a%2Bb%2Fc%3D");
        let request = list_request(
            Probe::Deployments,
            Probe::Deployments.form(),
            500,
            Some("x=1"),
        )
        .unwrap();
        assert_eq!(
            request.uri().to_string(),
            "/apis/apps/v1/deployments?limit=500&includeObject=Metadata&continue=x%3D1"
        );
        assert_eq!(request.headers()[header::ACCEPT], TABLE_MEDIA_TYPE);
    }

    #[test]
    fn a_full_turn_of_the_nodes_reads_their_zone_age_and_capacity() {
        let node = |name: &str, labels: Value, allocatable: Value| {
            json!({"cells": [name, "Ready"], "object": {"kind": "Node", "apiVersion": "v1",
                "metadata": {"name": name, "labels": labels,
                    "creationTimestamp": "2025-10-08T00:00:00Z"},
                "status": {"allocatable": allocatable, "nodeInfo": {"machineID": "x"}}}})
        };
        let column = |name: &str| json!({"name": name, "type": "string", "priority": 0});
        let body = json!({"kind": "Table", "apiVersion": "meta.k8s.io/v1", "metadata": {},
        "columnDefinitions": [column("Name"), column("Status")],
        "rows": [
            node("a", json!({"topology.kubernetes.io/zone": "eu-1",
                "failure-domain.beta.kubernetes.io/zone": "old"}),
                json!({"pods": "110", "cpu": "3920m", "memory": "7875848Ki"})),
            node("b", json!({"failure-domain.beta.kubernetes.io/zone": "eu-2"}),
                json!({"pods": "many", "cpu": "4"})),
            node("c", json!({}), json!({})),
        ]})
        .to_string();
        let form = Form::CellsAndStatus;
        let page = parse_table_with(body.as_bytes(), status_columns(Probe::Nodes, form)).unwrap();
        let mut tally = TableTally::new(Probe::Nodes, form, 0);
        tally.add(&page);
        let ProbeValue::Nodes { counts, rows } = tally.finish() else {
            panic!("Nodes expected");
        };
        assert_eq!(counts.ready, 3);
        let facts = |zone: Option<&str>, pods, cpu_milli, memory_mib| {
            Some(NodeFacts {
                zone: zone.map(str::to_string),
                created_at: Some(1_759_881_600_000),
                allocatable: NodeAllocatable {
                    pods,
                    cpu_milli,
                    memory_mib,
                },
            })
        };
        let read: Vec<_> = rows.into_iter().map(|row| row.facts).collect();
        assert_eq!(
            read,
            [
                facts(Some("eu-1"), Some(110), Some(3_920), Some(7_692)),
                facts(Some("eu-2"), None, Some(4_000), None),
                facts(None, None, None, None),
            ]
        );
        // The same path and page size, another form.
        let request = list_request(Probe::Nodes, form, 500, None).unwrap();
        assert_eq!(
            request.uri().to_string(),
            "/api/v1/nodes?limit=500&includeObject=Object"
        );
        assert_eq!(request.headers()[header::ACCEPT], TABLE_MEDIA_TYPE);
    }

    #[test]
    fn the_nodes_are_read_in_full_only_when_it_teaches_something() {
        const MINUTE: UnixMillis = 60_000;
        let turn = |count: usize| ProbeResult::Ready {
            value: ProbeValue::Nodes {
                counts: NodeCounts::default(),
                rows: (0..count)
                    .map(|index| NodeRow {
                        name: format!("n{index}"),
                        ready: true,
                        cordoned: false,
                        facts: None,
                    })
                    .collect(),
            },
            truncated: false,
        };
        let full = Form::CellsAndStatus;
        let mut schedule = ProbeSchedule::new();
        let mut run = |at: UnixMillis, result: ProbeResult| {
            let form = schedule.form_of(Probe::Nodes, at);
            schedule.note(Probe::Nodes, form, &result, at);
            form
        };
        // A small cluster: always.
        assert_eq!(run(0, turn(50)), full);
        assert_eq!(run(MINUTE, turn(51)), full);
        // A larger one: not again, unless a Node came and 5 minutes passed.
        assert_eq!(run(2 * MINUTE, turn(51)), Form::Cells);
        assert_eq!(run(3 * MINUTE, turn(52)), Form::Cells);
        assert_eq!(run(5 * MINUTE, turn(52)), Form::Cells);
        assert_eq!(run(6 * MINUTE, turn(52)), full);
        assert_eq!(run(7 * MINUTE, turn(52)), Form::Cells);
        // An hour later, even if nothing changed.
        assert_eq!(run(65 * MINUTE, turn(52)), Form::Cells);
        // A full turn that fails gives way to an ordinary one.
        let failed = ProbeResult::Failed(Code::WatchUnreachable);
        assert_eq!(run(66 * MINUTE, failed), full);
        assert_eq!(run(67 * MINUTE, turn(52)), Form::Cells);
        assert_eq!(run(68 * MINUTE, turn(52)), full);
        // The right goes and comes back: the zones and the places are read at once.
        assert_eq!(run(69 * MINUTE, ProbeResult::Forbidden), Form::Cells);
        assert_eq!(run(70 * MINUTE, turn(52)), full);
    }

    #[test]
    fn each_probe_asks_only_what_it_reads() {
        // Nodes, Services and Endpoints read cells only.
        for probe in [Probe::Nodes, Probe::Services, Probe::Endpoints] {
            let request = list_request(probe, probe.form(), 500, None).unwrap();
            assert_eq!(
                request.uri().query(),
                Some("limit=500&includeObject=None"),
                "{probe:?}"
            );
            assert_eq!(request.headers()[header::ACCEPT], TABLE_MEDIA_TYPE);
        }
        let request = list_request(
            Probe::PersistentVolumeClaims,
            Probe::PersistentVolumeClaims.form(),
            500,
            None,
        )
        .unwrap();
        assert_eq!(
            request.uri().query(),
            Some("limit=500&includeObject=Metadata")
        );
        // A count asks the metadata list form only, without includeObject.
        let request =
            list_request(Probe::ClusterRoles, Probe::ClusterRoles.form(), 1, None).unwrap();
        assert_eq!(request.uri().query(), Some("limit=1"));
        assert_eq!(request.headers()[header::ACCEPT], METADATA_MEDIA_TYPE);
        // Applications: their cells and the metadata of each row.
        let request =
            list_request(Probe::Applications, Probe::Applications.form(), 500, None).unwrap();
        assert_eq!(
            request.uri().to_string(),
            "/apis/argoproj.io/v1alpha1/applications?limit=500&includeObject=Metadata"
        );
        assert_eq!(request.headers()[header::ACCEPT], TABLE_MEDIA_TYPE);
        // Certificates: the full objects, as the generic table asks them (only the
        // metadata and the two `status` paths of their columns are read).
        let request =
            list_request(Probe::Certificates, Probe::Certificates.form(), 500, None).unwrap();
        assert_eq!(
            request.uri().to_string(),
            "/apis/cert-manager.io/v1/certificates?limit=500&includeObject=Object"
        );
        assert_eq!(request.headers()[header::ACCEPT], TABLE_MEDIA_TYPE);
        assert_eq!(request.method(), http::Method::GET);
    }

    /// A served set of CRDs.
    fn served(probes: &[Probe]) -> ServedCrds {
        let served = ServedCrds::new();
        for probe in probes {
            served.set(*probe, true);
        }
        served
    }

    #[test]
    fn the_crd_readings_are_asked_only_when_served() {
        // Nothing served: never asked, and the rotation is the one without them.
        let mut schedule = ProbeSchedule::new();
        let asked: Vec<Probe> = (0..500)
            .filter_map(|_| schedule.next_served(&ServedCrds::new()))
            .collect();
        assert!(asked.iter().all(|probe| !Probe::CRDS.contains(probe)));
        // Both served: once in the first pass, right after the built-in kinds that the problems
        // are read from, then in turn in their slot.
        let both = served(&Probe::CRDS);
        let mut schedule = ProbeSchedule::new();
        let first: Vec<Probe> = (0..Probe::ALL.len() + Probe::CRDS.len())
            .filter_map(|_| {
                assert!(schedule.in_first_pass(), "at the pace of the first pass");
                schedule.next_served(&both)
            })
            .collect();
        let (of_problems, others) = Probe::ALL.split_at(3);
        assert_eq!(first, [of_problems, &Probe::CRDS, others].concat());
        assert!(!schedule.in_first_pass());
        let turns: Vec<Probe> = (0..32)
            .filter_map(|_| schedule.next_served(&both))
            .collect();
        let count = |wanted: Probe| turns.iter().filter(|probe| **probe == wanted).count();
        assert_eq!(
            (count(Probe::Applications), count(Probe::Certificates)),
            (2, 2)
        );
        assert_eq!(count(Probe::Nodes), 8, "Nodes keep their pace");
        assert_eq!(count(Probe::Deployments), 4);
        // Discovery answered during the first pass: asked at the next slot.
        let late = ServedCrds::new();
        let mut schedule = ProbeSchedule::new();
        for probe in &Probe::ALL[..5] {
            assert_eq!(schedule.next_served(&late), Some(*probe));
        }
        late.set(Probe::Certificates, true);
        assert_eq!(schedule.next_served(&late), Some(Probe::Certificates));
        assert_eq!(schedule.next_served(&late), Some(Probe::ALL[5]));
        // It found Certificates only, after it.
        let late = ServedCrds::new();
        let mut schedule = ProbeSchedule::new();
        for _ in 0..20 {
            assert_ne!(schedule.next_served(&late), Some(Probe::Certificates));
        }
        late.set(Probe::Certificates, true);
        assert_eq!(schedule.next_served(&late), Some(Probe::Certificates));
        let turns: Vec<Probe> = (0..64)
            .filter_map(|_| schedule.next_served(&late))
            .collect();
        assert!(!turns.contains(&Probe::Applications));
        // No longer served (another session would not ask it): never again.
        late.set(Probe::Certificates, false);
        let turns: Vec<Probe> = (0..64)
            .filter_map(|_| schedule.next_served(&late))
            .collect();
        assert!(!turns.contains(&Probe::Certificates));
        // A refused CRD reading waits ten turns, as the others.
        let mut schedule = ProbeSchedule::new();
        for _ in 0..Probe::ALL.len() + 2 {
            schedule.next_served(&both);
        }
        schedule.note(
            Probe::Applications,
            Form::CellsAndMetadata,
            &ProbeResult::Forbidden,
            0,
        );
        let next: Vec<Probe> = (0..16)
            .filter_map(|_| schedule.next_served(&both))
            .collect();
        assert!(!next.contains(&Probe::Applications), "{next:?}");
        assert!(next.contains(&Probe::Certificates));
    }

    #[test]
    fn discovery_says_which_crds_are_served() {
        use kd_api::resources::KindCategory;
        let kind = |group: &'static str, version: &'static str, plural: &'static str| {
            crate::kinds::resource_kind(
                &crate::kinds::KindRef::namespaced(group, version, plural, "Kind"),
                KindCategory::Custom,
            )
        };
        let served = ServedCrds::new();
        served.note_kinds(&[
            kind("argoproj.io", "v1alpha1", "applications"),
            kind("cert-manager.io", "v1beta1", "certificates"),
        ]);
        assert!(served.serves(Probe::Applications));
        assert!(
            !served.serves(Probe::Certificates),
            "another version than the path of the reading"
        );
        assert!(served.serves(Probe::Nodes), "a built-in kind always runs");
        served.note_kinds(&[]);
        assert!(!served.serves(Probe::Applications));
    }

    #[test]
    fn applications_and_certificates_keep_those_that_need_attention() {
        let body = table(
            &[
                "Name",
                "Sync Status",
                "Health Status",
                "Revision",
                "Project",
            ],
            &[
                (
                    Some("argocd"),
                    "api",
                    vec![
                        json!("api"),
                        json!("Synced"),
                        json!("Degraded"),
                        json!("a1"),
                        json!("p"),
                    ],
                ),
                (
                    Some("argocd"),
                    "web",
                    vec![
                        json!("web"),
                        json!("Synced"),
                        json!("Healthy"),
                        json!("a2"),
                        json!("p"),
                    ],
                ),
                (
                    Some("argocd"),
                    "drift",
                    vec![
                        json!("drift"),
                        json!("OutOfSync"),
                        json!("Healthy"),
                        json!(""),
                        json!("p"),
                    ],
                ),
                (
                    Some("argocd"),
                    "rollout",
                    vec![
                        json!("rollout"),
                        json!("Synced"),
                        json!("Progressing\u{202E}"),
                        json!(""),
                        json!("p"),
                    ],
                ),
            ],
        );
        let ProbeValue::Applications { counts: apps, .. } = tally(Probe::Applications, &body)
        else {
            panic!("applications");
        };
        assert_eq!(
            (
                apps.total,
                apps.degraded,
                apps.out_of_sync,
                apps.progressing
            ),
            (4, 1, 1, 1)
        );
        let names: Vec<&str> = apps
            .attention
            .iter()
            .map(|state| state.key.name.as_str())
            .collect();
        assert_eq!(names, ["api", "drift", "rollout"], "worst first");
        assert_eq!(
            apps.attention[0].key.kind,
            Kind::Resource(argo::applications())
        );
        assert_eq!(
            apps.attention[2].health.as_deref(),
            Some("Progressing"),
            "a bidi control is dropped"
        );

        // Certificates come with their full objects: only the metadata and four `status`
        // paths are read; a witness in `spec` never reaches the reading.
        let now = 1_794_643_200_000_i64;
        let day = 86_400_000_i64;
        let time = |at: i64| crate::model::time::format_rfc3339(at).unwrap_or_default();
        let certificate = |name: &str, ready: &str, message: &str, end: i64, renewal: i64| {
            json!({"cells": [name, ready, format!("{name}-tls"), "letsencrypt", message, "5d"],
                "object": {"kind": "Certificate", "apiVersion": "cert-manager.io/v1",
                    "metadata": {"name": name, "namespace": "web"},
                    "spec": {"secretName": format!("{name}-tls"),
                        "privateKey": {"rotationPolicy": "kd-witness-spec"}},
                    "status": {"notBefore": time(end - 90 * day), "notAfter": time(end),
                        "renewalTime": time(renewal)}}})
        };
        let columns: Vec<Value> = ["Name", "Ready", "Secret", "Issuer", "Status", "Age"]
            .iter()
            .map(|name| json!({"name": name, "type": "string", "format": "", "priority": 0}))
            .collect();
        let body = json!({"kind": "Table", "apiVersion": "meta.k8s.io/v1", "metadata": {},
            "columnDefinitions": columns, "rows": [
                certificate("fine", "True", "Certificate is up to date", now + 60 * day, now + 30 * day),
                certificate("soon", "True", "Certificate is up to date", now + 5 * day, now - 25 * day),
                certificate("broken", "False", "Issuing \u{1b}[31mfailed\nBearer eyJhbGciOiJIUzI1NiJ9.e30.x", now + 40 * day, now + 10 * day),
                certificate("old", "False", "Certificate expired", now - 2 * day, now - 32 * day),
            ]})
        .to_string();
        let page = parse_table_with(body.as_bytes(), CERTIFICATE_PROBE_COLUMNS).unwrap();
        let ProbeValue::Certificates(certificates) = tally_page(Probe::Certificates, &page, now)
        else {
            panic!("certificates");
        };
        assert_eq!(
            (
                certificates.total,
                certificates.not_ready,
                certificates.expiring
            ),
            (4, 2, 2)
        );
        let names: Vec<&str> = certificates
            .attention
            .iter()
            .map(|state| state.key.name.as_str())
            .collect();
        assert_eq!(
            names,
            ["old", "broken", "soon"],
            "failing first, then the soonest end"
        );
        let soon = &certificates.attention[2];
        assert_eq!(soon.not_before, Some(now - 85 * day));
        assert_eq!(soon.not_after, Some(now + 5 * day));
        assert_eq!(soon.renewal_at, Some(now - 25 * day));
        assert_eq!(soon.secret.as_deref(), Some("soon-tls"));
        let message = certificates.attention[1]
            .message
            .clone()
            .unwrap_or_default();
        assert!(
            !message.contains('\u{1b}') && !message.contains("eyJ"),
            "{message}"
        );
        assert!(!format!("{certificates:?}").contains("kd-witness-spec"));

        // Neither an end nor a revision: it was never issued.
        let waiting = |name: &str, status: Value| {
            json!({"cells": [name, "False", name, "letsencrypt", "Issuing", "5d"],
                "object": {"kind": "Certificate", "apiVersion": "cert-manager.io/v1",
                    "metadata": {"name": name, "namespace": "web"}, "status": status}})
        };
        let body = json!({"kind": "Table", "apiVersion": "meta.k8s.io/v1", "metadata": {},
        "columnDefinitions": columns, "rows": [
            waiting("a-first", json!({"nextPrivateKeySecretName": "a-first-x"})),
            waiting("b-again", json!({"revision": 3})),
            waiting("c-ends", json!({"notAfter": time(now + 40 * day)})),
        ]})
        .to_string();
        let page = parse_table_with(body.as_bytes(), CERTIFICATE_PROBE_COLUMNS).unwrap();
        let ProbeValue::Certificates(certificates) = tally_page(Probe::Certificates, &page, now)
        else {
            panic!("certificates");
        };
        let mut never: Vec<(&str, bool)> = (certificates.attention.iter())
            .map(|state| (state.key.name.as_str(), state.never_issued))
            .collect();
        never.sort();
        assert_eq!(
            never,
            [("a-first", true), ("b-again", false), ("c-ends", false)]
        );
    }

    #[test]
    fn nodes_and_deployments_name_those_concerned() {
        let body = table(
            &["Name", "Status"],
            &[
                (None, "b", vec![json!("node-b"), json!("NotReady")]),
                (None, "a", vec![json!("node-a"), json!("Unknown")]),
                (
                    None,
                    "c",
                    vec![json!("node-c"), json!("NotReady,SchedulingDisabled")],
                ),
                (None, "d", vec![json!("node-d"), json!("Ready")]),
            ],
        );
        let ProbeValue::Nodes { counts: nodes, .. } = tally(Probe::Nodes, &body) else {
            panic!("nodes");
        };
        assert_eq!(
            nodes.not_ready_nodes,
            ["node-a", "node-b", "node-c"],
            "the cordoned NotReady node too, not the ready one"
        );
        assert_eq!(
            (nodes.ready, nodes.not_ready, nodes.scheduling_disabled),
            (1, 2, 1),
            "the counts of the dashboard are unchanged"
        );
        let body = table(
            &["Name", "Ready", "Up-to-date", "Available"],
            &[
                (
                    Some("shop"),
                    "web",
                    vec![json!("web"), json!("4/6"), json!(6), json!(4)],
                ),
                (
                    Some("shop"),
                    "down",
                    vec![json!("down"), json!("0/2"), json!(2), json!(0)],
                ),
                (
                    Some("shop"),
                    "big",
                    vec![json!("big"), json!("1/9"), json!(9), json!(1)],
                ),
                (
                    Some("shop"),
                    "ok",
                    vec![json!("ok"), json!("3/3"), json!(3), json!(3)],
                ),
            ],
        );
        let ProbeValue::Deployments {
            counts: deployments,
            ..
        } = tally(Probe::Deployments, &body)
        else {
            panic!("deployments");
        };
        let listed: Vec<(&str, u32, u32)> = deployments
            .unavailable
            .iter()
            .map(|deployment| {
                (
                    deployment.key.name.as_str(),
                    deployment.available,
                    deployment.desired,
                )
            })
            .collect();
        assert_eq!(
            listed,
            [("down", 0, 2), ("big", 1, 9), ("web", 4, 6)],
            "none available first, then the most unavailable"
        );
        assert_eq!(
            deployments.unavailable[0].key.kind,
            Kind::Resource(ResourceId::of("apps", "deployments"))
        );
    }

    /// Until it was read no page says that all is well (O1).
    #[tokio::test(start_paused = true)]
    async fn a_crd_found_while_the_app_is_open_is_read_at_the_pace_of_the_first_pass() {
        let server = FakeApiServer::new();
        let transport: Arc<dyn ApiTransport> = Arc::new(server.clone());
        let scheduler = Arc::new(ListScheduler::new(6));
        let crds = ServedCrds::new();
        let pacing = ProbePacing::default();
        let run = run_probes(transport, scheduler, pacing, crds.clone(), |_| {});
        let asked = |probe: Probe| server.requests_to(probe.collection()).len();
        let watched = async {
            // The first pass is over, and a reading of the rotation has just been asked for.
            tokio::time::sleep(Duration::from_millis(28_500)).await;
            for probe in Probe::CRDS {
                crds.set(probe, true);
            }
            tokio::time::sleep(Duration::from_millis(2_500)).await;
            assert_eq!(Probe::CRDS.map(asked), [1, 1]);
            // Then the rotation goes on at its pace.
            let requests = server.requests().len();
            tokio::time::sleep(Duration::from_secs(12)).await;
            assert_eq!(server.requests().len(), requests);
            // One that was away is found again as a new one.
            crds.set(Probe::Certificates, false);
            tokio::time::sleep(Duration::from_secs(15)).await;
            crds.set(Probe::Certificates, true);
            tokio::time::sleep(Duration::from_millis(1_500)).await;
            assert_eq!(asked(Probe::Certificates), 2);
        };
        tokio::select! {
            () = run => {}
            () = watched => {}
        }
    }

    #[tokio::test(start_paused = true)]
    async fn the_crd_readings_list_their_tables_when_served() {
        let server = FakeApiServer::new();
        let apps = table(
            &["Name", "Sync Status", "Health Status"],
            &[(
                Some("argocd"),
                "drift",
                vec![json!("drift"), json!("OutOfSync"), json!("Healthy")],
            )],
        );
        server.always(
            RouteMatch::get(Probe::Applications.collection()),
            FakeResponse::json(200, std::str::from_utf8(&apps).unwrap()),
        );
        server.always(
            RouteMatch::get(Probe::Certificates.collection()),
            FakeResponse::kube_status(403, "Forbidden", "certificates is forbidden"),
        );
        let transport: Arc<dyn ApiTransport> = Arc::new(server.clone());
        let scheduler = Arc::new(ListScheduler::new(6));
        let outcomes = Arc::new(Mutex::new(Vec::new()));
        let sink = {
            let outcomes = Arc::clone(&outcomes);
            move |outcome| outcomes.lock().unwrap().push(outcome)
        };
        let run = run_probes(
            transport,
            scheduler,
            ProbePacing::every(Duration::from_millis(20)),
            served(&Probe::CRDS),
            sink,
        );
        assert!(
            tokio::time::timeout(Duration::from_secs(10), run)
                .await
                .is_err()
        );
        let outcomes = outcomes.lock().unwrap().clone();
        let mut readings = KindReadings::default();
        for outcome in &outcomes {
            apply_outcome(&mut readings, outcome);
        }
        let apps = readings.applications.value().expect("applications");
        assert_eq!(apps.attention[0].sync.as_deref(), Some("OutOfSync"));
        assert!(
            matches!(readings.certificates, Reading::Forbidden { .. }),
            "a 403 is kept as forbidden"
        );
        for request in server.requests_to(Probe::Applications.collection()) {
            assert_eq!(
                request.query_value("includeObject").as_deref(),
                Some("Metadata")
            );
            assert!(request.query_value("watch").is_none());
        }
        let refused = server.requests_to(Probe::Certificates.collection());
        assert!(!refused.is_empty());
        for request in &refused {
            assert_eq!(
                request.query_value("includeObject").as_deref(),
                Some("Object")
            );
            assert!(request.query_value("watch").is_none());
        }
        // Refused: asked again after ten turns only, so far fewer times.
        assert!(
            refused.len() * 4 < server.requests_to(Probe::Applications.collection()).len(),
            "{} refused requests",
            refused.len()
        );
        assert!(
            server
                .requests()
                .iter()
                .all(|request| !request.path.contains("secrets"))
        );
    }
}
