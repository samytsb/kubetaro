//! The generic browser: every Kubernetes kind as a table and a detail page.
//!
//! # What the UI sends and receives
//!
//! - The host discovers the kinds the cluster serves (aggregated discovery, or the
//!   legacy `/api` and `/apis`) and publishes them in a [`KindListCell`]; each change
//!   sends [`crate::Event::KindsUpdated`]. Until discovery answers (or when it fails),
//!   the list holds the kinds of the six groups.
//! - [`crate::Command::OpenKind`] opens the table of one kind: the host lists it in the
//!   server-side `Table` format (the columns of `kubectl get`) and watches it while
//!   it holds fewer than [`WATCH_ROW_LIMIT`] rows; above, the table is a snapshot
//!   ([`KindMode::Snapshot`]) refreshed by [`crate::Command::Refresh`]. The rows are
//!   published in a [`KindViewCell`]; [`crate::Event::KindTableUpdated`] says that the
//!   columns, the mode or the status changed, and [`crate::Event::ViewPublished`]
//!   with [`crate::view::TableId::Resources`] that the rows changed.
//! - Filter, sort, selection, scroll and reorder use the commands of the other tables
//!   with [`crate::view::TableId::Resources`]; the sort by a column of the server is
//!   [`crate::view::SortColumn::Cell`].
//! - [`crate::Command::CloseKind`] leaves the table (the watch stops a little later, so
//!   that coming back is instant); [`crate::Command::SetKindNamespace`] picks the
//!   namespaces ("Tous les namespaces" is an empty [`NamespaceFilter`]), kept for every
//!   kind opened next. The rows of every namespace are listed and the namespaces limit
//!   them in memory; a kind whose list of every namespace is refused (403) or too big
//!   to watch is listed in each namespace picked alone (one table per namespace, their
//!   rows merged), and, with no namespace picked, its refusal says to pick one.
//! - The host also keeps the list of the Namespaces of the cluster (metadata only,
//!   listed then watched, like any table) while it is connected: their names are the
//!   choices of the namespace token ([`KindList::namespaces`]). When that list is
//!   refused or not served, [`KindList::namespaces`] is `None`.
//! - The detail of a row is the usual [`crate::Command::OpenDetail`]: its key has the
//!   kind [`crate::Kind::Resource`] (or [`crate::Kind::Secret`], [`crate::Kind::ConfigMap`]
//!   and [`crate::Kind::Event`] for those core kinds).
//!
//! # Safety
//!
//! Rows hold the cells the server computed and sanitized metadata only (labels, owners,
//! creation time; never an annotation value outside the allowlist, never
//! `last-applied-configuration`). Secrets are listed in the `Table` format, which never
//! carries a value, and their detail stays metadata-only. Rows live in memory only: no
//! store, no log.

use std::sync::Arc;

use arc_swap::ArcSwap;
use serde::{Deserialize, Serialize};

use crate::codes::Code;
use crate::key::{Kind, ObjectKey};
use crate::rows::Severity;
use crate::time::UnixMillis;
use crate::usage::Meters;
use crate::view::{HasKey, ListView, NamespaceFilter, TableId, TableSnapshot, ViewMarks};
use crate::volume_usage::VolumeUse;

/// Most rows a table is watched with; above, the table is a snapshot with "Rafraîchir".
pub const WATCH_ROW_LIMIT: usize = 5_000;

/// Most rows a snapshot keeps (pages beyond are not asked).
pub const SNAPSHOT_ROW_LIMIT: usize = 50_000;

/// Page size of the lists of the generic browser.
pub const KIND_PAGE_SIZE: u32 = 500;

/// How long the watch of a kind goes on after its page was left, in milliseconds.
pub const KIND_LINGER_MS: i64 = 30_000;

// ------------------------------------------------------------------ kinds

/// The identity of one API resource: a stable hash of its group and plural name.
///
/// It is the same in every context and every run (FNV-1a), so a UI can keep it in its
/// state across a context switch. [`KindList::get`] gives the full description.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ResourceId(pub u64);

impl ResourceId {
    /// The identity of `plural` in `group` (`""` for the core group).
    pub fn of(group: &str, plural: &str) -> ResourceId {
        // FNV-1a, 64 bits: simple, stable and good enough for a few hundred resources.
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for byte in group.bytes().chain(*b"/").chain(plural.bytes()) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        ResourceId(hash)
    }
}

/// The sections of the sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KindCategory {
    /// Pods, Deployments, StatefulSets, DaemonSets, ReplicaSets, ReplicationControllers,
    /// Jobs, CronJobs.
    Workloads,
    /// Services, Endpoints, EndpointSlices, Ingresses, IngressClasses, NetworkPolicies
    /// ("Réseau").
    Network,
    /// ConfigMaps, Secrets, HPAs, PDBs, ResourceQuotas, LimitRanges, PriorityClasses,
    /// RuntimeClasses, Leases, Mutating and ValidatingWebhookConfigurations.
    Config,
    /// PersistentVolumeClaims, PersistentVolumes, StorageClasses, CSIDrivers, CSINodes,
    /// VolumeAttachments ("Stockage").
    Storage,
    /// Nodes, Namespaces, Events, CustomResourceDefinitions (the sidebar lists the
    /// CustomResourceDefinitions first in "Custom resources", as Lens does),
    /// APIServices, FlowSchemas, PriorityLevelConfigurations.
    Cluster,
    /// ServiceAccounts, Roles, ClusterRoles, RoleBindings, ClusterRoleBindings,
    /// CertificateSigningRequests ("Contrôle d'accès").
    Access,
    /// The releases of Helm ([`crate::helm`]): the core builds them from the labels of
    /// the Secrets of Helm.
    Helm,
    /// Every kind defined by a CRD, grouped by API group ("Ressources personnalisées").
    Custom,
}

impl KindCategory {
    /// The sections in the order of the group files of kd-core. The sidebar draws them
    /// in its own order, "Cluster" first (the UI's `ui::kinds::SECTIONS`).
    pub const ALL: [KindCategory; 8] = [
        KindCategory::Workloads,
        KindCategory::Network,
        KindCategory::Config,
        KindCategory::Storage,
        KindCategory::Cluster,
        KindCategory::Access,
        KindCategory::Helm,
        KindCategory::Custom,
    ];

    /// The stable string form (its serde form), also the end of its catalog key.
    pub fn as_str(self) -> &'static str {
        match self {
            KindCategory::Workloads => "workloads",
            KindCategory::Network => "network",
            KindCategory::Config => "config",
            KindCategory::Storage => "storage",
            KindCategory::Cluster => "cluster",
            KindCategory::Access => "access",
            KindCategory::Helm => "helm",
            KindCategory::Custom => "custom",
        }
    }
}

/// One kind the cluster serves, as the generic browser shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceKind {
    /// Its identity ([`ResourceId::of`] of its group and plural).
    pub id: ResourceId,
    /// The kind of its object keys: [`Kind::Resource`] with `id`, or the engine kind
    /// for the kinds the engine already knows (Pods, Secrets, ConfigMaps, Events, the
    /// ESO kinds).
    pub kind: Kind,
    /// The Kubernetes kind (`Deployment`), never translated.
    pub name: String,
    /// API group, empty for the core group.
    pub group: String,
    /// The preferred version (`v1`).
    pub version: String,
    /// The plural name in URLs (`deployments`).
    pub plural: String,
    /// Whether objects live in a namespace.
    pub namespaced: bool,
    /// The `list` verb is served.
    pub can_list: bool,
    /// The `watch` verb is served.
    pub can_watch: bool,
    /// The sidebar section.
    pub category: KindCategory,
    /// The kind has its own page (Pods): the generic table is not shown for it. The
    /// ESO kinds have generic tables too, beside the External Secrets view.
    pub dedicated_page: bool,
}

impl ResourceKind {
    /// `apiVersion` of the objects: `v1` or `apps/v1`.
    pub fn api_version(&self) -> String {
        if self.group.is_empty() {
            self.version.clone()
        } else {
            format!("{}/{}", self.group, self.version)
        }
    }

    /// Whether this is the core Secret resource (listed and watched in metadata form
    /// only; its values are read only on request).
    pub fn is_secret(&self) -> bool {
        self.group.is_empty() && self.plural == "secrets"
    }
}

/// Every kind the cluster serves, in sidebar order (section, then name).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct KindList {
    /// The kinds.
    pub kinds: Vec<ResourceKind>,
    /// When discovery answered (`None` before).
    pub discovered_at: Option<UnixMillis>,
    /// Discovery failed: the code (the sidebar still shows the known kinds).
    pub failure: Option<Code>,
    /// The namespaces of the cluster, sorted, from the Namespace list the host keeps
    /// (metadata only): `None` until it is listed, and while listing Namespaces is
    /// refused or not served (the namespace token then offers the namespaces seen in
    /// the rows and the default namespace of the context).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespaces: Option<Vec<String>>,
}

impl KindList {
    /// The kind of an identity.
    pub fn get(&self, id: ResourceId) -> Option<&ResourceKind> {
        self.kinds.iter().find(|kind| kind.id == id)
    }

    /// The kind whose object keys have `kind` (the first one).
    pub fn by_kind(&self, kind: Kind) -> Option<&ResourceKind> {
        self.kinds.iter().find(|candidate| candidate.kind == kind)
    }

    /// The kinds of one sidebar section, in order.
    pub fn in_category(&self, category: KindCategory) -> impl Iterator<Item = &ResourceKind> {
        self.kinds
            .iter()
            .filter(move |kind| kind.category == category)
    }
}

// ------------------------------------------------------------------ table data

/// The type of a column of the server (`columnDefinitions[].type`), which decides how
/// it sorts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColumnType {
    /// `integer`.
    Integer,
    /// `number`.
    Number,
    /// `boolean`.
    Boolean,
    /// A time: `date`, or the `Age` column (shown as an age, sorted by time).
    Date,
    /// `string` and anything else.
    String,
}

/// One column of a generic table (`columnDefinitions[]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnDef {
    /// The header, as the server names it (`Ready`, `Up-to-date`), never translated.
    pub name: String,
    /// How the column sorts.
    pub column_type: ColumnType,
    /// `format` (`name`, `date`, ...), may be empty.
    pub format: String,
    /// 0 for the columns `kubectl get` shows, above for `-o wide` only.
    pub priority: u32,
}

/// One cell of a generic table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cell", content = "value", rename_all = "snake_case")]
pub enum CellValue {
    /// No value (`null`, or a row shorter than the columns).
    Empty,
    /// Text, already sanitized (`display_safe`).
    Text(String),
    /// An integer.
    Integer(i64),
    /// A number.
    Number(f64),
    /// A boolean.
    Bool(bool),
    /// A time; the UI shows it as an age.
    Date(UnixMillis),
}

/// An owner reference of a row (`metadata.ownerReferences[]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnerLink {
    /// Kubernetes kind of the owner (`ReplicaSet`).
    pub kind: String,
    /// Name of the owner.
    pub name: String,
    /// `uid` of the owner.
    pub uid: String,
    /// `controller: true`.
    pub controller: bool,
}

/// One row of the generic table of a kind.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GenericRow {
    /// Key of the object.
    pub key: ObjectKey,
    /// `metadata.uid` (children are found by the uid of their owner).
    pub uid: Option<String>,
    /// `metadata.resourceVersion` (a change of the open Secret hides its values).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_version: Option<String>,
    /// The cells, in the order of [`KindView::columns`].
    pub cells: Vec<CellValue>,
    /// How many of the first cells are of priority 0 (the columns shown by default).
    pub primary_cells: u16,
    /// `metadata.creationTimestamp`.
    pub created_at: Option<UnixMillis>,
    /// `metadata.deletionTimestamp`: the object is being deleted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleting_at: Option<UnixMillis>,
    /// Severity from the hook of the kind ([`Severity::Unknown`] by default).
    pub severity: Severity,
    /// The saved views the row belongs to, from the hook of the kind (by default its
    /// severity: `Failing`, `Warning`).
    #[serde(default)]
    pub marks: ViewMarks,
    /// `metadata.labels`, sorted by key.
    pub labels: Vec<(String, String)>,
    /// `metadata.ownerReferences`.
    pub owners: Vec<OwnerLink>,
    /// The CPU and memory of a Node: used, asked for by its Pods, offered. Empty for the
    /// other kinds.
    #[serde(default, skip_serializing_if = "Meters::is_empty")]
    pub meters: Meters,
    /// How full the volume of a PersistentVolumeClaim is. `None` for the other kinds, and until
    /// the Prometheus of the context was read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<VolumeUse>,
    /// Deleted while the order is frozen.
    pub deleted: bool,
}

impl HasKey for GenericRow {
    fn key(&self) -> &ObjectKey {
        &self.key
    }

    fn deleted(&self) -> bool {
        self.deleted
    }
}

impl GenericRow {
    /// The cell of the column named `name` (case-insensitive), given the columns of the
    /// view.
    pub fn cell_named<'a>(&'a self, columns: &[ColumnDef], name: &str) -> Option<&'a CellValue> {
        let index = columns
            .iter()
            .position(|column| column.name.eq_ignore_ascii_case(name))?;
        self.cells.get(index)
    }
}

/// How the table of a kind is kept up to date.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum KindMode {
    /// No kind open.
    Closed,
    /// The first list is running.
    Loading {
        /// Rows received so far.
        received: u32,
    },
    /// Listed, then watched: every change shows.
    Watching,
    /// More than [`WATCH_ROW_LIMIT`] rows: a snapshot taken at `taken_at`, refreshed
    /// by [`crate::Command::Refresh`] ("Rafraîchir").
    Snapshot {
        /// When the list ended.
        taken_at: UnixMillis,
        /// The snapshot stopped at [`SNAPSHOT_ROW_LIMIT`] rows.
        truncated: bool,
    },
}

/// Whether the table of a kind could be read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum KindStatus {
    /// Read (or being read).
    Ok,
    /// 403 on the list: "Vue limitée" with the `kubectl auth can-i` command.
    Forbidden {
        /// The verb refused (`list`).
        verb: String,
    },
    /// Not connected: the table cannot be read.
    Offline,
    /// Another failure (transport, server error), retried with a backoff.
    Failed {
        /// The code.
        code: Code,
    },
}

/// The published view of the generic table: the kind, its columns, its mode and the
/// rows (filtered, sorted, frozen by the core like the other tables).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KindView {
    /// The open kind, `None` when no generic table is open.
    pub kind: Option<ResourceId>,
    /// The namespaces the rows are limited to (those picked for every list, for a
    /// namespaced kind), empty for "Tous les namespaces" and for a cluster-scoped kind.
    pub namespace: NamespaceFilter,
    /// The namespaces the rows were listed in: empty for every namespace, else what the other
    /// namespaces hold is not known (the kind is refused for the whole cluster).
    #[serde(default)]
    pub scope: NamespaceFilter,
    /// The columns, priority 0 first.
    pub columns: Vec<ColumnDef>,
    /// How many of the first columns are of priority 0 (shown by default; the others
    /// through the column chooser of the list).
    pub primary_columns: usize,
    /// `false` after a 406 on `as=Table`: the columns are name, namespace and age only.
    pub table_format: bool,
    /// How the rows are kept up to date.
    pub mode: KindMode,
    /// Whether they could be read.
    pub status: KindStatus,
    /// The namespaces of the rows listed, sorted (the choices of the namespace token,
    /// with those of the other lists).
    pub namespaces: Vec<String>,
    /// The saved views of the kind after "All", from its hook (none: no view tabs).
    #[serde(default)]
    pub views: Vec<ListView>,
    /// The rows (filter, sort, freeze, selection) with their generations.
    pub table: TableSnapshot<GenericRow>,
}

impl KindView {
    /// No kind open.
    pub fn closed() -> KindView {
        KindView {
            kind: None,
            namespace: NamespaceFilter::all(),
            scope: NamespaceFilter::all(),
            columns: Vec::new(),
            primary_columns: 0,
            table_format: true,
            mode: KindMode::Closed,
            status: KindStatus::Ok,
            namespaces: Vec::new(),
            views: Vec::new(),
            table: TableSnapshot::empty(TableId::Resources),
        }
    }

    /// Nothing was read and the first list does not go on (refused, offline, failed): what
    /// the kind holds is not known, not even that it is empty.
    pub fn unread(&self) -> bool {
        self.mode == KindMode::Loading { received: 0 } && self.status != KindStatus::Ok
    }
}

impl Default for KindView {
    fn default() -> Self {
        KindView::closed()
    }
}

// ------------------------------------------------------------------ detail

/// One extra line of the "Résumé" tab of a generic kind, added by the hook of its
/// group (`Stratégie: RollingUpdate`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SummaryField {
    /// Catalog key of the label (`kinds.field.strategy`).
    pub label: String,
    /// The value, a Kubernetes word or a number, sanitized; never translated.
    pub value: String,
}

/// How a related object is related to the object of the detail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelationKind {
    /// An owner (`ownerReferences`), nearest first.
    Owner,
    /// An object it owns, among the loaded kinds.
    Child,
    /// Another relation given by the hook of its group (a Service and its Pods, a PVC
    /// and its PV, a binding and its role).
    Related,
}

/// One related object of a generic kind, shown in "Related" in the Overview of its
/// detail.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelatedObject {
    /// How it is related.
    pub relation: RelationKind,
    /// Catalog key of a finer label (`kinds.relation.selects`), if any.
    pub label: Option<String>,
    /// Kubernetes kind (`ReplicaSet`).
    pub kind_name: String,
    /// Namespace, `None` for a cluster-scoped object.
    pub namespace: Option<String>,
    /// Name.
    pub name: String,
    /// The key to open its detail, when its kind is known.
    pub key: Option<ObjectKey>,
}

/// The "Résumé" and the relations of an object of the generic browser, from one GET of
/// the object (a Secret: a metadata-only GET).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceSummary {
    /// The Kubernetes kind (`Deployment`).
    pub kind_name: String,
    /// `apiVersion` (`apps/v1`).
    pub api_version: String,
    /// Severity from the hook of the kind.
    pub severity: Severity,
    /// `status.conditions`, when the object has some.
    pub conditions: Vec<crate::detail::ConditionView>,
    /// Lines added by the hook of its group.
    pub fields: Vec<SummaryField>,
    /// Owners, children and other relations.
    pub relations: Vec<RelatedObject>,
    /// The declared ports, each with a "Forward" button when it is TCP: the
    /// `spec.ports` of a Service, the container ports of the Pod template of a
    /// Deployment or a StatefulSet (each with its container); empty for other kinds.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ports: Vec<crate::detail::PortView>,
    /// Read in metadata form only (Secrets): nothing but the metadata is shown.
    pub metadata_only: bool,
    /// A Certificate of cert-manager: its issuance chain, read from the tables its
    /// detail holds; `None` for any other kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issuance: Option<Box<cert_manager::IssuanceChain>>,
    /// A workload whose Pods are read together ([`crate::detail::reads_pod_logs`]): its
    /// Pods, as the core holds them; `None` for any other kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pods: Option<Box<crate::detail::WorkloadPods>>,
    /// A Helm release: its history, from the labels of its Secrets; `None` for any other
    /// kind (and before it is read).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<Box<crate::helm::ReleaseSummary>>,
    /// An Argo CD Application: what it deploys, and what it deployed; `None` for any other
    /// kind (and before it is read).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub application: Option<Box<crate::application::ApplicationDepth>>,
    /// A Rollout of Argo Rollouts: where its new version stands; `None` for any other kind
    /// (and before it is read).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollout: Option<Box<crate::argo_rollout::RolloutDepth>>,
    /// An ApplicationSet of Argo CD: the Applications it made, and why not more; `None` for
    /// any other kind (and before it is read).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub application_set: Option<Box<crate::application_set::ApplicationSetDepth>>,
}

// ------------------------------------------------------------------ Argo CD

/// Argo CD: what the hooks of kd-core and a UI share (the Applications list in the
/// generic table of their kind; their "Why?" reads the summary of an Application).
pub mod argo {
    use super::ResourceId;
    use crate::rows::Severity;

    /// The API group of Argo CD.
    pub const GROUP: &str = "argoproj.io";

    /// The version of the Applications that the app reads.
    pub const VERSION: &str = "v1alpha1";

    /// The plural of Applications.
    pub const APPLICATIONS: &str = "applications";

    /// The id of the Applications kind.
    pub fn applications() -> ResourceId {
        ResourceId::of(GROUP, APPLICATIONS)
    }

    /// The severity of an Application from its sync and health statuses: a degraded or
    /// missing health fails, out of sync or suspended needs attention, progressing is in
    /// progress, synced and healthy is fine.
    pub fn application_severity(sync: Option<&str>, health: Option<&str>) -> Severity {
        match (sync, health) {
            (_, Some("Degraded" | "Missing")) => Severity::Failing,
            (Some("OutOfSync"), _) | (_, Some("Suspended")) => Severity::Warning,
            (_, Some("Progressing")) => Severity::Progressing,
            (Some("Synced"), Some("Healthy")) => Severity::Healthy,
            _ => Severity::Unknown,
        }
    }

    /// The columns of the `Table` of Applications (the printer columns of the CRD).
    pub mod columns {
        /// `.status.sync.status`.
        pub const SYNC: &str = "Sync Status";
        /// `.status.health.status`.
        pub const HEALTH: &str = "Health Status";
        /// `.status.sync.revision`.
        pub const REVISION: &str = "Revision";
        /// `.spec.project`.
        pub const PROJECT: &str = "Project";
    }

    /// Catalog keys of the summary fields of an Application (`kinds.field.argo_…`).
    pub mod fields {
        /// The project.
        pub const PROJECT: &str = "kinds.field.argo_project";
        /// Cluster and namespace of the destination.
        pub const DESTINATION: &str = "kinds.field.argo_destination";
        /// Repository, path or chart, and target revision.
        pub const SOURCE: &str = "kinds.field.argo_source";
        /// The sync status.
        pub const SYNC: &str = "kinds.field.argo_sync";
        /// The revision synced.
        pub const REVISION: &str = "kinds.field.argo_revision";
        /// The health status.
        pub const HEALTH: &str = "kinds.field.argo_health";
        /// The message of the health status.
        pub const HEALTH_MESSAGE: &str = "kinds.field.argo_health_message";
        /// The automated sync policy.
        pub const AUTO_SYNC: &str = "kinds.field.argo_auto_sync";
        /// The phase of the last operation.
        pub const OPERATION: &str = "kinds.field.argo_operation";
        /// The message of the last operation.
        pub const OPERATION_MESSAGE: &str = "kinds.field.argo_operation_message";
        /// When the last operation ended.
        pub const OPERATION_FINISHED: &str = "kinds.field.argo_operation_finished";
        /// A condition: `Type : message`.
        pub const CONDITION: &str = "kinds.field.argo_condition";
        /// A managed resource that is not synced or not healthy.
        pub const RESOURCE: &str = "kinds.field.argo_resource";
        /// How many more resources are not drawn.
        pub const MORE_RESOURCES: &str = "kinds.field.argo_more_resources";
    }
}

// ------------------------------------------------------------- cert-manager

/// cert-manager: what the hooks of kd-core and a UI share (the Certificates list in the
/// generic table of their kind; their "Why?" reads the summary of a Certificate).
pub mod cert_manager {
    use serde::{Deserialize, Serialize};

    use super::ResourceId;
    use crate::codes::Code;
    use crate::key::ObjectKey;
    use crate::rows::Severity;
    use crate::time::UnixMillis;

    /// The API group of cert-manager.
    pub const GROUP: &str = "cert-manager.io";

    /// The version of the Certificates that the app reads.
    pub const VERSION: &str = "v1";

    /// The API group of the ACME orders and challenges of cert-manager.
    pub const ACME_GROUP: &str = "acme.cert-manager.io";

    /// The plural of Certificates.
    pub const CERTIFICATES: &str = "certificates";

    /// The id of the Certificates kind.
    pub fn certificates() -> ResourceId {
        ResourceId::of(GROUP, CERTIFICATES)
    }

    /// The plural of CertificateRequests.
    pub const CERTIFICATE_REQUESTS: &str = "certificaterequests";

    /// The plural of the ACME Orders.
    pub const ORDERS: &str = "orders";

    /// The plural of the ACME Challenges.
    pub const CHALLENGES: &str = "challenges";

    /// The id of the CertificateRequests kind.
    pub fn certificate_requests() -> ResourceId {
        ResourceId::of(GROUP, CERTIFICATE_REQUESTS)
    }

    /// The id of the Orders kind.
    pub fn orders() -> ResourceId {
        ResourceId::of(ACME_GROUP, ORDERS)
    }

    /// The id of the Challenges kind.
    pub fn challenges() -> ResourceId {
        ResourceId::of(ACME_GROUP, CHALLENGES)
    }

    /// Most Challenges of one Order in the issuance chain (the others are counted).
    pub const MAX_CHALLENGES: usize = 10;

    /// Under this time left (7 days), a Certificate is urgent: its row fails.
    pub const URGENT_MILLIS: i64 = 7 * 86_400_000;

    /// Under this time left (30 days), a Certificate is to watch: cert-manager renews a
    /// 90-day certificate 30 days before its end, so a renewed one never comes this
    /// close.
    pub const SOON_MILLIS: i64 = 30 * 86_400_000;

    /// The columns of the `Table`s of cert-manager: the printer columns of the CRDs
    /// (Certificates, CertificateRequests, Orders, Challenges), then the two read from
    /// `status` of a Certificate by kd-core (the CRD prints no expiry).
    pub mod columns {
        /// `.status.conditions[Ready].status`: `True`, `False` or `Unknown`.
        pub const READY: &str = "Ready";
        /// `.spec.secretName`.
        pub const SECRET: &str = "Secret";
        /// `.spec.issuerRef.name` (priority 1).
        pub const ISSUER: &str = "Issuer";
        /// `.status.conditions[Ready].message` (priority 1).
        pub const STATUS: &str = "Status";
        /// `.status.notAfter`, read by kd-core: when the certificate expires.
        pub const EXPIRES: &str = "Expires";
        /// `.status.renewalTime`, read by kd-core: when cert-manager renews it.
        pub const RENEWS: &str = "Renews";
        /// A CertificateRequest: `.status.conditions[Approved].status`.
        pub const APPROVED: &str = "Approved";
        /// A CertificateRequest: `.status.conditions[Denied].status`.
        pub const DENIED: &str = "Denied";
        /// An Order or a Challenge: `.status.state` (`pending`, `valid`, `invalid`...).
        pub const STATE: &str = "State";
        /// An Order or a Challenge: `.status.reason` (priority 1).
        pub const REASON: &str = "Reason";
        /// A Challenge: `.spec.dnsName`.
        pub const DOMAIN: &str = "Domain";
    }

    /// Catalog keys of the summary fields of a Certificate (`kinds.field.cert_…`).
    pub mod fields {
        /// `Ready` and its reason: `False (Expired)`.
        pub const READY: &str = "kinds.field.cert_ready";
        /// The message of the `Ready` condition.
        pub const READY_MESSAGE: &str = "kinds.field.cert_ready_message";
        /// The message of the `Issuing` condition, while an issuance runs or fails.
        pub const ISSUING: &str = "kinds.field.cert_issuing";
        /// How many issuances failed in a row.
        pub const FAILED_ATTEMPTS: &str = "kinds.field.cert_failed_attempts";
        /// When the last issuance failed.
        pub const LAST_FAILURE: &str = "kinds.field.cert_last_failure";
        /// The Secret the certificate is stored in.
        pub const SECRET: &str = "kinds.field.cert_secret";
        /// `ClusterIssuer letsencrypt-prod`.
        pub const ISSUER: &str = "kinds.field.cert_issuer";
        /// The common name.
        pub const COMMON_NAME: &str = "kinds.field.cert_common_name";
        /// The DNS names, joined.
        pub const DNS_NAMES: &str = "kinds.field.cert_dns_names";
        /// When the certificate became valid.
        pub const NOT_BEFORE: &str = "kinds.field.cert_not_before";
        /// When it expires.
        pub const NOT_AFTER: &str = "kinds.field.cert_not_after";
        /// When cert-manager renews it.
        pub const RENEWAL: &str = "kinds.field.cert_renewal";
        /// The revision (issuances so far).
        pub const REVISION: &str = "kinds.field.cert_revision";
        /// The type of an issuer: `ACME`, `CA`, `Vault`, `SelfSigned`...
        pub const ISSUER_TYPE: &str = "kinds.field.cert_issuer_type";
        /// The server of an ACME or Vault issuer.
        pub const ISSUER_SERVER: &str = "kinds.field.cert_issuer_server";
    }

    /// How the table of one kind of the issuance chain was read.
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(tag = "read", rename_all = "snake_case")]
    pub enum ChainRead {
        /// Not listed yet.
        Loading,
        /// Listed (and watched).
        Listed,
        /// Refused (403); `resource` is `plural.group`, for `kubectl auth can-i`.
        Forbidden {
            /// The verb refused (`list`, `watch`).
            verb: String,
            /// `plural.group`.
            resource: String,
        },
        /// Another failure, retried by the table.
        Failed {
            /// What failed.
            code: Code,
        },
        /// Not served by the cluster (or without `list`): nothing was asked.
        Unavailable {
            /// `plural.group`.
            resource: String,
        },
    }

    /// The CertificateRequest of the chain, from its `Table` row.
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct RequestStep {
        /// The object.
        pub key: ObjectKey,
        /// From the hook (`Denied` fails, `Ready` `False` needs attention).
        pub severity: Severity,
        /// `metadata.creationTimestamp`.
        pub created_at: Option<UnixMillis>,
        /// `Approved`: `True`, `False`, or none yet.
        pub approved: Option<String>,
        /// `Denied`: `True` when refused.
        pub denied: Option<String>,
        /// `Ready`: `True`, `False` or `Unknown`.
        pub ready: Option<String>,
        /// The message of `Ready` (sanitized).
        pub message: Option<String>,
    }

    /// The ACME Order of the chain, from its `Table` row.
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct OrderStep {
        /// The object.
        pub key: ObjectKey,
        /// From the hook (its `State`).
        pub severity: Severity,
        /// `metadata.creationTimestamp`.
        pub created_at: Option<UnixMillis>,
        /// `State`: `pending`, `ready`, `valid`, `invalid`, `errored`...
        pub state: Option<String>,
        /// `Reason` (sanitized).
        pub reason: Option<String>,
    }

    /// One ACME Challenge of the Order of the chain, from its `Table` row.
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct ChallengeStep {
        /// The object.
        pub key: ObjectKey,
        /// From the hook (its `State`).
        pub severity: Severity,
        /// `Domain`: the DNS name it proves.
        pub domain: Option<String>,
        /// `State`.
        pub state: Option<String>,
        /// `Reason` (sanitized).
        pub reason: Option<String>,
    }

    /// The issuance chain of a Certificate: its newest CertificateRequest, the ACME
    /// Order that request owns and the Challenges of that Order, linked by owner uid;
    /// states and messages are the printer columns of the CRDs (no CSR, certificate or
    /// challenge key is read).
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct IssuanceChain {
        /// How the CertificateRequests were read.
        pub requests_read: ChainRead,
        /// The newest CertificateRequest the Certificate owns.
        pub request: Option<RequestStep>,
        /// How many older ones it owns.
        pub older_requests: u32,
        /// How the Orders were read.
        pub orders_read: ChainRead,
        /// The newest Order the request owns (none: not ACME, or not created yet).
        pub order: Option<OrderStep>,
        /// How the Challenges were read.
        pub challenges_read: ChainRead,
        /// The Challenges of the Order, worst first, at most [`MAX_CHALLENGES`].
        pub challenges: Vec<ChallengeStep>,
        /// How many more Challenges the Order has.
        pub more_challenges: u32,
    }

    impl IssuanceChain {
        /// The severities of the steps: request, Order, Challenges.
        pub fn severities(&self) -> Vec<Severity> {
            let mut severities: Vec<Severity> =
                self.request.iter().map(|step| step.severity).collect();
            severities.extend(self.order.iter().map(|step| step.severity));
            severities.extend(self.challenges.iter().map(|step| step.severity));
            severities
        }

        /// The worst severity of its steps (`Healthy` without step).
        pub fn worst(&self) -> Severity {
            self.severities()
                .into_iter()
                .max()
                .unwrap_or(Severity::Healthy)
        }
    }
}

// ------------------------------------------------------------------ cells

/// A shared cell holding the latest published value of `T` (lock-free reads).
///
/// The host calls [`SharedCell::publish`]; the UI calls [`SharedCell::load`] each
/// frame. Cloning shares the cell. It has no serde form: it is a handle.
#[derive(Debug, Clone)]
pub struct SharedCell<T> {
    current: Arc<ArcSwap<T>>,
}

impl<T: Default> Default for SharedCell<T> {
    fn default() -> Self {
        SharedCell {
            current: Arc::new(ArcSwap::from_pointee(T::default())),
        }
    }
}

impl<T> SharedCell<T> {
    /// A cell holding `value`.
    pub fn new(value: T) -> Self {
        SharedCell {
            current: Arc::new(ArcSwap::from_pointee(value)),
        }
    }

    /// The latest published value.
    pub fn load(&self) -> Arc<T> {
        self.current.load_full()
    }

    /// Replaces the published value.
    pub fn publish(&self, value: T) {
        self.current.store(Arc::new(value));
    }
}

/// The cell of the discovered kinds.
pub type KindListCell = SharedCell<KindList>;

/// The cell of the generic table.
pub type KindViewCell = SharedCell<KindView>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resource_ids_are_stable_and_distinct() {
        let deployments = ResourceId::of("apps", "deployments");
        assert_eq!(deployments, ResourceId::of("apps", "deployments"));
        assert_ne!(deployments, ResourceId::of("", "deployments"));
        assert_ne!(ResourceId::of("a", "bc"), ResourceId::of("ab", "c"));
    }

    #[test]
    fn health_and_sync_give_the_severity_of_an_application() {
        use argo::application_severity;
        let severity = |sync, health| application_severity(Some(sync), Some(health));
        assert_eq!(severity("Synced", "Healthy"), Severity::Healthy);
        assert_eq!(severity("Synced", "Degraded"), Severity::Failing);
        assert_eq!(severity("OutOfSync", "Missing"), Severity::Failing);
        assert_eq!(severity("OutOfSync", "Healthy"), Severity::Warning);
        assert_eq!(severity("Synced", "Suspended"), Severity::Warning);
        assert_eq!(severity("Synced", "Progressing"), Severity::Progressing);
        assert_eq!(severity("Unknown", "Unknown"), Severity::Unknown);
        assert_eq!(application_severity(None, None), Severity::Unknown);
    }

    #[test]
    fn generic_kind_keys_round_trip_through_json() {
        let key = ObjectKey::namespaced(
            Kind::Resource(ResourceId::of("apps", "deployments")),
            "payments",
            "api",
        );
        let json = serde_json::to_string(&key).unwrap_or_default();
        assert_eq!(serde_json::from_str::<ObjectKey>(&json).ok(), Some(key));
    }

    #[test]
    fn cells_are_found_by_column_name() {
        let columns = vec![ColumnDef {
            name: "Ready".to_string(),
            column_type: ColumnType::String,
            format: String::new(),
            priority: 0,
        }];
        let row = GenericRow {
            key: ObjectKey::cluster(Kind::Resource(ResourceId(1)), "a"),
            uid: None,
            resource_version: None,
            cells: vec![CellValue::Text("1/1".to_string())],
            primary_cells: 1,
            created_at: None,
            deleting_at: None,
            severity: Severity::Unknown,
            marks: Default::default(),
            labels: Vec::new(),
            owners: Vec::new(),
            volume: None,
            meters: Default::default(),
            deleted: false,
        };
        assert_eq!(
            row.cell_named(&columns, "ready"),
            Some(&CellValue::Text("1/1".to_string()))
        );
    }
}
