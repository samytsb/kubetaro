//! The strings of the "Contrôle d'accès" group of the generic browser.
//!
//! Sidebar labels of its kinds (`kinds.label.<group>.<plural>`; Kubernetes kinds are
//! never translated), the labels of the summary fields and relations that the hooks of
//! kd-core emit (`kinds.field.sa_*`, `kinds.field.rbac_*`, `kinds.relation.sa_*`,
//! `kinds.relation.rbac_*`), and the headers of the rule and subject tables of the
//! Dioxus summary ([`keys`]).

/// Keys the UI uses for the access tables, so that it never spells a key by hand.
pub mod keys {
    /// Summary field of one rule (`apiGroups | resources | verbs`), drawn as a table.
    pub const FIELD_RULE: &str = "kinds.field.rbac_rule";
    /// Summary field of one subject (`kind | namespace | name`), drawn as a table.
    pub const FIELD_SUBJECT: &str = "kinds.field.rbac_subject";
    /// "Règles" (title of the rule table).
    pub const RULES: &str = "kinds.access.rules";
    /// "Aucune règle".
    pub const NO_RULES: &str = "kinds.access.no_rules";
    /// "Groupes d'API".
    pub const API_GROUPS: &str = "kinds.access.api_groups";
    /// "Ressources".
    pub const RESOURCES: &str = "kinds.access.resources";
    /// "Verbes".
    pub const VERBS: &str = "kinds.access.verbs";
    /// "Sujets" (title of the subject table).
    pub const SUBJECTS: &str = "kinds.access.subjects";
    /// "Aucun sujet".
    pub const NO_SUBJECTS: &str = "kinds.access.no_subjects";
    /// "Type" (kind of a subject).
    pub const SUBJECT_KIND: &str = "kinds.access.subject_kind";
    /// "Namespace".
    pub const SUBJECT_NAMESPACE: &str = "kinds.access.subject_namespace";
    /// "Nom".
    pub const SUBJECT_NAME: &str = "kinds.access.subject_name";
}

/// Every key of this file.
pub const KEYS: &[&str] = &[
    "kinds.label..serviceaccounts",
    "kinds.label.rbac.authorization.k8s.io.roles",
    "kinds.label.rbac.authorization.k8s.io.clusterroles",
    "kinds.label.rbac.authorization.k8s.io.rolebindings",
    "kinds.label.rbac.authorization.k8s.io.clusterrolebindings",
    "kinds.label.certificates.k8s.io.certificatesigningrequests",
    "kinds.field.sa_image_pull_secrets",
    "kinds.field.sa_automount_token",
    "kinds.field.sa_token_secrets",
    "kinds.field.rbac_rule_count",
    keys::FIELD_RULE,
    "kinds.field.rbac_aggregation",
    "kinds.field.rbac_aggregates_to",
    "kinds.field.rbac_role_ref",
    "kinds.field.rbac_subject_count",
    keys::FIELD_SUBJECT,
    "kinds.relation.sa_pod",
    "kinds.relation.sa_pull_secret",
    "kinds.relation.sa_token_secret",
    "kinds.relation.rbac_bound_by",
    "kinds.relation.rbac_role_ref",
    "kinds.relation.rbac_subject",
    "kinds.relation.rbac_granted_pod",
    "kinds.relation.rbac_aggregates",
    "kinds.relation.rbac_aggregated_into",
    keys::RULES,
    keys::NO_RULES,
    keys::API_GROUPS,
    keys::RESOURCES,
    keys::VERBS,
    keys::SUBJECTS,
    keys::NO_SUBJECTS,
    keys::SUBJECT_KIND,
    keys::SUBJECT_NAMESPACE,
    keys::SUBJECT_NAME,
];
