//! The per-kind hooks of the generic browser: one file per group of the
//! sidebar, so that each group grows on its own.
//!
//! | File | Section | Kinds |
//! |---|---|---|
//! | `workloads.rs` | Workloads | Pods, Deployments, StatefulSets, DaemonSets, ReplicaSets, ReplicationControllers, Jobs, CronJobs |
//! | `network.rs` | Réseau | Services, Endpoints, EndpointSlices, Ingresses, IngressClasses, NetworkPolicies |
//! | `config.rs` | Configuration | ConfigMaps, Secrets, HPAs, PDBs, ResourceQuotas, LimitRanges, PriorityClasses, RuntimeClasses, Leases, Mutating and ValidatingWebhookConfigurations |
//! | `storage.rs` | Stockage | PersistentVolumeClaims, PersistentVolumes, StorageClasses, CSIDrivers, CSINodes, VolumeAttachments |
//! | `cluster.rs` | Cluster | Nodes, Namespaces, Events, CustomResourceDefinitions, APIServices, FlowSchemas, PriorityLevelConfigurations |
//! | `access.rs` | Contrôle d'accès | ServiceAccounts, Roles, ClusterRoles, RoleBindings, ClusterRoleBindings, CertificateSigningRequests |
//! | `argo.rs` | Ressources personnalisées | Argo CD: Applications, ApplicationSets, AppProjects |
//! | `cert_manager.rs` | Ressources personnalisées | cert-manager: Certificates, CertificateRequests, Issuers, ClusterIssuers, Orders, Challenges |
//! | `external_secrets.rs` | Ressources personnalisées | External Secrets: SecretStores, ClusterSecretStores |
//! | `helm.rs` | Helm | The releases of Helm, read from the labels of its Secrets ([`crate::helm`]) |
//!
//! Every kind a CRD defines goes to "Ressources personnalisées" with the default hooks
//! ([`DefaultKinds`]), but those of Argo CD and cert-manager and the stores of External Secrets,
//! which have their own (`argo.rs`, [`ArgoKinds`]; `cert_manager.rs`, [`CertManagerKinds`];
//! `external_secrets.rs`, [`SecretStoreKinds`]).
//!
//! # How a group adds behaviour
//!
//! Its file implements [`KindEnricher`] for one unit struct. Every method has a
//! default that does nothing; a group overrides the ones it needs and matches on
//! `kind.plural` inside:
//! - [`KindEnricher::kinds`]: the kinds of the group, in sidebar order (this list also
//!   decides the section of a discovered kind, and is the kind list of a cluster whose
//!   discovery failed);
//! - [`KindEnricher::severity`]: the severity of a row, from its `Table` cells (the
//!   default sort puts the worst first);
//! - [`KindEnricher::views`] and [`KindEnricher::view_marks`]: the saved views of the
//!   list of a kind (the tabs of its main bar) and the views of a row, from its cells
//!   and its severity (by default `Failing` and `Warning`, for the kinds whose severity
//!   can say so);
//! - [`KindEnricher::summary_fields`]: extra lines of the "Résumé" tab, from the full
//!   object JSON (already sanitized: no annotation outside the allowlist, no
//!   `managedFields`, no Secret data);
//! - [`KindEnricher::ports`]: the declared ports, drawn with a "Forward" button each
//!   (the `spec.ports` of a Service, the container ports of the Pod template of a
//!   Deployment or a StatefulSet);
//! - [`KindEnricher::relations`]: related objects for "Related" in the Overview of the
//!   detail (owners and children by owner uid are found generically);
//! - [`KindEnricher::preferred_columns`]: the columns shown by default, in order;
//! - [`KindEnricher::status_columns`]: columns read from the `status` of the object,
//!   for a kind whose server table lacks them (the expiry of Certificates). Their kind
//!   is listed with the full objects (`includeObject=Object`); only these paths of
//!   `status` are kept.
//!
//! The hooks are plain functions of their inputs: no I/O, no state of their own.

mod access;
pub mod argo;
pub mod cert_manager;
mod cluster;
mod config;
mod external_secrets;
pub mod helm;
mod network;
mod storage;
mod workloads;

use kd_api::detail::PortView;
use kd_api::resources::{
    CellValue, ColumnDef, ColumnType, GenericRow, KindCategory, KindList, RelatedObject,
    RelationKind, ResourceId, ResourceKind, SummaryField,
};
use kd_api::rows::Severity;
use kd_api::view::{ListView, ViewMarks};
use kd_api::{Kind, ObjectKey};
use serde_json::Value;

use crate::model::{PodIndex, State};

pub use self::access::AccessKinds;
pub use self::argo::ArgoKinds;
pub use self::cert_manager::CertManagerKinds;
pub use self::cluster::ClusterKinds;
pub use self::config::ConfigKinds;
pub(crate) use self::config::parse_quantity;
pub use self::external_secrets::SecretStoreKinds;
pub use self::helm::HelmKinds;
pub use self::network::NetworkKinds;
pub(crate) use self::network::{SERVICE_NAME_LABEL, Selector};
pub use self::storage::StorageKinds;
pub use self::workloads::WorkloadKinds;

/// One kind a group shows, as written in its file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KindRef {
    /// API group, `""` for the core group.
    pub group: &'static str,
    /// The version used when discovery is not available.
    pub version: &'static str,
    /// Plural name in URLs.
    pub plural: &'static str,
    /// Kubernetes kind.
    pub kind: &'static str,
    /// Whether objects live in a namespace.
    pub namespaced: bool,
}

impl KindRef {
    /// A namespaced kind.
    pub const fn namespaced(
        group: &'static str,
        version: &'static str,
        plural: &'static str,
        kind: &'static str,
    ) -> KindRef {
        KindRef {
            group,
            version,
            plural,
            kind,
            namespaced: true,
        }
    }

    /// A cluster-scoped kind.
    pub const fn cluster(
        group: &'static str,
        version: &'static str,
        plural: &'static str,
        kind: &'static str,
    ) -> KindRef {
        KindRef {
            group,
            version,
            plural,
            kind,
            namespaced: false,
        }
    }
}

/// A column read from the `status` of the full object ([`KindEnricher::status_columns`]):
/// it follows the columns of the server, its cells follow theirs.
#[derive(Debug, Clone, Copy)]
pub struct StatusColumn {
    /// The header, in the words of the server columns (`Expires`).
    pub name: &'static str,
    /// Its type: a `Date` reads an RFC 3339 text.
    pub column_type: ColumnType,
    /// The path inside `status` (`["notAfter"]`).
    pub path: &'static [&'static str],
    /// 0 for the default columns, 1 for those the column chooser adds.
    pub priority: u32,
    /// What finds the cell when no path does, from an object that holds the `status` and the
    /// `spec.strategy` only (the step of a Rollout); [`Self::path`] is then empty.
    pub cell: Option<fn(&Value) -> Value>,
}

impl StatusColumn {
    /// The column definition, as if the server had sent it.
    pub fn definition(&self) -> ColumnDef {
        ColumnDef {
            name: self.name.to_string(),
            column_type: self.column_type,
            format: String::new(),
            priority: self.priority,
        }
    }
}

/// The cells of one row, read by column name.
#[derive(Debug, Clone, Copy)]
pub struct RowCells<'a> {
    /// The columns of the table.
    pub columns: &'a [ColumnDef],
    /// The cells, in column order.
    pub cells: &'a [CellValue],
    /// When the row arrived, for a severity that depends on a time (the expiry of a
    /// Certificate); `None` when unknown. The severity is not computed again as time
    /// passes: a row changes, or the list is read again.
    pub now: Option<kd_api::UnixMillis>,
}

impl<'a> RowCells<'a> {
    /// The cell of a column (case-insensitive name).
    pub fn cell(&self, name: &str) -> Option<&'a CellValue> {
        let index = self
            .columns
            .iter()
            .position(|column| column.name.eq_ignore_ascii_case(name))?;
        self.cells.get(index)
    }

    /// The text of a column, when it holds text.
    pub fn text(&self, name: &str) -> Option<&'a str> {
        match self.cell(name)? {
            CellValue::Text(text) => Some(text.as_str()),
            _ => None,
        }
    }

    /// The time of a column, when it holds one.
    pub fn date(&self, name: &str) -> Option<kd_api::UnixMillis> {
        match self.cell(name)? {
            CellValue::Date(at) => Some(*at),
            _ => None,
        }
    }

    /// The integer of a column, when it holds one (a text holding a number is read
    /// too).
    pub fn integer(&self, name: &str) -> Option<i64> {
        match self.cell(name)? {
            CellValue::Integer(value) => Some(*value),
            CellValue::Text(text) => text.trim().parse().ok(),
            _ => None,
        }
    }
}

/// What the relations hook may read: the engine state (Pods, ESO objects), its Pod
/// index, the discovered kinds and the rows of the generic tables loaded now.
#[derive(Debug, Clone, Copy)]
pub struct RelationContext<'a> {
    /// The engine state.
    pub state: &'a State,
    /// The Pods by node, service account and claim.
    pub pods: &'a PodIndex,
    /// The discovered kinds.
    pub kinds: &'a KindList,
    /// The rows of the generic tables loaded now (the open one and the lingering ones).
    pub rows: &'a [GenericRow],
}

/// The group Kubernetes moved every kind out of (`extensions/v1beta1`): old objects still name
/// it.
const MOVED_GROUP: &str = "extensions";

impl RelationContext<'_> {
    /// The key of the object a reference names with its `apiVersion` (`apps/v1`, `v1`): the
    /// kind of this group only. Without a group to look in, the first kind of this name
    /// ([`Self::key_of`]).
    pub fn key_in(
        &self,
        api_version: Option<&str>,
        kind_name: &str,
        namespace: Option<&str>,
        name: &str,
    ) -> Option<ObjectKey> {
        let group = api_version
            .filter(|version| !version.is_empty())
            .map(|version| version.split_once('/').map_or("", |(group, _)| group));
        match group {
            None | Some(MOVED_GROUP) => self.key_of(kind_name, namespace, name),
            Some(group) => self.served_key(group, kind_name, namespace, name),
        }
    }

    /// The key of an object of a Kubernetes kind (`ReplicaSet`) and name, when the kind
    /// is discovered: the first kind of this name, whatever its group.
    pub fn key_of(
        &self,
        kind_name: &str,
        namespace: Option<&str>,
        name: &str,
    ) -> Option<ObjectKey> {
        let kind = self
            .kinds
            .kinds
            .iter()
            .find(|candidate| candidate.name == kind_name)?;
        let namespace = if kind.namespaced { namespace } else { None };
        Some(ObjectKey {
            kind: kind.kind,
            namespace: namespace.map(str::to_string),
            name: name.to_string(),
        })
    }

    /// The key of an object of the API group `group`, a kind and a name, when the cluster
    /// serves this kind of this group: another group can have a kind of the same name.
    pub fn served_key(
        &self,
        group: &str,
        kind_name: &str,
        namespace: Option<&str>,
        name: &str,
    ) -> Option<ObjectKey> {
        let kind = self
            .kinds
            .kinds
            .iter()
            .find(|candidate| candidate.name == kind_name && candidate.group == group)?;
        let namespace = match kind.namespaced {
            true => Some(namespace?.to_string()),
            false => None,
        };
        Some(ObjectKey {
            kind: kind.kind,
            namespace,
            name: name.to_string(),
        })
    }

    /// A related Pod (from the Pod index), ready for "Related".
    pub fn pod(&self, key: &ObjectKey, label: &str) -> RelatedObject {
        RelatedObject {
            relation: RelationKind::Related,
            label: Some(label.to_string()),
            kind_name: "Pod".to_string(),
            namespace: key.namespace.clone(),
            name: key.name.clone(),
            key: Some(key.clone()),
        }
    }
}

/// The hooks of one group of kinds. Every method has a default that does nothing.
pub trait KindEnricher: Sync {
    /// The sidebar section of the group.
    fn category(&self) -> KindCategory;

    /// The kinds of the group, in sidebar order.
    fn kinds(&self) -> &'static [KindRef];

    /// The severity of a row from its `Table` cells ([`Severity::Unknown`] by default).
    fn severity(&self, kind: &ResourceKind, row: RowCells<'_>) -> Severity {
        let _ = (kind, row);
        Severity::Unknown
    }

    /// The saved views of the list of a kind after "All" (none: the list has no view
    /// tabs). The default is none; a group lists [`FAILING_WARNING`] (or one of them)
    /// for the kinds whose severity can be failing or warning.
    fn views(&self, kind: &ResourceKind) -> &'static [ListView] {
        let _ = kind;
        &[]
    }

    /// The saved views a row belongs to (besides "All"), from its cells and its
    /// severity: by default `Failing` and `Warning` from the severity.
    fn view_marks(&self, kind: &ResourceKind, row: RowCells<'_>, severity: Severity) -> ViewMarks {
        let _ = (kind, row);
        severity_marks(severity)
    }

    /// Extra lines of the "Résumé" tab, from the full object (sanitized).
    fn summary_fields(&self, kind: &ResourceKind, object: &Value) -> Vec<SummaryField> {
        let _ = (kind, object);
        Vec::new()
    }

    /// The declared ports of the object (sanitized), each drawn with a "Forward" button
    /// when it is TCP: none by default.
    fn ports(&self, kind: &ResourceKind, object: &Value) -> Vec<PortView> {
        let _ = (kind, object);
        Vec::new()
    }

    /// Related objects for "Related", besides owners and children.
    fn relations(
        &self,
        kind: &ResourceKind,
        object: &Value,
        context: &RelationContext<'_>,
    ) -> Vec<RelatedObject> {
        let _ = (kind, object, context);
        Vec::new()
    }

    /// The columns shown by default, by name and in order; `None` keeps the priority-0
    /// columns of the server.
    fn preferred_columns(&self, kind: &ResourceKind) -> Option<&'static [&'static str]> {
        let _ = kind;
        None
    }

    /// Columns read from the `status` of the object, after those of the server; none
    /// by default (the list then asks for the metadata only).
    fn status_columns(&self, kind: &ResourceKind) -> &'static [StatusColumn] {
        let _ = kind;
        &[]
    }
}

/// The views of a kind whose severity can be failing or warning.
pub const FAILING_WARNING: &[ListView] = &[ListView::Failing, ListView::Warning];

/// The views of a kind whose severity can only warn.
pub const WARNING: &[ListView] = &[ListView::Warning];

/// The views of a kind whose severity can only fail.
pub const FAILING: &[ListView] = &[ListView::Failing];

/// The default views of a row: `Failing` or `Warning`, from its severity.
pub fn severity_marks(severity: Severity) -> ViewMarks {
    ViewMarks::NONE
        .with_if(ListView::Failing, severity == Severity::Failing)
        .with_if(ListView::Warning, severity == Severity::Warning)
}

/// The hooks of the kinds a CRD defines: all defaults.
#[derive(Debug, Clone, Copy, Default)]
pub struct DefaultKinds;

impl KindEnricher for DefaultKinds {
    fn category(&self) -> KindCategory {
        KindCategory::Custom
    }

    fn kinds(&self) -> &'static [KindRef] {
        &[]
    }
}

static WORKLOADS: WorkloadKinds = WorkloadKinds;
static NETWORK: NetworkKinds = NetworkKinds;
static CONFIG: ConfigKinds = ConfigKinds;
static STORAGE: StorageKinds = StorageKinds;
static CLUSTER: ClusterKinds = ClusterKinds;
static ACCESS: AccessKinds = AccessKinds;
static ARGO: ArgoKinds = ArgoKinds;
static CERT_MANAGER: CertManagerKinds = CertManagerKinds;
static SECRET_STORES: SecretStoreKinds = SecretStoreKinds;
static HELM: HelmKinds = HelmKinds;
static DEFAULT: DefaultKinds = DefaultKinds;

/// The six groups, in sidebar order.
pub fn groups() -> [&'static dyn KindEnricher; 6] {
    [&WORKLOADS, &NETWORK, &CONFIG, &STORAGE, &CLUSTER, &ACCESS]
}

/// The group that lists `plural` of `group`, if any.
pub fn group_of(group: &str, plural: &str) -> Option<&'static dyn KindEnricher> {
    groups().into_iter().find(|enricher| {
        enricher
            .kinds()
            .iter()
            .any(|kind| kind.group == group && kind.plural == plural)
    })
}

/// The hooks of a kind: its group, the Argo CD hooks for `argoproj.io`, the
/// cert-manager hooks for its two groups, those of the stores of External Secrets, those of
/// the Helm releases, or the defaults (other CRD kinds).
pub fn enricher_for(kind: &ResourceKind) -> &'static dyn KindEnricher {
    if let Some(group) = group_of(&kind.group, &kind.plural) {
        return group;
    }
    match kind.group.as_str() {
        argo::ARGO_GROUP => &ARGO,
        cert_manager::GROUP | cert_manager::ACME_GROUP => &CERT_MANAGER,
        ESO_GROUP if matches!(&*kind.plural, "secretstores" | "clustersecretstores") => {
            &SECRET_STORES
        }
        helm::GROUP if crate::helm::is_releases(kind) => &HELM,
        _ => &DEFAULT,
    }
}

/// API groups that Kubernetes itself serves. A discovered kind of one of these groups
/// that no group file lists is not shown (PodTemplates, ControllerRevisions,
/// ValidatingAdmissionPolicies, CSIStorageCapacities, the `events.k8s.io` copy of the
/// Events...); a kind of any other group comes from a CRD or an aggregated API and goes
/// to "Ressources personnalisées".
pub const KUBERNETES_GROUPS: &[&str] = &[
    "",
    "admissionregistration.k8s.io",
    "apiextensions.k8s.io",
    "apiregistration.k8s.io",
    "apps",
    "authentication.k8s.io",
    "authorization.k8s.io",
    "autoscaling",
    "batch",
    "certificates.k8s.io",
    "coordination.k8s.io",
    "discovery.k8s.io",
    "events.k8s.io",
    "flowcontrol.apiserver.k8s.io",
    "internal.apiserver.k8s.io",
    "metrics.k8s.io",
    "networking.k8s.io",
    "node.k8s.io",
    "policy",
    "rbac.authorization.k8s.io",
    "resource.k8s.io",
    "scheduling.k8s.io",
    "storage.k8s.io",
    "storagemigration.k8s.io",
];

/// The API group of External Secrets (the engine follows some of its kinds).
pub const ESO_GROUP: &str = "external-secrets.io";

/// Whether the objects of a kind tell the secrets a tool found: the reports of Trivy about what
/// is written in the images. Trivy masks them, and the app does not count on it: they are not a
/// Secret, so nothing would hide a value. The app does not show the kind, and no reader takes
/// it (X2 of `docs/behaviour.md`).
pub fn tells_secrets_found(group: &str, plural: &str) -> bool {
    group == kd_api::scans::TRIVY_GROUP && plural.contains("secretreport")
}

/// The sidebar section of a discovered kind, `None` when it is not shown: the section
/// of the group file that lists it (the Lens section of a built-in kind), else
/// "Ressources personnalisées" for a group Kubernetes does not serve itself.
pub fn category_of(group: &str, plural: &str) -> Option<KindCategory> {
    if tells_secrets_found(group, plural) {
        return None;
    }
    if let Some(enricher) = group_of(group, plural) {
        return Some(enricher.category());
    }
    if KUBERNETES_GROUPS.contains(&group) {
        None
    } else {
        Some(KindCategory::Custom)
    }
}

/// The kind of the object keys of a resource: the engine kind for the kinds the engine
/// knows, else [`Kind::Resource`].
pub fn engine_kind(group: &str, plural: &str) -> Kind {
    match (group, plural) {
        ("", "pods") => Kind::Pod,
        ("", "secrets") => Kind::Secret,
        ("", "configmaps") => Kind::ConfigMap,
        ("", "events") => Kind::Event,
        (ESO_GROUP, "externalsecrets") => Kind::ExternalSecret,
        (ESO_GROUP, "secretstores") => Kind::SecretStore,
        (ESO_GROUP, "clustersecretstores") => Kind::ClusterSecretStore,
        _ => Kind::Resource(ResourceId::of(group, plural)),
    }
}

/// Whether a kind has its own page instead of a generic table: Pods (the page under
/// Workloads). The ESO kinds are listed with the other custom resources (the UI opens
/// the External Secrets view from the ExternalSecrets entry).
pub fn has_dedicated_page(group: &str, plural: &str) -> bool {
    group.is_empty() && plural == "pods"
}

/// The [`ResourceKind`] of a kind written in a group file (all verbs served).
pub fn resource_kind(kind: &KindRef, category: KindCategory) -> ResourceKind {
    ResourceKind {
        id: ResourceId::of(kind.group, kind.plural),
        kind: engine_kind(kind.group, kind.plural),
        name: kind.kind.to_string(),
        group: kind.group.to_string(),
        version: kind.version.to_string(),
        plural: kind.plural.to_string(),
        namespaced: kind.namespaced,
        can_list: true,
        can_watch: true,
        category,
        dedicated_page: has_dedicated_page(kind.group, kind.plural),
    }
}

/// Every kind of the six groups, in sidebar order, then the releases of Helm: the kind
/// list of a cluster whose discovery failed.
pub fn builtin_kinds() -> Vec<ResourceKind> {
    let mut kinds: Vec<ResourceKind> = groups()
        .into_iter()
        .flat_map(|enricher| {
            enricher
                .kinds()
                .iter()
                .map(move |kind| resource_kind(kind, enricher.category()))
        })
        .collect();
    crate::helm::add_releases(&mut kinds);
    kinds
}

/// A summary line, for the group hooks: `label` is a catalog key.
pub fn field(label: &str, value: impl Into<String>) -> SummaryField {
    SummaryField {
        label: label.to_string(),
        value: kd_api::text::display_safe(&value.into()).into_owned(),
    }
}

/// One declared port of `entry`, for the group hooks: a Service port (`number` is
/// `port`) or a container port (`containerPort`, with the name of its `container` for a
/// Pod template). `None` without a port of 1 to 65535. The texts are made safe to
/// display; the protocol is `TCP` when absent.
fn port_view(entry: &Value, number: &str, container: Option<&str>) -> Option<PortView> {
    let port_of = |value: Option<&Value>| {
        value
            .and_then(Value::as_u64)
            .and_then(|port| u16::try_from(port).ok())
            .filter(|port| *port > 0)
    };
    let safe = |text: &str| kd_api::text::display_safe(text).into_owned();
    let target_port = match entry.get("targetPort") {
        Some(Value::String(name)) if !name.is_empty() => Some(safe(name)),
        Some(Value::Number(number)) => Some(number.to_string()),
        _ => None,
    };
    Some(PortView {
        name: text_at(entry, &["name"])
            .filter(|name| !name.is_empty())
            .map(safe),
        port: port_of(entry.get(number))?,
        target_port,
        protocol: text_at(entry, &["protocol"])
            .filter(|protocol| !protocol.is_empty())
            .map_or_else(|| "TCP".to_string(), safe),
        node_port: port_of(entry.get("nodePort")),
        container: container.map(safe),
    })
}

/// The text at a JSON path (`["spec", "strategy", "type"]`), for the group hooks.
pub fn text_at<'a>(object: &'a Value, path: &[&str]) -> Option<&'a str> {
    value_at(object, path)?.as_str()
}

/// The value at a JSON path, for the group hooks.
pub fn value_at<'a>(object: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter()
        .try_fold(object, |current, part| current.get(part))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_listed_kind_has_its_section_and_custom_groups_go_last() {
        assert_eq!(
            category_of("apps", "deployments"),
            Some(KindCategory::Workloads)
        );
        assert_eq!(
            category_of("networking.k8s.io", "ingresses"),
            Some(KindCategory::Network)
        );
        assert_eq!(category_of("", "secrets"), Some(KindCategory::Config));
        assert_eq!(
            category_of("storage.k8s.io", "storageclasses"),
            Some(KindCategory::Storage)
        );
        assert_eq!(category_of("", "nodes"), Some(KindCategory::Cluster));
        assert_eq!(
            category_of("rbac.authorization.k8s.io", "clusterroles"),
            Some(KindCategory::Access)
        );
        assert_eq!(
            category_of("coordination.k8s.io", "leases"),
            Some(KindCategory::Config)
        );
        assert_eq!(
            category_of("cert-manager.io", "certificates"),
            Some(KindCategory::Custom)
        );
        // A built-in kind that no group file lists stays hidden.
        assert_eq!(category_of("events.k8s.io", "events"), None);
        assert_eq!(category_of("apps", "controllerrevisions"), None);
    }

    #[test]
    fn engine_kinds_map_the_kinds_the_engine_knows() {
        assert_eq!(engine_kind("", "secrets"), Kind::Secret);
        assert_eq!(
            engine_kind(ESO_GROUP, "externalsecrets"),
            Kind::ExternalSecret
        );
        assert_eq!(
            engine_kind("apps", "deployments"),
            Kind::Resource(ResourceId::of("apps", "deployments"))
        );
        assert!(has_dedicated_page("", "pods"));
        assert!(!has_dedicated_page("apps", "deployments"));
        assert!(!has_dedicated_page(ESO_GROUP, "externalsecrets"));
    }

    #[test]
    fn builtin_kinds_hold_the_six_groups_in_order() {
        let kinds = builtin_kinds();
        assert_eq!(kinds.first().map(|kind| kind.plural.as_str()), Some("pods"));
        assert!(
            kinds
                .iter()
                .any(|kind| kind.plural == "clusterrolebindings")
        );
        let positions: Vec<usize> = KindCategory::ALL[..6]
            .iter()
            .filter_map(|category| kinds.iter().position(|kind| kind.category == *category))
            .collect();
        assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));
    }

    /// The views of a row come from its cells: the rollout of a Deployment, the sync
    /// and health of an Application, the `Ready` and expiry of a Certificate; other
    /// kinds read their severity. A kind without severity has no view.
    #[test]
    fn rows_belong_to_the_views_their_hook_reads() {
        let column = |name: &str| ColumnDef {
            name: name.to_string(),
            column_type: ColumnType::String,
            format: String::new(),
            priority: 0,
        };
        let marks = |group: &str, plural: &str, names: &[&str], cells: Vec<CellValue>, now| {
            let kind = builtin_kinds()
                .into_iter()
                .find(|kind| kind.group == group && kind.plural == plural)
                .unwrap_or_else(|| ResourceKind {
                    group: group.to_string(),
                    plural: plural.to_string(),
                    ..builtin_kinds()[0].clone()
                });
            let columns: Vec<ColumnDef> = names.iter().map(|name| column(name)).collect();
            let row = RowCells {
                columns: &columns,
                cells: &cells,
                now,
            };
            let enricher = enricher_for(&kind);
            let severity = enricher.severity(&kind, row);
            (
                enricher.views(&kind),
                enricher.view_marks(&kind, row, severity),
            )
        };
        let text = |value: &str| CellValue::Text(value.to_string());
        let (views, rollout) = marks(
            "apps",
            "deployments",
            &["Name", "Ready", "Up-to-date", "Available"],
            vec![
                text("web"),
                text("1/3"),
                CellValue::Integer(2),
                CellValue::Integer(1),
            ],
            None,
        );
        assert_eq!(views, [ListView::Unavailable, ListView::Progressing]);
        assert!(rollout.contains(ListView::Unavailable));
        assert!(rollout.contains(ListView::Progressing));
        let (_, steady) = marks(
            "apps",
            "deployments",
            &["Name", "Ready", "Up-to-date", "Available"],
            vec![
                text("web"),
                text("3/3"),
                CellValue::Integer(3),
                CellValue::Integer(3),
            ],
            None,
        );
        assert_eq!(steady, ViewMarks::NONE);

        let (views, app) = marks(
            argo::ARGO_GROUP,
            argo::APPLICATIONS,
            &["Name", argo::columns::SYNC, argo::columns::HEALTH],
            vec![text("web"), text("OutOfSync"), text("Degraded")],
            None,
        );
        assert_eq!(
            views,
            [
                ListView::Degraded,
                ListView::OutOfSync,
                ListView::Progressing
            ]
        );
        assert!(app.contains(ListView::Degraded) && app.contains(ListView::OutOfSync));
        assert!(!app.contains(ListView::Progressing));

        let now = 1_800_000_000_000;
        let day = 86_400_000;
        let (views, certificate) = marks(
            cert_manager::GROUP,
            cert_manager::CERTIFICATES,
            &["Name", "Ready", "Expires"],
            vec![text("web"), text("True"), CellValue::Date(now + 3 * day)],
            Some(now),
        );
        assert_eq!(views, [ListView::NotReady, ListView::Expiring]);
        assert!(certificate.contains(ListView::Expiring));
        assert!(!certificate.contains(ListView::NotReady));
        let (_, later) = marks(
            cert_manager::GROUP,
            cert_manager::CERTIFICATES,
            &["Name", "Ready", "Expires"],
            vec![text("web"), text("False"), CellValue::Date(now + 60 * day)],
            Some(now),
        );
        assert!(later.contains(ListView::NotReady) && !later.contains(ListView::Expiring));

        // A claim never warns: it fails or waits for its volume ("Pending").
        let (views, claim) = marks(
            "",
            "persistentvolumeclaims",
            &["Name", "Status"],
            vec![text("data"), text("Pending")],
            None,
        );
        assert_eq!(views, [ListView::Failing, ListView::Pending]);
        assert!(claim.contains(ListView::Pending) && !claim.contains(ListView::Failing));
        let (_, lost) = marks(
            "",
            "persistentvolumeclaims",
            &["Name", "Status"],
            vec![text("data"), text("Lost")],
            None,
        );
        assert!(lost.contains(ListView::Failing) && !lost.contains(ListView::Pending));
        let (views, _) = marks(
            cert_manager::GROUP,
            "issuers",
            &["Name", "Ready"],
            vec![text("vault"), text("False")],
            None,
        );
        assert_eq!(views, FAILING, "an issuer never warns");
        for (cells, failing) in [
            (vec![text("source"), text("False")], true),
            (vec![text("vault"), text("True")], false),
            (vec![text("new")], false),
        ] {
            for plural in ["secretstores", "clustersecretstores"] {
                let names = &["Name", "Ready"][..cells.len()];
                let (views, store) = marks(ESO_GROUP, plural, names, cells.clone(), None);
                assert_eq!(views, FAILING, "nor a store");
                assert_eq!(store.contains(ListView::Failing), failing, "{cells:?}");
            }
        }

        let (views, node) = marks(
            "",
            "nodes",
            &["Name", "Status"],
            vec![text("n1"), text("NotReady")],
            None,
        );
        assert_eq!(views, FAILING_WARNING);
        assert!(node.contains(ListView::Failing));
        let (views, _) = marks("", "configmaps", &["Name"], vec![text("c")], None);
        assert!(views.is_empty(), "a kind without severity has no view");
        let (views, _) = marks("example.com", "widgets", &["Name"], vec![text("w")], None);
        assert!(views.is_empty(), "nor a kind of a CRD");
    }
}
