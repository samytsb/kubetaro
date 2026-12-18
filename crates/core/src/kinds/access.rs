//! The "Contrôle d'accès" group of the generic browser: ServiceAccounts, Roles,
//! ClusterRoles, RoleBindings, ClusterRoleBindings and CertificateSigningRequests (they
//! give client certificates, as the API reference files them with ServiceAccounts
//! under authentication).
//!
//! - Severity (from the `Table` cells): a binding that gives a non-system role to an
//!   anonymous or every authenticated user is failing; a binding to `cluster-admin`
//!   (other than `system:masters`) or without any subject is a warning; the rest is
//!   healthy.
//! - "Résumé": the image pull Secrets of a ServiceAccount; the rules of a role (one
//!   [`FIELD_RULE`] line per rule, `apiGroups | resources | verbs`) and its aggregation;
//!   the role of a binding and its subjects (one [`FIELD_SUBJECT`] line per subject,
//!   `kind | namespace | name`). The Dioxus file of the group draws these two lists as
//!   tables.
//! - "Relations": the Pods that run as a ServiceAccount, its Secrets, the bindings that
//!   name it or a role (among the binding rows loaded now), the role and the subjects
//!   of a binding, the Pods that get its rights, and the aggregation of ClusterRoles.
//!
//! CertificateSigningRequests have the default hooks: the columns of the server, their
//! condition first (see [`CSR_COLUMNS`]), no severity, no summary line of their own.

use kd_api::resources::{
    GenericRow, KindCategory, RelatedObject, RelationKind, ResourceId, ResourceKind, SummaryField,
};
use kd_api::rows::Severity;
use kd_api::text::display_safe;
use kd_api::view::ListView;
use kd_api::{Kind, ObjectKey};
use serde_json::Value;

use super::{KindEnricher, KindRef, RelationContext, RowCells, field, text_at, value_at};

/// The API group of the RBAC kinds.
pub const RBAC_GROUP: &str = "rbac.authorization.k8s.io";

/// The kinds of the group, in sidebar order.
const KINDS: &[KindRef] = &[
    KindRef::namespaced("", "v1", "serviceaccounts", "ServiceAccount"),
    KindRef::namespaced(RBAC_GROUP, "v1", "roles", "Role"),
    KindRef::cluster(RBAC_GROUP, "v1", "clusterroles", "ClusterRole"),
    KindRef::namespaced(RBAC_GROUP, "v1", "rolebindings", "RoleBinding"),
    KindRef::cluster(
        RBAC_GROUP,
        "v1",
        "clusterrolebindings",
        "ClusterRoleBinding",
    ),
    KindRef::cluster(
        "certificates.k8s.io",
        "v1",
        "certificatesigningrequests",
        "CertificateSigningRequest",
    ),
];

/// The columns of a CertificateSigningRequest shown by default, in order: its
/// condition (`Pending`, `Approved,Issued`, `Denied`) right after its name.
pub const CSR_COLUMNS: &[&str] = &[
    "Name",
    "Condition",
    "SignerName",
    "Requestor",
    "RequestedDuration",
    "Age",
];

/// "Secrets d'image" of a ServiceAccount (`imagePullSecrets`).
pub const FIELD_PULL_SECRETS: &str = "kinds.field.sa_image_pull_secrets";
/// "Montage automatique du jeton" (`automountServiceAccountToken`).
pub const FIELD_AUTOMOUNT: &str = "kinds.field.sa_automount_token";
/// "Secrets de jeton" (`secrets`, legacy token Secrets).
pub const FIELD_TOKEN_SECRETS: &str = "kinds.field.sa_token_secrets";
/// "Règles": how many rules a role has.
pub const FIELD_RULE_COUNT: &str = "kinds.field.rbac_rule_count";
/// One rule: `apiGroups | resources | verbs` (lists joined with `, `, the core group
/// written `""`).
pub const FIELD_RULE: &str = "kinds.field.rbac_rule";
/// One `aggregationRule.clusterRoleSelectors` entry (`key=value, ...`).
pub const FIELD_AGGREGATION: &str = "kinds.field.rbac_aggregation";
/// The roles this ClusterRole is aggregated into (`aggregate-to-*` labels).
pub const FIELD_AGGREGATES_TO: &str = "kinds.field.rbac_aggregates_to";
/// "Rôle" of a binding (`ClusterRole/view`).
pub const FIELD_ROLE_REF: &str = "kinds.field.rbac_role_ref";
/// "Sujets": how many subjects a binding has.
pub const FIELD_SUBJECT_COUNT: &str = "kinds.field.rbac_subject_count";
/// One subject: `kind | namespace | name` (namespace empty for users and groups).
pub const FIELD_SUBJECT: &str = "kinds.field.rbac_subject";

/// Relation: a Pod that runs as the ServiceAccount.
pub const RELATION_SA_POD: &str = "kinds.relation.sa_pod";
/// Relation: an image pull Secret of the ServiceAccount.
pub const RELATION_PULL_SECRET: &str = "kinds.relation.sa_pull_secret";
/// Relation: a token Secret of the ServiceAccount.
pub const RELATION_TOKEN_SECRET: &str = "kinds.relation.sa_token_secret";
/// Relation: a binding that names the ServiceAccount or the role.
pub const RELATION_BOUND_BY: &str = "kinds.relation.rbac_bound_by";
/// Relation: the role of a binding.
pub const RELATION_ROLE_REF: &str = "kinds.relation.rbac_role_ref";
/// Relation: a subject of a binding.
pub const RELATION_SUBJECT: &str = "kinds.relation.rbac_subject";
/// Relation: a Pod that gets the rights of a binding (through its ServiceAccount).
pub const RELATION_GRANTED_POD: &str = "kinds.relation.rbac_granted_pod";
/// Relation: a ClusterRole whose rules this aggregated ClusterRole includes.
pub const RELATION_AGGREGATES: &str = "kinds.relation.rbac_aggregates";
/// Relation: the ClusterRole this one is aggregated into.
pub const RELATION_AGGREGATED_INTO: &str = "kinds.relation.rbac_aggregated_into";

/// Most rules or subjects listed in the summary.
const MAX_LINES: usize = 200;

/// Most Pods listed in the relations.
const MAX_PODS: usize = 50;

/// Groups and users that stand for everyone (or every signed-in user).
const PUBLIC_SUBJECTS: &[&str] = &[
    "system:anonymous",
    "system:unauthenticated",
    "system:authenticated",
];

/// The label prefix of ClusterRoles aggregated into the default roles.
const AGGREGATE_TO: &str = "rbac.authorization.k8s.io/aggregate-to-";

/// The default ClusterRoles that aggregate the `aggregate-to-*` labels.
const AGGREGATING_ROLES: &[&str] = &["admin", "edit", "view"];

/// The hooks of the "Contrôle d'accès" group.
#[derive(Debug, Clone, Copy, Default)]
pub struct AccessKinds;

impl KindEnricher for AccessKinds {
    fn views(&self, kind: &ResourceKind) -> &'static [ListView] {
        match kind.plural.as_str() {
            "rolebindings" | "clusterrolebindings" => super::FAILING_WARNING,
            _ => &[],
        }
    }

    fn category(&self) -> KindCategory {
        KindCategory::Access
    }

    fn kinds(&self) -> &'static [KindRef] {
        KINDS
    }

    fn severity(&self, kind: &ResourceKind, row: RowCells<'_>) -> Severity {
        match kind.plural.as_str() {
            "rolebindings" | "clusterrolebindings" => binding_severity(row),
            "serviceaccounts" | "roles" | "clusterroles" => Severity::Healthy,
            _ => Severity::Unknown,
        }
    }

    fn summary_fields(&self, kind: &ResourceKind, object: &Value) -> Vec<SummaryField> {
        match kind.plural.as_str() {
            "serviceaccounts" => service_account_fields(object),
            "roles" | "clusterroles" => role_fields(object),
            "rolebindings" | "clusterrolebindings" => binding_fields(object),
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
            "serviceaccounts" => service_account_relations(object, context),
            "roles" => role_relations(object, false, context),
            "clusterroles" => role_relations(object, true, context),
            "rolebindings" | "clusterrolebindings" => binding_relations(object, context),
            _ => Vec::new(),
        }
    }

    fn preferred_columns(&self, kind: &ResourceKind) -> Option<&'static [&'static str]> {
        match kind.plural.as_str() {
            "certificatesigningrequests" => Some(CSR_COLUMNS),
            _ => None,
        }
    }
}

// ------------------------------------------------------------------ severity

/// The severity of a binding row from its `Role`, `Users`, `Groups` and
/// `ServiceAccounts` cells.
fn binding_severity(row: RowCells<'_>) -> Severity {
    let role = row.text("Role").unwrap_or_default().trim();
    let subject_columns = ["Users", "Groups", "ServiceAccounts"];
    let has_subject_columns = subject_columns.iter().any(|name| row.cell(name).is_some());
    let subjects: Vec<&str> = subject_columns
        .iter()
        .filter_map(|name| row.text(name))
        .flat_map(|text| text.split(','))
        .map(str::trim)
        .filter(|subject| !subject.is_empty() && *subject != "<none>")
        .collect();
    let is_system_role = role.starts_with("ClusterRole/system:");
    if !is_system_role
        && subjects
            .iter()
            .any(|subject| PUBLIC_SUBJECTS.contains(subject))
    {
        return Severity::Failing;
    }
    if role == "ClusterRole/cluster-admin"
        && subjects.iter().any(|subject| *subject != "system:masters")
    {
        return Severity::Warning;
    }
    if has_subject_columns && subjects.is_empty() {
        return Severity::Warning;
    }
    Severity::Healthy
}

// ------------------------------------------------------------------ summary

/// The names of a list of `{name: ...}` objects (`imagePullSecrets`, `secrets`).
fn names_at(object: &Value, key: &str) -> Vec<String> {
    object
        .get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.get("name").and_then(Value::as_str))
                .filter(|name| !name.is_empty())
                .map(|name| display_safe(name).into_owned())
                .collect()
        })
        .unwrap_or_default()
}

/// The strings of a JSON array (`verbs`, `resources`...).
fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(|text| display_safe(text).into_owned())
                .collect()
        })
        .unwrap_or_default()
}

fn service_account_fields(object: &Value) -> Vec<SummaryField> {
    let mut fields = Vec::new();
    let pull_secrets = names_at(object, "imagePullSecrets");
    if !pull_secrets.is_empty() {
        fields.push(field(FIELD_PULL_SECRETS, pull_secrets.join(", ")));
    }
    if let Some(automount) = object
        .get("automountServiceAccountToken")
        .and_then(Value::as_bool)
    {
        fields.push(field(FIELD_AUTOMOUNT, automount.to_string()));
    }
    let token_secrets = names_at(object, "secrets");
    if !token_secrets.is_empty() {
        fields.push(field(FIELD_TOKEN_SECRETS, token_secrets.join(", ")));
    }
    fields
}

/// One rule as a summary value: `apiGroups | resources | verbs`.
///
/// The core group is written `""`; `resourceNames` follow the resources in brackets;
/// `nonResourceURLs` take the place of the resources.
pub fn rule_line(rule: &Value) -> String {
    let groups: Vec<String> = strings(rule.get("apiGroups"))
        .into_iter()
        .map(|group| {
            if group.is_empty() {
                "\"\"".to_string()
            } else {
                group
            }
        })
        .collect();
    let mut resources = strings(rule.get("resources"));
    resources.extend(strings(rule.get("nonResourceURLs")));
    let mut resources = resources.join(", ");
    let names = strings(rule.get("resourceNames"));
    if !names.is_empty() {
        resources = format!("{resources} [{}]", names.join(", "));
    }
    let verbs = strings(rule.get("verbs")).join(", ");
    format!("{} | {resources} | {verbs}", groups.join(", "))
}

/// The text of a label selector (`matchLabels` and `matchExpressions`).
pub fn selector_text(selector: &Value) -> String {
    let mut parts: Vec<String> = selector
        .get("matchLabels")
        .and_then(Value::as_object)
        .map(|labels| {
            labels
                .iter()
                .map(|(key, value)| format!("{key}={}", value.as_str().unwrap_or_default()))
                .collect()
        })
        .unwrap_or_default();
    if let Some(expressions) = selector.get("matchExpressions").and_then(Value::as_array) {
        for expression in expressions {
            let key = text_at(expression, &["key"]).unwrap_or_default();
            let operator = text_at(expression, &["operator"]).unwrap_or_default();
            let values = strings(expression.get("values"));
            if values.is_empty() {
                parts.push(format!("{key} {operator}"));
            } else {
                parts.push(format!("{key} {operator} ({})", values.join(", ")));
            }
        }
    }
    parts.join(", ")
}

/// The roles a ClusterRole is aggregated into, from its `aggregate-to-*` labels.
fn aggregated_into(object: &Value) -> Vec<String> {
    value_at(object, &["metadata", "labels"])
        .and_then(Value::as_object)
        .map(|labels| {
            labels
                .iter()
                .filter(|(_, value)| value.as_str() == Some("true"))
                .filter_map(|(key, _)| key.strip_prefix(AGGREGATE_TO))
                .map(|role| display_safe(role).into_owned())
                .collect()
        })
        .unwrap_or_default()
}

fn role_fields(object: &Value) -> Vec<SummaryField> {
    let rules = object
        .get("rules")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut fields = vec![field(FIELD_RULE_COUNT, rules.len().to_string())];
    let selectors = value_at(object, &["aggregationRule", "clusterRoleSelectors"])
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    for selector in selectors {
        fields.push(field(FIELD_AGGREGATION, selector_text(selector)));
    }
    let into = aggregated_into(object);
    if !into.is_empty() {
        fields.push(field(FIELD_AGGREGATES_TO, into.join(", ")));
    }
    fields.extend(
        rules
            .iter()
            .take(MAX_LINES)
            .map(|rule| field(FIELD_RULE, rule_line(rule))),
    );
    fields
}

/// One subject of a binding: kind, namespace (ServiceAccounts only, the binding's
/// when the subject names none) and name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subject {
    /// `User`, `Group` or `ServiceAccount`.
    pub kind: String,
    /// The namespace of a ServiceAccount.
    pub namespace: Option<String>,
    /// Name.
    pub name: String,
}

/// The subjects of a binding.
pub fn subjects_of(object: &Value) -> Vec<Subject> {
    let binding_namespace = text_at(object, &["metadata", "namespace"]);
    object
        .get("subjects")
        .and_then(Value::as_array)
        .map(|subjects| {
            subjects
                .iter()
                .filter_map(|subject| {
                    let kind = text_at(subject, &["kind"])?;
                    let name = text_at(subject, &["name"])?;
                    let namespace = if kind == "ServiceAccount" {
                        text_at(subject, &["namespace"])
                            .filter(|namespace| !namespace.is_empty())
                            .or(binding_namespace)
                    } else {
                        None
                    };
                    Some(Subject {
                        kind: display_safe(kind).into_owned(),
                        namespace: namespace.map(|namespace| display_safe(namespace).into_owned()),
                        name: display_safe(name).into_owned(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The `roleRef` of a binding: kind and name.
fn role_ref(object: &Value) -> Option<(&str, &str)> {
    let kind = text_at(object, &["roleRef", "kind"])?;
    let name = text_at(object, &["roleRef", "name"])?;
    Some((kind, name))
}

fn binding_fields(object: &Value) -> Vec<SummaryField> {
    let mut fields = Vec::new();
    if let Some((kind, name)) = role_ref(object) {
        fields.push(field(FIELD_ROLE_REF, format!("{kind}/{name}")));
    }
    let subjects = subjects_of(object);
    fields.push(field(FIELD_SUBJECT_COUNT, subjects.len().to_string()));
    fields.extend(subjects.iter().take(MAX_LINES).map(|subject| {
        field(
            FIELD_SUBJECT,
            format!(
                "{} | {} | {}",
                subject.kind,
                subject.namespace.as_deref().unwrap_or_default(),
                subject.name
            ),
        )
    }));
    fields
}

// ------------------------------------------------------------------ relations

fn related(
    label: &str,
    kind_name: &str,
    namespace: Option<&str>,
    name: &str,
    context: &RelationContext<'_>,
) -> RelatedObject {
    let key = context.key_of(kind_name, namespace, name);
    RelatedObject {
        relation: RelationKind::Related,
        label: Some(label.to_string()),
        kind_name: kind_name.to_string(),
        namespace: key.as_ref().map_or_else(
            || namespace.map(str::to_string),
            |key| key.namespace.clone(),
        ),
        name: name.to_string(),
        key,
    }
}

/// The binding rows loaded now (RoleBindings and ClusterRoleBindings), with the
/// Kubernetes kind of each.
fn binding_rows<'a>(
    context: &'a RelationContext<'_>,
) -> impl Iterator<Item = (&'static str, &'a GenericRow)> {
    let role_bindings = Kind::Resource(ResourceId::of(RBAC_GROUP, "rolebindings"));
    let cluster_role_bindings = Kind::Resource(ResourceId::of(RBAC_GROUP, "clusterrolebindings"));
    context.rows.iter().filter_map(move |row| {
        if row.key.kind == role_bindings {
            Some(("RoleBinding", row))
        } else if row.key.kind == cluster_role_bindings {
            Some(("ClusterRoleBinding", row))
        } else {
            None
        }
    })
}

/// Whether one text cell of a row lists `wanted` (cells are comma-separated lists).
fn row_lists(row: &GenericRow, wanted: &str) -> bool {
    row.cells.iter().any(|cell| match cell {
        kd_api::resources::CellValue::Text(text) => {
            text.split(',').any(|part| part.trim() == wanted)
        }
        _ => false,
    })
}

/// The loaded binding rows that list `wanted` (`ns/name` of a ServiceAccount,
/// `Role/name`, `ClusterRole/name`), limited to `namespace` when given.
fn bound_by(
    wanted: &str,
    namespace: Option<&str>,
    cluster_bindings_too: bool,
    context: &RelationContext<'_>,
) -> Vec<RelatedObject> {
    binding_rows(context)
        .filter(|(kind_name, _)| cluster_bindings_too || *kind_name == "RoleBinding")
        .filter(|(_, row)| namespace.is_none() || row.key.namespace.as_deref() == namespace)
        .filter(|(_, row)| row_lists(row, wanted))
        .map(|(kind_name, row)| RelatedObject {
            relation: RelationKind::Related,
            label: Some(RELATION_BOUND_BY.to_string()),
            kind_name: kind_name.to_string(),
            namespace: row.key.namespace.clone(),
            name: row.key.name.clone(),
            key: Some(row.key.clone()),
        })
        .collect()
}

fn pods(
    keys: Vec<ObjectKey>,
    label: &str,
    context: &RelationContext<'_>,
) -> impl Iterator<Item = RelatedObject> {
    let label = label.to_string();
    let context = *context;
    keys.into_iter()
        .take(MAX_PODS)
        .map(move |key| context.pod(&key, &label))
}

fn service_account_relations(object: &Value, context: &RelationContext<'_>) -> Vec<RelatedObject> {
    let Some(name) = text_at(object, &["metadata", "name"]) else {
        return Vec::new();
    };
    let namespace = text_at(object, &["metadata", "namespace"]).unwrap_or_default();
    let mut relations: Vec<RelatedObject> = pods(
        context.pods.pods_of_service_account(namespace, name),
        RELATION_SA_POD,
        context,
    )
    .collect();
    for secret in names_at(object, "imagePullSecrets") {
        relations.push(related(
            RELATION_PULL_SECRET,
            "Secret",
            Some(namespace),
            &secret,
            context,
        ));
    }
    for secret in names_at(object, "secrets") {
        relations.push(related(
            RELATION_TOKEN_SECRET,
            "Secret",
            Some(namespace),
            &secret,
            context,
        ));
    }
    relations.extend(bound_by(
        &format!("{namespace}/{name}"),
        None,
        true,
        context,
    ));
    relations
}

fn role_relations(
    object: &Value,
    cluster: bool,
    context: &RelationContext<'_>,
) -> Vec<RelatedObject> {
    let Some(name) = text_at(object, &["metadata", "name"]) else {
        return Vec::new();
    };
    if !cluster {
        let namespace = text_at(object, &["metadata", "namespace"]);
        return bound_by(&format!("Role/{name}"), namespace, false, context);
    }
    let mut relations = bound_by(&format!("ClusterRole/{name}"), None, true, context);
    // An aggregated ClusterRole: the loaded ClusterRoles its selectors match.
    let cluster_roles = Kind::Resource(ResourceId::of(RBAC_GROUP, "clusterroles"));
    let selectors = value_at(object, &["aggregationRule", "clusterRoleSelectors"])
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    for row in context
        .rows
        .iter()
        .filter(|row| row.key.kind == cluster_roles)
    {
        if row.key.name != name
            && selectors
                .iter()
                .any(|selector| matches_labels(selector, &row.labels))
        {
            relations.push(related(
                RELATION_AGGREGATES,
                "ClusterRole",
                None,
                &row.key.name,
                context,
            ));
        }
    }
    // A ClusterRole aggregated into a default role (`aggregate-to-view: "true"`).
    for role in aggregated_into(object) {
        if AGGREGATING_ROLES.contains(&role.as_str()) {
            relations.push(related(
                RELATION_AGGREGATED_INTO,
                "ClusterRole",
                None,
                &role,
                context,
            ));
        }
    }
    relations
}

/// Whether labels match the `matchLabels` of a selector (a selector with
/// `matchExpressions` only matches nothing here: the rows do not say enough).
pub fn matches_labels(selector: &Value, labels: &[(String, String)]) -> bool {
    let Some(wanted) = selector.get("matchLabels").and_then(Value::as_object) else {
        return false;
    };
    if wanted.is_empty() {
        return false;
    }
    wanted.iter().all(|(key, value)| {
        labels
            .iter()
            .any(|(label, current)| label == key && Some(current.as_str()) == value.as_str())
    })
}

fn binding_relations(object: &Value, context: &RelationContext<'_>) -> Vec<RelatedObject> {
    let mut relations = Vec::new();
    let binding_namespace = text_at(object, &["metadata", "namespace"]);
    if let Some((kind, name)) = role_ref(object) {
        let namespace = if kind == "Role" {
            binding_namespace
        } else {
            None
        };
        relations.push(related(RELATION_ROLE_REF, kind, namespace, name, context));
    }
    let subjects = subjects_of(object);
    let mut granted = Vec::new();
    for subject in &subjects {
        if subject.kind == "ServiceAccount" {
            let namespace = subject.namespace.as_deref().unwrap_or_default();
            relations.push(related(
                RELATION_SUBJECT,
                "ServiceAccount",
                Some(namespace),
                &subject.name,
                context,
            ));
            granted.extend(
                context
                    .pods
                    .pods_of_service_account(namespace, &subject.name),
            );
        } else {
            relations.push(RelatedObject {
                relation: RelationKind::Related,
                label: Some(RELATION_SUBJECT.to_string()),
                kind_name: subject.kind.clone(),
                namespace: None,
                name: subject.name.clone(),
                key: None,
            });
        }
    }
    relations.extend(pods(granted, RELATION_GRANTED_POD, context));
    relations
}
