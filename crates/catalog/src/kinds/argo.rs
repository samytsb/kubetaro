//! The strings of Argo CD: the sidebar labels of its kinds, the labels of the summary
//! fields of an Application (`kinds.field.argo_…`, emitted by kd-core), and the texts
//! of its table and of its "Why?" (`kinds.argo.…`). Sync and health words (`Synced`,
//! `OutOfSync`, `Healthy`, `Degraded`…) are Argo CD's and never translated.

/// Keys of the Applications (their table, their "Why?").
pub mod keys {
    /// "Argo CD": the area of an issue (the Issues screen).
    pub const TITLE: &str = "kinds.argo.title";
    /// "Lecture de l'Application…".
    pub const WHY_LOADING: &str = "kinds.argo.why_loading";
    /// "Synchronisée et saine : rien à signaler.".
    pub const WHY_FINE: &str = "kinds.argo.why_fine";
    /// "+{count} autres ressources en écart" (counted).
    pub const WHY_MORE: &str = "kinds.argo.why_more";
    /// "D'où elle vient".
    pub const WHY_SOURCE: &str = "kinds.argo.why_source";
    /// "manual": how an Application syncs.
    pub const AUTO_SYNC_MANUAL: &str = "kinds.argo.auto_sync_manual";
    /// "automated": how an Application syncs.
    pub const AUTO_SYNC_ON: &str = "kinds.argo.auto_sync_on";
}

/// Every key of this file.
pub const KEYS: &[&str] = &[
    "kinds.label.argoproj.io.applications",
    "kinds.label.argoproj.io.applicationsets",
    "kinds.label.argoproj.io.appprojects",
    "kinds.label.argoproj.io.rollouts",
    "kinds.field.argo_project",
    "kinds.field.argo_destination",
    "kinds.field.argo_source",
    "kinds.field.argo_sync",
    "kinds.field.argo_revision",
    "kinds.field.argo_health",
    "kinds.field.argo_health_message",
    "kinds.field.argo_auto_sync",
    "kinds.field.argo_operation",
    "kinds.field.argo_operation_message",
    "kinds.field.argo_operation_finished",
    "kinds.field.argo_condition",
    "kinds.field.argo_resource",
    "kinds.field.argo_more_resources",
    keys::TITLE,
    keys::WHY_LOADING,
    keys::WHY_FINE,
    "kinds.argo.why_more.one",
    "kinds.argo.why_more.other",
    keys::WHY_SOURCE,
    keys::AUTO_SYNC_MANUAL,
    keys::AUTO_SYNC_ON,
];
