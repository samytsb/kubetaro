//! Argo CD (group `argoproj.io`): the hooks of its kinds in the generic browser, read
//! by the "Why?" of an Application in the UI too.
//!
//! - Applications: the severity of a row comes from the `Sync Status` and `Health
//!   Status` columns the Argo CD CRD prints; the "Résumé" (and the Why tab of the
//!   detail of an Application) reads the full object: project, destination, source,
//!   revision, sync and health with their messages, the last operation, the
//!   conditions, and the managed resources that are not synced or not healthy.
//! - ApplicationSets: their CRD prints nothing, so the list reads two columns from the object,
//!   where they stand and how many Applications they made ([`crate::application_set`]).
//! - Rollouts of Argo Rollouts: the phase, the step and the weight, which their CRD does not
//!   print either ([`crate::argo_rollout`]).
//! - AppProjects: listed with the defaults.
//!
//! Argo CD is not a group of Kubernetes itself: its kinds go to "Ressources
//! personnalisées" like any CRD, with these hooks ([`super::enricher_for`]). It is not
//! one of the six groups of [`super::groups`], so a cluster without Argo CD never
//! lists it.

use kd_api::application_set::APPLICATION_SETS;
use kd_api::argo_rollout::ROLLOUTS;
use kd_api::resources::argo::application_severity;
use kd_api::resources::{
    ColumnType, KindCategory, RelatedObject, RelationKind, ResourceKind, SummaryField,
};
use kd_api::rows::Severity;
use kd_api::view::{ListView, ViewMarks};
use serde_json::Value;

use super::{
    KindEnricher, KindRef, RelationContext, RowCells, StatusColumn, field, text_at, value_at,
};
use crate::application::syncs_by_itself;
use crate::model::text::{clean_address, clean_message};

pub use kd_api::resources::argo::{APPLICATIONS, GROUP as ARGO_GROUP, columns, fields};

/// The kinds of Argo CD, in sidebar order.
pub const KINDS: &[KindRef] = &[
    KindRef::namespaced(ARGO_GROUP, "v1alpha1", "applications", "Application"),
    KindRef::namespaced(ARGO_GROUP, "v1alpha1", "applicationsets", "ApplicationSet"),
    KindRef::namespaced(ARGO_GROUP, "v1alpha1", "appprojects", "AppProject"),
];

/// The columns of Applications shown by default.
const APPLICATION_COLUMNS: &[&str] = &[
    "Name",
    columns::PROJECT,
    columns::SYNC,
    columns::HEALTH,
    columns::REVISION,
    "Age",
];

/// The columns of Rollouts the app adds.
pub mod rollout_columns {
    /// `.status.phase`.
    pub const PHASE: &str = "Phase";
    /// The current step and how many there are.
    pub const STEP: &str = "Step";
    /// The weight of the new version in place.
    pub const WEIGHT: &str = "Weight (%)";
}

/// The columns of ApplicationSets the app adds.
pub mod set_columns {
    /// Where it stands.
    pub const STATUS: &str = "Status";
    /// How many Applications it made.
    pub const APPLICATIONS: &str = "Applications";
}

const ROLLOUT_STATUS_COLUMNS: &[StatusColumn] = &[
    StatusColumn {
        name: rollout_columns::PHASE,
        column_type: ColumnType::String,
        path: &["phase"],
        priority: 0,
        cell: None,
    },
    StatusColumn {
        name: rollout_columns::STEP,
        column_type: ColumnType::String,
        path: &[],
        priority: 0,
        cell: Some(crate::argo_rollout::step_cell),
    },
    StatusColumn {
        name: rollout_columns::WEIGHT,
        column_type: ColumnType::Integer,
        path: &[],
        priority: 0,
        cell: Some(crate::argo_rollout::weight_cell),
    },
];

/// The columns of Rollouts shown by default.
const ROLLOUT_COLUMNS: &[&str] = &[
    "Name",
    rollout_columns::PHASE,
    rollout_columns::STEP,
    rollout_columns::WEIGHT,
    "Desired",
    "Available",
    "Age",
];

const SET_STATUS_COLUMNS: &[StatusColumn] = &[
    StatusColumn {
        name: set_columns::STATUS,
        column_type: ColumnType::String,
        path: &[],
        priority: 0,
        cell: Some(crate::application_set::status_cell),
    },
    StatusColumn {
        name: set_columns::APPLICATIONS,
        column_type: ColumnType::Integer,
        path: &[],
        priority: 0,
        cell: Some(crate::application_set::count_cell),
    },
];

/// The columns of ApplicationSets shown by default.
const SET_COLUMNS: &[&str] = &[
    "Name",
    set_columns::STATUS,
    set_columns::APPLICATIONS,
    "Age",
];

/// Most resources listed in the summary of an Application.
pub const MAX_RESOURCES: usize = 20;

/// The hooks of the Argo CD kinds.
#[derive(Debug, Clone, Copy, Default)]
pub struct ArgoKinds;

impl KindEnricher for ArgoKinds {
    fn views(&self, kind: &ResourceKind) -> &'static [ListView] {
        if kind.plural == APPLICATIONS {
            &[
                ListView::Degraded,
                ListView::OutOfSync,
                ListView::Progressing,
            ]
        } else if matches!(kind.plural.as_str(), ROLLOUTS | APPLICATION_SETS) {
            super::FAILING_WARNING
        } else {
            &[]
        }
    }

    fn view_marks(&self, kind: &ResourceKind, row: RowCells<'_>, severity: Severity) -> ViewMarks {
        if kind.plural != APPLICATIONS {
            return super::severity_marks(severity);
        }
        let health = row.text(columns::HEALTH);
        ViewMarks::NONE
            .with_if(
                ListView::Degraded,
                matches!(health, Some("Degraded" | "Missing")),
            )
            .with_if(
                ListView::OutOfSync,
                row.text(columns::SYNC) == Some("OutOfSync"),
            )
            .with_if(ListView::Progressing, health == Some("Progressing"))
    }

    fn category(&self) -> KindCategory {
        KindCategory::Custom
    }

    fn kinds(&self) -> &'static [KindRef] {
        KINDS
    }

    fn severity(&self, kind: &ResourceKind, row: RowCells<'_>) -> Severity {
        match kind.plural.as_str() {
            APPLICATIONS => {
                application_severity(row.text(columns::SYNC), row.text(columns::HEALTH))
            }
            ROLLOUTS => crate::argo_rollout::severity(row.text(rollout_columns::PHASE)),
            APPLICATION_SETS => crate::application_set::severity(row.text(set_columns::STATUS)),
            _ => Severity::Unknown,
        }
    }

    fn summary_fields(&self, kind: &ResourceKind, object: &Value) -> Vec<SummaryField> {
        if kind.plural == APPLICATIONS {
            application_fields(object)
        } else {
            Vec::new()
        }
    }

    fn relations(
        &self,
        kind: &ResourceKind,
        object: &Value,
        context: &RelationContext<'_>,
    ) -> Vec<RelatedObject> {
        if kind.plural == ROLLOUTS {
            rollout_relations(object, context)
        } else {
            Vec::new()
        }
    }

    fn preferred_columns(&self, kind: &ResourceKind) -> Option<&'static [&'static str]> {
        match kind.plural.as_str() {
            APPLICATIONS => Some(APPLICATION_COLUMNS),
            ROLLOUTS => Some(ROLLOUT_COLUMNS),
            APPLICATION_SETS => Some(SET_COLUMNS),
            _ => None,
        }
    }

    fn status_columns(&self, kind: &ResourceKind) -> &'static [StatusColumn] {
        match kind.plural.as_str() {
            ROLLOUTS => ROLLOUT_STATUS_COLUMNS,
            APPLICATION_SETS => SET_STATUS_COLUMNS,
            _ => &[],
        }
    }
}

/// What the spec of a Rollout names: the workload it takes its Pods from, then the Services of
/// its strategy, each once.
fn rollout_relations(object: &Value, context: &RelationContext<'_>) -> Vec<RelatedObject> {
    let text = |path: &[&str]| text_at(object, path).filter(|text| !text.is_empty());
    let namespace = text(&["metadata", "namespace"]);
    let mut named = Vec::new();
    if let (Some(kind), Some(name)) = (
        text(&["spec", "workloadRef", "kind"]),
        text(&["spec", "workloadRef", "name"]),
    ) {
        named.push((text(&["spec", "workloadRef", "apiVersion"]), kind, name));
    }
    let services: [&[&str]; 6] = [
        &["spec", "strategy", "canary", "stableService"],
        &["spec", "strategy", "canary", "canaryService"],
        &["spec", "strategy", "canary", "pingPong", "pingService"],
        &["spec", "strategy", "canary", "pingPong", "pongService"],
        &["spec", "strategy", "blueGreen", "activeService"],
        &["spec", "strategy", "blueGreen", "previewService"],
    ];
    for path in services {
        if let Some(name) = text(path) {
            let service = (Some("v1"), "Service", name);
            if !named.contains(&service) {
                named.push(service);
            }
        }
    }
    named
        .into_iter()
        .map(|(api_version, kind, name)| RelatedObject {
            relation: RelationKind::Related,
            label: None,
            kind_name: kind.to_string(),
            namespace: namespace.map(str::to_string),
            name: name.to_string(),
            key: context.key_in(api_version, kind, namespace, name),
        })
        .collect()
}

/// The summary lines of an Application, from its full object (sanitized).
fn application_fields(object: &Value) -> Vec<SummaryField> {
    let mut lines = Vec::new();
    let mut push = |label: &str, value: Option<String>| {
        if let Some(value) = value.filter(|value| !value.trim().is_empty()) {
            lines.push(field(label, value));
        }
    };
    push(
        fields::PROJECT,
        text_at(object, &["spec", "project"]).map(str::to_string),
    );
    push(fields::DESTINATION, destination(object));
    push(fields::SOURCE, source(object));
    push(
        fields::SYNC,
        text_at(object, &["status", "sync", "status"]).map(str::to_string),
    );
    push(fields::REVISION, revision(object));
    push(
        fields::HEALTH,
        text_at(object, &["status", "health", "status"]).map(str::to_string),
    );
    push(
        fields::HEALTH_MESSAGE,
        text_at(object, &["status", "health", "message"]).map(clean_message),
    );
    push(fields::AUTO_SYNC, auto_sync(object));
    push(
        fields::OPERATION,
        text_at(object, &["status", "operationState", "phase"]).map(str::to_string),
    );
    push(
        fields::OPERATION_MESSAGE,
        text_at(object, &["status", "operationState", "message"]).map(clean_message),
    );
    push(
        fields::OPERATION_FINISHED,
        text_at(object, &["status", "operationState", "finishedAt"]).map(str::to_string),
    );
    for condition in array_at(object, &["status", "conditions"]) {
        let kind = text_at(condition, &["type"]).unwrap_or("Condition");
        let message = clean_message(text_at(condition, &["message"]).unwrap_or_default());
        push(fields::CONDITION, Some(format!("{kind} : {message}")));
    }
    let drifted: Vec<String> = array_at(object, &["status", "resources"])
        .filter_map(drifted_resource)
        .collect();
    let more = drifted.len().saturating_sub(MAX_RESOURCES);
    for resource in drifted.into_iter().take(MAX_RESOURCES) {
        push(fields::RESOURCE, Some(resource));
    }
    if more > 0 {
        push(fields::MORE_RESOURCES, Some(more.to_string()));
    }
    lines
}

/// The items of the array at a JSON path (none when it is not an array).
fn array_at<'a>(object: &'a Value, path: &[&str]) -> impl Iterator<Item = &'a Value> {
    value_at(object, path)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

/// `in-cluster / payments`: the cluster (its name, else its server) and the namespace.
fn destination(object: &Value) -> Option<String> {
    let cluster = text_at(object, &["spec", "destination", "name"])
        .map(str::to_string)
        .or_else(|| text_at(object, &["spec", "destination", "server"]).map(clean_address));
    let namespace = text_at(object, &["spec", "destination", "namespace"]);
    match (cluster, namespace) {
        (Some(cluster), Some(namespace)) => Some(format!("{cluster} / {namespace}")),
        (cluster, namespace) => cluster.or(namespace.map(str::to_string)),
    }
}

/// `https://git.example.com/apps.git · charts/api @ main`: the repository, the path or
/// chart and the target revision of the source (the first one of a multi-source
/// application, with how many others).
fn source(object: &Value) -> Option<String> {
    let (source, others) = match value_at(object, &["spec", "source"]) {
        Some(source) => (source, 0),
        None => {
            let mut sources = array_at(object, &["spec", "sources"]);
            let first = sources.next()?;
            (first, sources.count())
        }
    };
    let repository = text_at(source, &["repoURL"])?;
    let mut text = clean_address(repository);
    if let Some(path) = text_at(source, &["path"]).or_else(|| text_at(source, &["chart"])) {
        text.push_str(&format!(" · {path}"));
    }
    if let Some(target) = text_at(source, &["targetRevision"]) {
        text.push_str(&format!(" @ {}", short_revision(target)));
    }
    if others > 0 {
        text.push_str(&format!(" (+{others})"));
    }
    Some(text)
}

/// The first 12 characters of a commit (40 hexadecimal digits or more); a branch, a tag or the
/// version of a chart as it is.
fn short_revision(revision: &str) -> &str {
    let is_commit = revision.len() >= 40 && revision.bytes().all(|byte| byte.is_ascii_hexdigit());
    if is_commit { &revision[..12] } else { revision }
}

/// The revision synced, those of a multi-source application joined.
fn revision(object: &Value) -> Option<String> {
    if let Some(revision) = text_at(object, &["status", "sync", "revision"]) {
        return Some(short_revision(revision).to_string());
    }
    let revisions: Vec<&str> = array_at(object, &["status", "sync", "revisions"])
        .filter_map(Value::as_str)
        .map(short_revision)
        .collect();
    (!revisions.is_empty()).then(|| revisions.join(", "))
}

/// `prune, selfHeal` when the sync is automated, `manual` otherwise.
fn auto_sync(object: &Value) -> Option<String> {
    let Some(automated) =
        value_at(object, &["spec", "syncPolicy", "automated"]).filter(|_| syncs_by_itself(object))
    else {
        return Some("manual".to_string());
    };
    let options: Vec<&str> = ["prune", "selfHeal"]
        .into_iter()
        .filter(|option| automated.get(option).and_then(Value::as_bool) == Some(true))
        .collect();
    Some(if options.is_empty() {
        "automated".to_string()
    } else {
        format!("automated ({})", options.join(", "))
    })
}

/// `Deployment payments/api · OutOfSync · Degraded : message` for a managed resource
/// that is not synced or not healthy; `None` for one that is fine.
fn drifted_resource(resource: &Value) -> Option<String> {
    let sync = text_at(resource, &["status"]);
    let health = text_at(resource, &["health", "status"]);
    let synced = sync.is_none_or(|sync| sync == "Synced");
    let healthy = health.is_none_or(|health| health == "Healthy");
    if synced && healthy {
        return None;
    }
    let kind = text_at(resource, &["kind"]).unwrap_or("?");
    let name = text_at(resource, &["name"]).unwrap_or("?");
    let mut text = match text_at(resource, &["namespace"]).filter(|ns| !ns.is_empty()) {
        Some(namespace) => format!("{kind} {namespace}/{name}"),
        None => format!("{kind} {name}"),
    };
    for status in [sync.filter(|_| !synced), health.filter(|_| !healthy)]
        .into_iter()
        .flatten()
    {
        text.push_str(&format!(" · {status}"));
    }
    if let Some(message) = text_at(resource, &["health", "message"]) {
        text.push_str(&format!(" : {}", clean_message(message)));
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_summary_says_what_drifts_and_why() {
        let object = json!({
            "spec": {
                "project": "payments",
                "destination": {"server": "https://kubernetes.default.svc", "namespace": "payments"},
                "source": {"repoURL": "https://git.example.com/apps.git", "path": "payments/api",
                    "targetRevision": "main"},
                "syncPolicy": {"automated": {"prune": true, "selfHeal": true}},
            },
            "status": {
                "sync": {"status": "OutOfSync", "revision": "4f1c2a4e9b7d4e3fa1c28d9e0f1a2b3c4d5e6f70"},
                "health": {"status": "Degraded"},
                "operationState": {"phase": "Failed", "message": "one or more objects failed to apply",
                    "finishedAt": "2026-11-17T12:30:00Z"},
                "conditions": [{"type": "SyncError", "message": "Failed sync attempt"}],
                "resources": [
                    {"kind": "Deployment", "namespace": "payments", "name": "api", "status": "Synced",
                        "health": {"status": "Degraded", "message": "Deployment exceeded its progress deadline"}},
                    {"kind": "ConfigMap", "namespace": "payments", "name": "api-config", "status": "OutOfSync"},
                    {"kind": "Service", "namespace": "payments", "name": "api", "status": "Synced",
                        "health": {"status": "Healthy"}},
                ],
            },
        });
        let lines: Vec<(String, String)> = application_fields(&object)
            .into_iter()
            .map(|line| (line.label, line.value))
            .collect();
        let value = |label: &str| {
            lines
                .iter()
                .filter(|(key, _)| key == label)
                .map(|(_, value)| value.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(value(fields::PROJECT), ["payments"]);
        assert_eq!(
            value(fields::DESTINATION),
            ["https://kubernetes.default.svc / payments"]
        );
        assert_eq!(
            value(fields::SOURCE),
            ["https://git.example.com/apps.git · payments/api @ main"]
        );
        assert_eq!(value(fields::REVISION), ["4f1c2a4e9b7d"]);
        assert_eq!(value(fields::AUTO_SYNC), ["automated (prune, selfHeal)"]);
        assert_eq!(value(fields::OPERATION), ["Failed"]);
        assert_eq!(
            value(fields::CONDITION),
            ["SyncError : Failed sync attempt"]
        );
        assert_eq!(
            value(fields::RESOURCE),
            [
                "Deployment payments/api · Degraded : Deployment exceeded its progress deadline",
                "ConfigMap payments/api-config · OutOfSync",
            ]
        );
        assert!(value(fields::MORE_RESOURCES).is_empty());
    }

    #[test]
    fn a_source_that_follows_a_commit_shows_its_start() {
        let commit = "19af9983186b4c2d8e0f7a61b5c3d9e8f0a1b2c3";
        let sha256 = format!("{commit}{}", "0".repeat(24));
        for (target, shown) in [
            (commit, "19af9983186b"),
            (sha256.as_str(), "19af9983186b"),
            ("main", "main"),
            ("1.42.0", "1.42.0"),
            // A tag is as long as it wants to be.
            (
                "release-2026-12-27-with-a-name-of-forty-characters",
                "release-2026-12-27-with-a-name-of-forty-characters",
            ),
        ] {
            let object = json!({"spec": {"source": {
                "repoURL": "https://git.example.com/apps.git", "path": "payments/api",
                "targetRevision": target,
            }}});
            assert_eq!(
                source(&object),
                Some(format!(
                    "https://git.example.com/apps.git · payments/api @ {shown}"
                ))
            );
        }
    }

    #[test]
    fn its_messages_lose_their_tokens_and_the_secrets_of_their_addresses() {
        let raw = "git https://bot:witness@git.example.com/x.git?a=1: Bearer kd-witness-token";
        let object = json!({
            "status": {
                "health": {"status": "Degraded", "message": raw},
                "operationState": {"phase": "Failed", "message": raw},
                "conditions": [{"type": "SyncError", "message": raw}],
                "resources": [{"kind": "Deployment", "name": "api", "status": "Synced",
                    "health": {"status": "Degraded", "message": raw}}],
            },
        });
        let clean = "git https://git.example.com/x.git?… Bearer [redacted]";
        let said: Vec<String> = application_fields(&object)
            .into_iter()
            .filter(|line| line.value.contains("git.example.com"))
            .map(|line| line.value)
            .collect();
        assert_eq!(
            said,
            [
                clean.to_string(),
                clean.to_string(),
                format!("SyncError : {clean}"),
                format!("Deployment api · Degraded : {clean}"),
            ]
        );
    }

    #[test]
    fn the_addresses_of_an_application_have_no_account_and_no_query() {
        let object = json!({"spec": {
            "destination": {"server": "https://bot:witness@far.example.com", "namespace": "shop"},
            "source": {"repoURL": "https://bot:witness@git.example.com/x.git?key=witness",
                "path": "deploy"},
        }});
        let lines = application_fields(&object);
        let shown = |label: &str| {
            let mut of = lines.iter().filter(|line| line.label == label);
            of.next().map(|line| line.value.as_str())
        };
        assert_eq!(
            shown(fields::DESTINATION),
            Some("https://far.example.com / shop")
        );
        assert_eq!(
            shown(fields::SOURCE),
            Some("https://git.example.com/x.git?… · deploy")
        );
    }

    #[test]
    fn the_columns_of_the_application_sets_end_with_their_age() {
        let kind = crate::kinds::resource_kind(
            &KindRef::namespaced(ARGO_GROUP, "v1alpha1", APPLICATION_SETS, "ApplicationSet"),
            KindCategory::Custom,
        );
        assert_eq!(
            ArgoKinds.preferred_columns(&kind),
            Some(&["Name", "Status", "Applications", "Age"][..])
        );
    }

    #[test]
    fn long_lists_are_cut_and_text_is_made_safe() {
        let resources: Vec<Value> = (0..25)
            .map(|index| json!({"kind": "ConfigMap", "name": format!("c{index}"), "status": "OutOfSync"}))
            .collect();
        let object = json!({
            "spec": {"project": "evil\u{202E}name"},
            "status": {"resources": resources},
        });
        let lines = application_fields(&object);
        let resources = lines
            .iter()
            .filter(|line| line.label == fields::RESOURCE)
            .count();
        assert_eq!(resources, MAX_RESOURCES);
        let more = lines
            .iter()
            .find(|line| line.label == fields::MORE_RESOURCES)
            .map(|line| line.value.as_str());
        assert_eq!(more, Some("5"));
        let project = lines
            .iter()
            .find(|line| line.label == fields::PROJECT)
            .unwrap();
        assert!(!project.value.contains('\u{202E}'), "{}", project.value);
        // A manual application says so.
        assert!(
            lines
                .iter()
                .any(|line| line.label == fields::AUTO_SYNC && line.value == "manual")
        );
    }
}
