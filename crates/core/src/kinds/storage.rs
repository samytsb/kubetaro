//! The "Stockage" group of the generic browser: PersistentVolumeClaims, PersistentVolumes, StorageClasses,
//! then CSIDrivers, CSINodes and VolumeAttachments.
//!
//! - Severity, from the `Status` cell: a claim `Bound` is healthy, `Pending` or
//!   `Terminating` is on its way, `Lost` fails; a volume `Released` needs attention,
//!   `Failed` fails. A StorageClass has no status: always healthy.
//! - "Résumé": phase, capacity, access modes, class, volume or claim, reclaim policy;
//!   for a StorageClass its provisioner, the default-class annotation, reclaim policy,
//!   binding mode and expansion.
//! - "Relations": a claim and its volume, both and their class, the Pods that mount a
//!   claim (Pod index), and for a class the volumes and claims of the loaded tables.
//!
//! CSIDrivers, CSINodes and VolumeAttachments have the default hooks: the columns of
//! the server (a CSIDriver shows its main flags, see [`CSI_DRIVER_COLUMNS`]), no
//! severity, no summary line of their own.

use kd_api::resources::{
    CellValue, GenericRow, KindCategory, RelatedObject, RelationKind, ResourceKind, SummaryField,
};
use kd_api::rows::Severity;
use kd_api::view::{ListView, ViewMarks};
use serde_json::Value;

use super::{
    KindEnricher, KindRef, RelationContext, RowCells, engine_kind, field, text_at, value_at,
};

/// The kinds of the group, in sidebar order.
const KINDS: &[KindRef] = &[
    KindRef::namespaced("", "v1", "persistentvolumeclaims", "PersistentVolumeClaim"),
    KindRef::cluster("", "v1", "persistentvolumes", "PersistentVolume"),
    KindRef::cluster("storage.k8s.io", "v1", "storageclasses", "StorageClass"),
    KindRef::cluster("storage.k8s.io", "v1", "csidrivers", "CSIDriver"),
    KindRef::cluster("storage.k8s.io", "v1", "csinodes", "CSINode"),
    KindRef::cluster(
        "storage.k8s.io",
        "v1",
        "volumeattachments",
        "VolumeAttachment",
    ),
];

/// The columns of a claim shown by default (`VolumeAttributesClass` is mostly
/// `<unset>`: kept for the column chooser).
const CLAIM_COLUMNS: &[&str] = &[
    "Name",
    "Status",
    "Volume",
    "Capacity",
    "Access Modes",
    "StorageClass",
    "Age",
];

/// The columns of a volume shown by default (status and claim first).
const VOLUME_COLUMNS: &[&str] = &[
    "Name",
    "Status",
    "Claim",
    "Capacity",
    "Access Modes",
    "Reclaim Policy",
    "StorageClass",
    "Age",
];

/// The columns of a CSIDriver shown by default: its main flags and modes
/// (`TokenRequests` and `RequiresRepublish` are kept for the column chooser).
pub const CSI_DRIVER_COLUMNS: &[&str] = &[
    "Name",
    "AttachRequired",
    "PodInfoOnMount",
    "StorageCapacity",
    "Modes",
    "Age",
];

/// The annotations that mark the default StorageClass (the beta one is older).
const DEFAULT_CLASS_ANNOTATIONS: [&str; 2] = [
    "storageclass.kubernetes.io/is-default-class",
    "storageclass.beta.kubernetes.io/is-default-class",
];

/// Catalog keys of the summary fields of the group.
pub mod fields {
    /// "Statut" (`status.phase`).
    pub const PHASE: &str = "kinds.field.volume_phase";
    /// "Volume" (`spec.volumeName` of a claim).
    pub const VOLUME: &str = "kinds.field.bound_volume";
    /// "PersistentVolumeClaim" (`spec.claimRef` of a volume).
    pub const CLAIM: &str = "kinds.field.bound_claim";
    /// "Capacité".
    pub const CAPACITY: &str = "kinds.field.storage_capacity";
    /// "Demandé" (`spec.resources.requests.storage` of a claim).
    pub const REQUESTED: &str = "kinds.field.storage_requested";
    /// "Modes d'accès".
    pub const ACCESS_MODES: &str = "kinds.field.access_modes";
    /// "Classe de stockage".
    pub const STORAGE_CLASS: &str = "kinds.field.storage_class";
    /// "Mode de volume" (`Filesystem`, `Block`).
    pub const VOLUME_MODE: &str = "kinds.field.volume_mode";
    /// "Politique de récupération".
    pub const RECLAIM_POLICY: &str = "kinds.field.reclaim_policy";
    /// "Source du volume" (`csi (ebs.csi.aws.com)`, `nfs`, `hostPath`).
    pub const VOLUME_SOURCE: &str = "kinds.field.volume_source";
    /// "Raison" (`status.reason` of a volume).
    pub const VOLUME_REASON: &str = "kinds.field.volume_reason";
    /// "Source des données" (`spec.dataSource` of a claim).
    pub const DATA_SOURCE: &str = "kinds.field.data_source";
    /// "Provisionneur".
    pub const PROVISIONER: &str = "kinds.field.provisioner";
    /// "Classe par défaut".
    pub const DEFAULT_CLASS: &str = "kinds.field.default_class";
    /// "Mode de liaison".
    pub const BINDING_MODE: &str = "kinds.field.volume_binding_mode";
    /// "Extension de volume".
    pub const EXPANSION: &str = "kinds.field.allow_volume_expansion";
}

/// Catalog keys of the relations of the group.
pub mod relations {
    /// "Volume lié" (claim to volume).
    pub const BOUND_VOLUME: &str = "kinds.relation.bound_volume";
    /// "Claim lié" (volume to claim).
    pub const BOUND_CLAIM: &str = "kinds.relation.bound_claim";
    /// "Classe de stockage" (claim or volume to class).
    pub const STORAGE_CLASS: &str = "kinds.relation.storage_class";
    /// "Monté par" (claim or volume to Pod).
    pub const MOUNTED_BY: &str = "kinds.relation.mounted_by";
    /// "Volume de la classe" (class to volume).
    pub const CLASS_VOLUME: &str = "kinds.relation.class_volume";
    /// "Claim de la classe" (class to claim).
    pub const CLASS_CLAIM: &str = "kinds.relation.class_claim";
}

/// The hooks of the "Stockage" group.
#[derive(Debug, Clone, Copy, Default)]
pub struct StorageKinds;

impl KindEnricher for StorageKinds {
    /// A claim fails (`Lost`) or waits for its volume (`Pending`: the view of the
    /// claims to look at, where the Storage card of the dashboard sent them); it never
    /// warns. A volume fails (`Failed`) or warns (`Released`).
    fn views(&self, kind: &ResourceKind) -> &'static [ListView] {
        match kind.plural.as_str() {
            "persistentvolumeclaims" => &[ListView::Failing, ListView::Pending],
            "persistentvolumes" => super::FAILING_WARNING,
            _ => &[],
        }
    }

    fn view_marks(&self, kind: &ResourceKind, row: RowCells<'_>, severity: Severity) -> ViewMarks {
        let marks = super::severity_marks(severity);
        if kind.plural != "persistentvolumeclaims" {
            return marks;
        }
        let pending = row.text("Status").map(str::trim) == Some("Pending");
        marks.with_if(ListView::Pending, pending)
    }

    fn category(&self) -> KindCategory {
        KindCategory::Storage
    }

    fn kinds(&self) -> &'static [KindRef] {
        KINDS
    }

    fn severity(&self, kind: &ResourceKind, row: RowCells<'_>) -> Severity {
        match kind.plural.as_str() {
            "persistentvolumeclaims" => claim_severity(row.text("Status").unwrap_or("")),
            "persistentvolumes" => volume_severity(row.text("Status").unwrap_or("")),
            "storageclasses" => Severity::Healthy,
            _ => Severity::Unknown,
        }
    }

    fn summary_fields(&self, kind: &ResourceKind, object: &Value) -> Vec<SummaryField> {
        match kind.plural.as_str() {
            "persistentvolumeclaims" => claim_fields(object),
            "persistentvolumes" => volume_fields(object),
            "storageclasses" => class_fields(object),
            _ => Vec::new(),
        }
    }

    fn relations(
        &self,
        kind: &ResourceKind,
        object: &Value,
        context: &RelationContext<'_>,
    ) -> Vec<RelatedObject> {
        match kind.plural.as_str() {
            "persistentvolumeclaims" => claim_relations(object, context),
            "persistentvolumes" => volume_relations(object, context),
            "storageclasses" => class_relations(object, context),
            _ => Vec::new(),
        }
    }

    fn preferred_columns(&self, kind: &ResourceKind) -> Option<&'static [&'static str]> {
        match kind.plural.as_str() {
            "persistentvolumeclaims" => Some(CLAIM_COLUMNS),
            "persistentvolumes" => Some(VOLUME_COLUMNS),
            "csidrivers" => Some(CSI_DRIVER_COLUMNS),
            _ => None,
        }
    }
}

/// The severity of the `Status` cell of a claim.
fn claim_severity(status: &str) -> Severity {
    match status.trim() {
        "Bound" => Severity::Healthy,
        "Pending" | "Terminating" => Severity::Progressing,
        "Lost" => Severity::Failing,
        _ => Severity::Unknown,
    }
}

/// The severity of the `Status` cell of a volume.
fn volume_severity(status: &str) -> Severity {
    match status.trim() {
        "Bound" | "Available" => Severity::Healthy,
        "Pending" | "Terminating" => Severity::Progressing,
        "Released" => Severity::Warning,
        "Failed" => Severity::Failing,
        _ => Severity::Unknown,
    }
}

// ---- Résumé ----

/// Pushes a field when the text is there and not empty.
fn push(fields: &mut Vec<SummaryField>, label: &str, value: Option<&str>) {
    if let Some(value) = value.filter(|value| !value.is_empty()) {
        fields.push(field(label, value));
    }
}

/// The access modes of a list (`["ReadWriteOnce"]`), joined with commas.
fn access_modes(object: &Value, path: &[&str]) -> Option<String> {
    let modes: Vec<&str> = value_at(object, path)?
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    if modes.is_empty() {
        None
    } else {
        Some(modes.join(", "))
    }
}

fn claim_fields(object: &Value) -> Vec<SummaryField> {
    let mut fields = Vec::new();
    push(
        &mut fields,
        fields::PHASE,
        text_at(object, &["status", "phase"]),
    );
    push(
        &mut fields,
        fields::VOLUME,
        text_at(object, &["spec", "volumeName"]),
    );
    push(
        &mut fields,
        fields::CAPACITY,
        text_at(object, &["status", "capacity", "storage"]),
    );
    push(
        &mut fields,
        fields::REQUESTED,
        text_at(object, &["spec", "resources", "requests", "storage"]),
    );
    // The modes granted by the volume, else those asked for.
    let modes = access_modes(object, &["status", "accessModes"])
        .or_else(|| access_modes(object, &["spec", "accessModes"]));
    push(&mut fields, fields::ACCESS_MODES, modes.as_deref());
    push(
        &mut fields,
        fields::STORAGE_CLASS,
        text_at(object, &["spec", "storageClassName"]),
    );
    push(
        &mut fields,
        fields::VOLUME_MODE,
        text_at(object, &["spec", "volumeMode"]),
    );
    let data_source = value_at(object, &["spec", "dataSource"]).and_then(|source| {
        let kind = text_at(source, &["kind"])?;
        let name = text_at(source, &["name"])?;
        Some(format!("{kind}/{name}"))
    });
    push(&mut fields, fields::DATA_SOURCE, data_source.as_deref());
    fields
}

fn volume_fields(object: &Value) -> Vec<SummaryField> {
    let mut fields = Vec::new();
    push(
        &mut fields,
        fields::PHASE,
        text_at(object, &["status", "phase"]),
    );
    push(
        &mut fields,
        fields::VOLUME_REASON,
        text_at(object, &["status", "reason"]),
    );
    let claim = claim_ref(object).map(|(namespace, name)| format!("{namespace}/{name}"));
    push(&mut fields, fields::CLAIM, claim.as_deref());
    push(
        &mut fields,
        fields::CAPACITY,
        text_at(object, &["spec", "capacity", "storage"]),
    );
    let modes = access_modes(object, &["spec", "accessModes"]);
    push(&mut fields, fields::ACCESS_MODES, modes.as_deref());
    push(
        &mut fields,
        fields::RECLAIM_POLICY,
        text_at(object, &["spec", "persistentVolumeReclaimPolicy"]),
    );
    push(
        &mut fields,
        fields::STORAGE_CLASS,
        text_at(object, &["spec", "storageClassName"]),
    );
    push(
        &mut fields,
        fields::VOLUME_MODE,
        text_at(object, &["spec", "volumeMode"]),
    );
    let source = volume_source(object);
    push(&mut fields, fields::VOLUME_SOURCE, source.as_deref());
    fields
}

fn class_fields(object: &Value) -> Vec<SummaryField> {
    let mut fields = Vec::new();
    push(
        &mut fields,
        fields::PROVISIONER,
        text_at(object, &["provisioner"]),
    );
    if is_default_class(object) {
        fields.push(field(fields::DEFAULT_CLASS, "true"));
    }
    // The API server fills these two in; the defaults are written for older objects.
    let reclaim = text_at(object, &["reclaimPolicy"]).unwrap_or("Delete");
    fields.push(field(fields::RECLAIM_POLICY, reclaim));
    let binding = text_at(object, &["volumeBindingMode"]).unwrap_or("Immediate");
    fields.push(field(fields::BINDING_MODE, binding));
    let expansion = value_at(object, &["allowVolumeExpansion"])
        .and_then(Value::as_bool)
        .unwrap_or(false);
    fields.push(field(fields::EXPANSION, expansion.to_string()));
    fields
}

/// Whether a StorageClass carries the default-class annotation set to `true`.
fn is_default_class(object: &Value) -> bool {
    DEFAULT_CLASS_ANNOTATIONS.iter().any(|annotation| {
        value_at(object, &["metadata", "annotations", annotation])
            .and_then(Value::as_str)
            .is_some_and(|value| value.trim().eq_ignore_ascii_case("true"))
    })
}

/// `spec.claimRef` of a volume: namespace and name.
fn claim_ref(object: &Value) -> Option<(&str, &str)> {
    let namespace = text_at(object, &["spec", "claimRef", "namespace"])?;
    let name = text_at(object, &["spec", "claimRef", "name"])?;
    Some((namespace, name))
}

/// The volume sources a PersistentVolume may name, in the order they are looked for.
const VOLUME_SOURCES: &[&str] = &[
    "csi",
    "local",
    "hostPath",
    "nfs",
    "iscsi",
    "fc",
    "cephfs",
    "rbd",
    "glusterfs",
    "awsElasticBlockStore",
    "gcePersistentDisk",
    "azureDisk",
    "azureFile",
    "vsphereVolume",
    "cinder",
    "portworxVolume",
    "flexVolume",
];

/// The source of a volume: its type, with the driver of a CSI volume.
fn volume_source(object: &Value) -> Option<String> {
    let spec = value_at(object, &["spec"])?;
    let source = VOLUME_SOURCES
        .iter()
        .find(|source| spec.get(**source).is_some())?;
    match text_at(spec, &[source, "driver"]) {
        Some(driver) => Some(format!("{source} ({driver})")),
        None => Some((*source).to_string()),
    }
}

// ---- Relations ----

fn related(
    context: &RelationContext<'_>,
    label: &str,
    kind_name: &str,
    namespace: Option<&str>,
    name: &str,
) -> RelatedObject {
    let key = context.key_of(kind_name, namespace, name);
    RelatedObject {
        relation: RelationKind::Related,
        label: Some(label.to_string()),
        kind_name: kind_name.to_string(),
        namespace: key
            .as_ref()
            .map_or(namespace.map(str::to_string), |key| key.namespace.clone()),
        name: name.to_string(),
        key,
    }
}

/// The class of a claim or a volume, when it names one.
fn class_relation(object: &Value, context: &RelationContext<'_>) -> Option<RelatedObject> {
    let class = text_at(object, &["spec", "storageClassName"]).filter(|name| !name.is_empty())?;
    Some(related(
        context,
        relations::STORAGE_CLASS,
        "StorageClass",
        None,
        class,
    ))
}

/// The Pods that mount a claim (Pod index).
fn mounting_pods(
    context: &RelationContext<'_>,
    namespace: &str,
    claim: &str,
) -> Vec<RelatedObject> {
    context
        .pods
        .pods_of_claim(namespace, claim)
        .iter()
        .map(|key| context.pod(key, relations::MOUNTED_BY))
        .collect()
}

fn claim_relations(object: &Value, context: &RelationContext<'_>) -> Vec<RelatedObject> {
    let mut found = Vec::new();
    if let Some(volume) = text_at(object, &["spec", "volumeName"]).filter(|name| !name.is_empty()) {
        found.push(related(
            context,
            relations::BOUND_VOLUME,
            "PersistentVolume",
            None,
            volume,
        ));
    }
    found.extend(class_relation(object, context));
    let namespace = text_at(object, &["metadata", "namespace"]);
    let name = text_at(object, &["metadata", "name"]);
    if let (Some(namespace), Some(name)) = (namespace, name) {
        found.extend(mounting_pods(context, namespace, name));
    }
    found
}

fn volume_relations(object: &Value, context: &RelationContext<'_>) -> Vec<RelatedObject> {
    let mut found = Vec::new();
    if let Some((namespace, name)) = claim_ref(object) {
        found.push(related(
            context,
            relations::BOUND_CLAIM,
            "PersistentVolumeClaim",
            Some(namespace),
            name,
        ));
    }
    found.extend(class_relation(object, context));
    // Only a bound volume is in use: a Released one still names its deleted claim.
    let bound = text_at(object, &["status", "phase"]) == Some("Bound");
    if let (true, Some((namespace, name))) = (bound, claim_ref(object)) {
        found.extend(mounting_pods(context, namespace, name));
    }
    found
}

/// The volumes and claims of a class, among the rows of the loaded tables (a table
/// that is not loaded is not counted).
fn class_relations(object: &Value, context: &RelationContext<'_>) -> Vec<RelatedObject> {
    let Some(class) = text_at(object, &["metadata", "name"]) else {
        return Vec::new();
    };
    let volume_kind = engine_kind("", "persistentvolumes");
    let claim_kind = engine_kind("", "persistentvolumeclaims");
    let mut found = Vec::new();
    for row in context.rows {
        let (columns, label, kind_name) = if row.key.kind == volume_kind {
            (VOLUME_COLUMNS, relations::CLASS_VOLUME, "PersistentVolume")
        } else if row.key.kind == claim_kind {
            (
                CLAIM_COLUMNS,
                relations::CLASS_CLAIM,
                "PersistentVolumeClaim",
            )
        } else {
            continue;
        };
        if row_class(row, columns) == Some(class) {
            found.push(RelatedObject {
                relation: RelationKind::Related,
                label: Some(label.to_string()),
                kind_name: kind_name.to_string(),
                namespace: row.key.namespace.clone(),
                name: row.key.name.clone(),
                key: Some(row.key.clone()),
            });
        }
    }
    found.sort_by(|left, right| {
        (&left.kind_name, &left.namespace, &left.name).cmp(&(
            &right.kind_name,
            &right.namespace,
            &right.name,
        ))
    });
    found
}

/// The `StorageClass` cell of a row of a claim or volume table.
///
/// The rows of the relation context carry no column names, so the cell is found by
/// its place: the preferred columns of the kind come first, in the order of
/// `columns` (each server since Kubernetes 1.0 has them all).
fn row_class<'a>(row: &'a GenericRow, columns: &[&str]) -> Option<&'a str> {
    let index = columns.iter().position(|name| *name == "StorageClass")?;
    match row.cells.get(index)? {
        CellValue::Text(text) if !text.is_empty() && text != "<none>" => Some(text.as_str()),
        _ => None,
    }
}
