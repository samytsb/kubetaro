//! The strings of the "Stockage" group of the generic browser.
//!
//! Sidebar labels of its kinds (`kinds.label.<group>.<plural>`; Kubernetes kinds are
//! never translated), the labels of the summary fields and relations its hooks emit
//! (`kinds.field.…`, `kinds.relation.…`), and the texts of its part of the "Résumé"
//! tab (`kinds.storage.…`).

/// Keys of the part of the "Résumé" tab drawn by the UI for the group.
pub mod keys {
    /// "Utilisation" (title of the part).
    pub const USAGE_TITLE: &str = "kinds.storage.usage_title";
    /// "Monté par {count} Pod" / "Monté par {count} Pods" (counted).
    pub const MOUNTED_BY: &str = "kinds.storage.mounted_by";
    /// "Aucun Pod ne monte ce volume pour l'instant."
    pub const NOT_MOUNTED: &str = "kinds.storage.not_mounted";
    /// "{count} PersistentVolume" / "… PersistentVolumes" dans les tableaux chargés.
    pub const CLASS_VOLUMES: &str = "kinds.storage.class_volumes";
    /// "{count} PersistentVolumeClaim" / "… PersistentVolumeClaims" dans les tableaux
    /// chargés.
    pub const CLASS_CLAIMS: &str = "kinds.storage.class_claims";
    /// Hint: open the tables of volumes and claims to count them.
    pub const CLASS_COUNT_HINT: &str = "kinds.storage.class_count_hint";
    /// "Classe utilisée quand un claim n'en nomme aucune."
    pub const DEFAULT_CLASS_NOTE: &str = "kinds.storage.default_class_note";
    /// Phase notes (claims and volumes), by phase.
    pub const PHASE_PENDING: &str = "kinds.storage.phase.pending";
    /// A pending claim whose class waits for the first Pod.
    pub const FIRST_CONSUMER: &str = "kinds.storage.first_consumer";
    /// A pending claim whose class does not exist (`name`).
    pub const CLASS_MISSING: &str = "kinds.storage.class_missing";
    /// A lost claim.
    pub const PHASE_LOST: &str = "kinds.storage.phase.lost";
    /// A released volume.
    pub const PHASE_RELEASED: &str = "kinds.storage.phase.released";
    /// A failed volume.
    pub const PHASE_FAILED: &str = "kinds.storage.phase.failed";
    /// An available volume.
    pub const PHASE_AVAILABLE: &str = "kinds.storage.phase.available";
    /// The summary field of the phase of a claim or volume (kd-core).
    pub const FIELD_PHASE: &str = "kinds.field.volume_phase";
    /// The summary field of the class of a claim or volume (kd-core).
    pub const FIELD_CLASS: &str = "kinds.field.storage_class";
    /// The summary field of the default class (kd-core).
    pub const FIELD_DEFAULT_CLASS: &str = "kinds.field.default_class";
    /// The relation to a Pod that mounts the claim (kd-core).
    pub const RELATION_MOUNTED_BY: &str = "kinds.relation.mounted_by";
    /// The relation of a class to one of its volumes (kd-core).
    pub const RELATION_CLASS_VOLUME: &str = "kinds.relation.class_volume";
    /// The relation of a class to one of its claims (kd-core).
    pub const RELATION_CLASS_CLAIM: &str = "kinds.relation.class_claim";
}

/// Every key of this file.
pub const KEYS: &[&str] = &[
    "kinds.label..persistentvolumeclaims",
    "kinds.label..persistentvolumes",
    "kinds.label.storage.k8s.io.storageclasses",
    "kinds.label.storage.k8s.io.csidrivers",
    "kinds.label.storage.k8s.io.csinodes",
    "kinds.label.storage.k8s.io.volumeattachments",
    "kinds.field.volume_phase",
    "kinds.field.bound_volume",
    "kinds.field.bound_claim",
    "kinds.field.storage_capacity",
    "kinds.field.storage_requested",
    "kinds.field.access_modes",
    "kinds.field.storage_class",
    "kinds.field.volume_mode",
    "kinds.field.reclaim_policy",
    "kinds.field.volume_source",
    "kinds.field.volume_reason",
    "kinds.field.data_source",
    "kinds.field.provisioner",
    "kinds.field.default_class",
    "kinds.field.volume_binding_mode",
    "kinds.field.allow_volume_expansion",
    "kinds.relation.bound_volume",
    "kinds.relation.bound_claim",
    "kinds.relation.storage_class",
    "kinds.relation.mounted_by",
    "kinds.relation.class_volume",
    "kinds.relation.class_claim",
    keys::USAGE_TITLE,
    "kinds.storage.mounted_by.one",
    "kinds.storage.mounted_by.other",
    keys::NOT_MOUNTED,
    "kinds.storage.class_volumes.one",
    "kinds.storage.class_volumes.other",
    "kinds.storage.class_claims.one",
    "kinds.storage.class_claims.other",
    keys::CLASS_COUNT_HINT,
    keys::DEFAULT_CLASS_NOTE,
    keys::PHASE_PENDING,
    keys::FIRST_CONSUMER,
    keys::CLASS_MISSING,
    keys::PHASE_LOST,
    keys::PHASE_RELEASED,
    keys::PHASE_FAILED,
    keys::PHASE_AVAILABLE,
];
