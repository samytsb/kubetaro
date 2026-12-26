//! The "Workloads" group of the generic browser: Pods, Deployments, StatefulSets,
//! DaemonSets, ReplicaSets, ReplicationControllers, Jobs and CronJobs.
//!
//! The kinds below decide the sidebar section of the discovered kinds and are the kind
//! list of a cluster whose discovery failed. The hooks (see [`super::KindEnricher`]):
//! - severity: from the replica counts of the `Table` cells (`Ready`, `Available`,
//!   `Desired`), the `Status` of a Job and `Suspend` of a CronJob;
//! - summary: replica counts, strategy, revisions, node selector, completions and
//!   times, read from the object;
//! - ports: the container ports of the Pod template of a Deployment or a StatefulSet
//!   (the kinds a forward can target), each with its container;
//! - relations: the Pods of a Deployment (through its ReplicaSets), the claims and the
//!   Service of a StatefulSet, the Nodes of a DaemonSet, the Jobs and Pods of a
//!   CronJob, and for every workload its ServiceAccount and the Secrets and ConfigMaps
//!   of its Pod template (names only, never a value).
//!
//! ReplicationControllers have the default hooks: the columns of the server (desired,
//! current and ready replicas), no severity, no summary line of their own.
//!
//! Owners and children by owner uid are found generically (`resources::detail`).

use std::collections::BTreeSet;

use kd_api::ObjectKey;
use kd_api::detail::PortView;
use kd_api::port_forward::MAX_PORTS;
use kd_api::resources::{KindCategory, RelatedObject, RelationKind, ResourceKind, SummaryField};
use kd_api::rows::Severity;
use kd_api::view::{ListView, ViewMarks};
use serde_json::Value;

use super::{
    KindEnricher, KindRef, RelationContext, RowCells, field, port_view, text_at, value_at,
};
use crate::model::uid::Uid;

/// The kinds of the group, in sidebar order.
const KINDS: &[KindRef] = &[
    KindRef::namespaced("", "v1", "pods", "Pod"),
    KindRef::namespaced("apps", "v1", "deployments", "Deployment"),
    KindRef::namespaced("apps", "v1", "statefulsets", "StatefulSet"),
    KindRef::namespaced("apps", "v1", "daemonsets", "DaemonSet"),
    KindRef::namespaced("apps", "v1", "replicasets", "ReplicaSet"),
    KindRef::namespaced("", "v1", "replicationcontrollers", "ReplicationController"),
    KindRef::namespaced("batch", "v1", "jobs", "Job"),
    KindRef::namespaced("batch", "v1", "cronjobs", "CronJob"),
];

/// Most related objects one hook adds (Pods, claims, Nodes...).
const MAX_RELATED: usize = 50;

/// Catalog keys of the summary fields of this group.
pub mod field_keys {
    /// "Pods voulus".
    pub const DESIRED: &str = "kinds.field.desired";
    /// "Pods actuels".
    pub const CURRENT: &str = "kinds.field.current";
    /// "Pods à jour".
    pub const UPDATED: &str = "kinds.field.updated";
    /// "Pods prêts".
    pub const READY: &str = "kinds.field.ready";
    /// "Pods disponibles".
    pub const AVAILABLE: &str = "kinds.field.available";
    /// "Pods mal placés".
    pub const MISSCHEDULED: &str = "kinds.field.misscheduled";
    /// "Stratégie".
    pub const STRATEGY: &str = "kinds.field.strategy";
    /// "Surplus maximal".
    pub const MAX_SURGE: &str = "kinds.field.max_surge";
    /// "Indisponibles au maximum".
    pub const MAX_UNAVAILABLE: &str = "kinds.field.max_unavailable";
    /// "En pause".
    pub const PAUSED: &str = "kinds.field.paused";
    /// "Sélecteur".
    pub const SELECTOR: &str = "kinds.field.selector";
    /// "Images".
    pub const IMAGES: &str = "kinds.field.images";
    /// "Service gouvernant".
    pub const SERVICE_NAME: &str = "kinds.field.service_name";
    /// "Révision actuelle".
    pub const CURRENT_REVISION: &str = "kinds.field.current_revision";
    /// "Révision cible".
    pub const UPDATE_REVISION: &str = "kinds.field.update_revision";
    /// "Gestion des Pods".
    pub const POD_MANAGEMENT: &str = "kinds.field.pod_management";
    /// "Modèles de volumes".
    pub const CLAIM_TEMPLATES: &str = "kinds.field.claim_templates";
    /// "Sélecteur de nœuds".
    pub const NODE_SELECTOR: &str = "kinds.field.node_selector";
    /// "Complétions".
    pub const COMPLETIONS: &str = "kinds.field.completions";
    /// "Parallélisme".
    pub const PARALLELISM: &str = "kinds.field.parallelism";
    /// "Pods réussis".
    pub const SUCCEEDED: &str = "kinds.field.succeeded";
    /// "Pods échoués".
    pub const FAILED: &str = "kinds.field.failed";
    /// "Pods actifs".
    pub const ACTIVE: &str = "kinds.field.active";
    /// "Limite d'essais".
    pub const BACKOFF_LIMIT: &str = "kinds.field.backoff_limit";
    /// "Démarré le".
    pub const STARTED_AT: &str = "kinds.field.started_at";
    /// "Terminé le".
    pub const COMPLETED_AT: &str = "kinds.field.completed_at";
    /// "Durée".
    pub const DURATION: &str = "kinds.field.duration";
    /// "Planning".
    pub const SCHEDULE: &str = "kinds.field.schedule";
    /// "Fuseau horaire".
    pub const TIME_ZONE: &str = "kinds.field.time_zone";
    /// "Suspendu".
    pub const SUSPEND: &str = "kinds.field.suspend";
    /// "Exécutions simultanées".
    pub const CONCURRENCY: &str = "kinds.field.concurrency";
    /// "Dernière planification".
    pub const LAST_SCHEDULE: &str = "kinds.field.last_schedule";
    /// "Dernier succès".
    pub const LAST_SUCCESS: &str = "kinds.field.last_success";
    /// "Jobs actifs".
    pub const ACTIVE_JOBS: &str = "kinds.field.active_jobs";
    /// "Historique gardé (réussis / échoués)".
    pub const HISTORY: &str = "kinds.field.history";
}

/// Catalog keys of the relation labels of this group.
pub mod relation_keys {
    /// "Pod géré" (a Pod of a ReplicaSet of a Deployment, of a Job of a CronJob).
    pub const MANAGED_POD: &str = "kinds.relation.managed_pod";
    /// "Volume du modèle" (a claim of a StatefulSet).
    pub const CLAIM_TEMPLATE: &str = "kinds.relation.claim_template";
    /// "Service gouvernant".
    pub const GOVERNING_SERVICE: &str = "kinds.relation.governing_service";
    /// "Compte de service".
    pub const SERVICE_ACCOUNT: &str = "kinds.relation.service_account";
    /// "Utilise" (a Secret, ConfigMap or claim of the Pod template).
    pub const USES: &str = "kinds.relation.uses";
    /// "Tourne sur" (a Node of a DaemonSet).
    pub const RUNS_ON: &str = "kinds.relation.runs_on";
    /// "Job actif".
    pub const ACTIVE_JOB: &str = "kinds.relation.active_job";
}

use field_keys as keys;

/// The hooks of the "Workloads" group.
#[derive(Debug, Clone, Copy, Default)]
pub struct WorkloadKinds;

impl KindEnricher for WorkloadKinds {
    fn views(&self, kind: &ResourceKind) -> &'static [ListView] {
        match kind.plural.as_str() {
            "deployments" => &[ListView::Unavailable, ListView::Progressing],
            "statefulsets" | "daemonsets" | "replicasets" | "jobs" => super::FAILING_WARNING,
            "cronjobs" => super::WARNING,
            _ => &[],
        }
    }

    fn view_marks(&self, kind: &ResourceKind, row: RowCells<'_>, severity: Severity) -> ViewMarks {
        if kind.plural != "deployments" {
            return super::severity_marks(severity);
        }
        // Desired replicas: the total of `Ready` ("2/3").
        let Some(desired) = row.text("Ready").and_then(ratio).map(|(_, total)| total) else {
            return ViewMarks::NONE;
        };
        let below = |value: Option<i64>| value.is_some_and(|value| value < desired);
        ViewMarks::NONE
            .with_if(ListView::Unavailable, below(row.integer("Available")))
            .with_if(ListView::Progressing, below(row.integer("Up-to-date")))
    }

    fn category(&self) -> KindCategory {
        KindCategory::Workloads
    }

    fn kinds(&self) -> &'static [KindRef] {
        KINDS
    }

    fn severity(&self, kind: &ResourceKind, row: RowCells<'_>) -> Severity {
        match kind.plural.as_str() {
            "deployments" => {
                let desired = row.text("Ready").and_then(ratio).map(|(_, total)| total);
                availability(desired, row.integer("Available"))
            }
            "statefulsets" => match row.text("Ready").and_then(ratio) {
                Some((ready, total)) => availability(Some(total), Some(ready)),
                None => Severity::Unknown,
            },
            "daemonsets" => availability(
                row.integer("Desired"),
                row.integer("Available").or_else(|| row.integer("Ready")),
            ),
            "replicasets" => availability(row.integer("Desired"), row.integer("Ready")),
            "jobs" => job_severity(row.text("Status"), row.text("Completions")),
            "cronjobs" => match row.text("Suspend") {
                Some(suspend) if suspend.eq_ignore_ascii_case("true") => Severity::Warning,
                Some(_) => Severity::Healthy,
                None => Severity::Unknown,
            },
            _ => Severity::Unknown,
        }
    }

    fn summary_fields(&self, kind: &ResourceKind, object: &Value) -> Vec<SummaryField> {
        match kind.plural.as_str() {
            "deployments" => deployment_fields(object),
            "statefulsets" => stateful_set_fields(object),
            "daemonsets" => daemon_set_fields(object),
            "replicasets" => replica_set_fields(object),
            "jobs" => job_fields(object),
            "cronjobs" => cron_job_fields(object),
            _ => Vec::new(),
        }
    }

    fn ports(&self, kind: &ResourceKind, object: &Value) -> Vec<PortView> {
        match kind.plural.as_str() {
            // The workloads a forward can target (`kd_api::port_forward::ForwardKind`).
            "deployments" | "statefulsets" => template_ports(pod_spec(object)),
            _ => Vec::new(),
        }
    }

    fn relations(
        &self,
        kind: &ResourceKind,
        object: &Value,
        context: &RelationContext<'_>,
    ) -> Vec<RelatedObject> {
        let Some(name) = text_at(object, &["metadata", "name"]) else {
            return Vec::new();
        };
        let namespace = text_at(object, &["metadata", "namespace"]);
        let uid = text_at(object, &["metadata", "uid"]).unwrap_or_default();
        let mut related = Related::default();
        match kind.plural.as_str() {
            "deployments" => {
                deployment_relations(&mut related, context, namespace, name, uid);
                template_relations(&mut related, context, namespace, pod_spec(object));
            }
            "statefulsets" => {
                stateful_set_relations(&mut related, context, namespace, name, object);
                template_relations(&mut related, context, namespace, pod_spec(object));
            }
            "daemonsets" => {
                node_relations(&mut related, context, uid);
                template_relations(&mut related, context, namespace, pod_spec(object));
            }
            "replicasets" | "jobs" => {
                template_relations(&mut related, context, namespace, pod_spec(object));
            }
            "cronjobs" => {
                cron_job_relations(&mut related, context, namespace, name, uid, object);
                let spec = value_at(object, &["spec", "jobTemplate", "spec", "template", "spec"]);
                template_relations(&mut related, context, namespace, spec);
            }
            _ => {}
        }
        related.items
    }
}

// --- Severity ---------------------------------------------------------------------

/// `ready/total` of a cell (`2/3`).
fn ratio(text: &str) -> Option<(i64, i64)> {
    let (ready, total) = text.split_once('/')?;
    Some((ready.trim().parse().ok()?, total.trim().parse().ok()?))
}

/// The severity of a workload from its wanted and available Pods: none available is
/// failing, some missing is a warning, none wanted is unknown (scaled to zero).
pub fn availability(desired: Option<i64>, available: Option<i64>) -> Severity {
    match (desired, available) {
        (Some(desired), _) if desired <= 0 => Severity::Unknown,
        (Some(_), Some(available)) if available <= 0 => Severity::Failing,
        (Some(desired), Some(available)) if available < desired => Severity::Warning,
        (Some(_), Some(_)) => Severity::Healthy,
        _ => Severity::Unknown,
    }
}

/// The severity of a Job: its `Status` column (Kubernetes 1.31 and later), else its
/// `Completions` (`1/3` still running).
fn job_severity(status: Option<&str>, completions: Option<&str>) -> Severity {
    match status {
        Some("Complete" | "SuccessCriteriaMet") => return Severity::Healthy,
        Some("Failed" | "FailureTarget") => return Severity::Failing,
        Some("Running") => return Severity::Progressing,
        Some("Suspended") => return Severity::Warning,
        _ => {}
    }
    match completions.and_then(ratio) {
        Some((done, total)) if total > 0 && done >= total => Severity::Healthy,
        Some(_) => Severity::Progressing,
        None => Severity::Unknown,
    }
}

// --- Summary ----------------------------------------------------------------------

fn int_at(object: &Value, path: &[&str]) -> Option<i64> {
    value_at(object, path)?.as_i64()
}

/// A count of `status`, `0` when absent (the API leaves zero counts out).
fn count(label: &str, object: &Value, path: &[&str]) -> SummaryField {
    field(label, int_at(object, path).unwrap_or(0).to_string())
}

/// A text or number at a path, when there is one.
fn word(label: &str, object: &Value, path: &[&str]) -> Option<SummaryField> {
    match value_at(object, path)? {
        Value::String(text) if !text.is_empty() => Some(field(label, text.clone())),
        Value::Number(number) => Some(field(label, number.to_string())),
        Value::Bool(flag) => Some(field(label, flag.to_string())),
        _ => None,
    }
}

/// A time at a path, written `2026-11-15 08:42:28 UTC`.
fn time(label: &str, object: &Value, path: &[&str]) -> Option<SummaryField> {
    let text = text_at(object, path)?;
    Some(field(label, format_time(text)))
}

/// `2026-11-15T08:42:28Z` as `2026-11-15 08:42:28 UTC`; any other text as it is.
pub fn format_time(text: &str) -> String {
    match text.parse::<jiff::Timestamp>() {
        Ok(at) => at.strftime("%Y-%m-%d %H:%M:%S UTC").to_string(),
        Err(_) => text.to_string(),
    }
}

/// `key=value, key=value` of a map of strings (labels, node selector).
fn pairs_at(object: &Value, path: &[&str]) -> Option<String> {
    let map = value_at(object, path)?.as_object()?;
    if map.is_empty() {
        return None;
    }
    let pairs: Vec<String> = map
        .iter()
        .map(|(key, value)| format!("{key}={}", value.as_str().unwrap_or_default()))
        .collect();
    Some(pairs.join(", "))
}

/// The `spec.template.spec` of a workload.
fn pod_spec(object: &Value) -> Option<&Value> {
    value_at(object, &["spec", "template", "spec"])
}

/// The ports of the regular containers of a Pod spec (the ones the dialog of a forward
/// proposes), in spec order, each with its container, at most [`MAX_PORTS`].
fn template_ports(spec: Option<&Value>) -> Vec<PortView> {
    spec.and_then(|spec| spec.get("containers"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .flat_map(|container| {
            let name = text_at(container, &["name"]);
            container
                .get("ports")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(move |entry| port_view(entry, "containerPort", name))
        })
        .take(MAX_PORTS)
        .collect()
}

/// The images of the containers of a Pod spec, without repeats.
fn images_of(spec: Option<&Value>) -> Option<SummaryField> {
    let spec = spec?;
    let mut images: Vec<&str> = Vec::new();
    for list in ["initContainers", "containers"] {
        for container in spec
            .get(list)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(image) = container.get("image").and_then(Value::as_str)
                && !images.contains(&image)
            {
                images.push(image);
            }
        }
    }
    (!images.is_empty()).then(|| field(keys::IMAGES, images.join(", ")))
}

fn selector_of(object: &Value) -> Option<SummaryField> {
    pairs_at(object, &["spec", "selector", "matchLabels"]).map(|text| field(keys::SELECTOR, text))
}

fn deployment_fields(object: &Value) -> Vec<SummaryField> {
    let mut fields = vec![
        field(
            keys::DESIRED,
            int_at(object, &["spec", "replicas"])
                .unwrap_or(1)
                .to_string(),
        ),
        count(keys::UPDATED, object, &["status", "updatedReplicas"]),
        count(keys::READY, object, &["status", "readyReplicas"]),
        count(keys::AVAILABLE, object, &["status", "availableReplicas"]),
    ];
    let strategy = text_at(object, &["spec", "strategy", "type"]).unwrap_or("RollingUpdate");
    fields.push(field(keys::STRATEGY, strategy));
    if strategy == "RollingUpdate" {
        let rolling = ["spec", "strategy", "rollingUpdate"];
        let surge = [rolling.as_slice(), &["maxSurge"]].concat();
        let unavailable = [rolling.as_slice(), &["maxUnavailable"]].concat();
        fields.push(
            word(keys::MAX_SURGE, object, &surge).unwrap_or_else(|| field(keys::MAX_SURGE, "25%")),
        );
        fields.push(
            word(keys::MAX_UNAVAILABLE, object, &unavailable)
                .unwrap_or_else(|| field(keys::MAX_UNAVAILABLE, "25%")),
        );
    }
    if value_at(object, &["spec", "paused"]).and_then(Value::as_bool) == Some(true) {
        fields.push(field(keys::PAUSED, "true"));
    }
    fields.extend(selector_of(object));
    fields.extend(images_of(pod_spec(object)));
    fields
}

fn stateful_set_fields(object: &Value) -> Vec<SummaryField> {
    let mut fields = vec![
        field(
            keys::DESIRED,
            int_at(object, &["spec", "replicas"])
                .unwrap_or(1)
                .to_string(),
        ),
        count(keys::CURRENT, object, &["status", "currentReplicas"]),
        count(keys::UPDATED, object, &["status", "updatedReplicas"]),
        count(keys::READY, object, &["status", "readyReplicas"]),
        count(keys::AVAILABLE, object, &["status", "availableReplicas"]),
    ];
    fields.extend(word(
        keys::CURRENT_REVISION,
        object,
        &["status", "currentRevision"],
    ));
    fields.extend(word(
        keys::UPDATE_REVISION,
        object,
        &["status", "updateRevision"],
    ));
    let strategy = text_at(object, &["spec", "updateStrategy", "type"]).unwrap_or("RollingUpdate");
    fields.push(field(keys::STRATEGY, strategy));
    fields.extend(word(keys::SERVICE_NAME, object, &["spec", "serviceName"]));
    fields.push(field(
        keys::POD_MANAGEMENT,
        text_at(object, &["spec", "podManagementPolicy"]).unwrap_or("OrderedReady"),
    ));
    let templates = claim_template_names(object);
    if !templates.is_empty() {
        fields.push(field(keys::CLAIM_TEMPLATES, templates.join(", ")));
    }
    fields.extend(selector_of(object));
    fields.extend(images_of(pod_spec(object)));
    fields
}

fn claim_template_names(object: &Value) -> Vec<&str> {
    value_at(object, &["spec", "volumeClaimTemplates"])
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|template| text_at(template, &["metadata", "name"]))
        .collect()
}

fn daemon_set_fields(object: &Value) -> Vec<SummaryField> {
    let mut fields = vec![
        count(keys::DESIRED, object, &["status", "desiredNumberScheduled"]),
        count(keys::CURRENT, object, &["status", "currentNumberScheduled"]),
        count(keys::READY, object, &["status", "numberReady"]),
        count(keys::UPDATED, object, &["status", "updatedNumberScheduled"]),
        count(keys::AVAILABLE, object, &["status", "numberAvailable"]),
    ];
    if let Some(misscheduled) = int_at(object, &["status", "numberMisscheduled"])
        && misscheduled > 0
    {
        fields.push(field(keys::MISSCHEDULED, misscheduled.to_string()));
    }
    let strategy = text_at(object, &["spec", "updateStrategy", "type"]).unwrap_or("RollingUpdate");
    fields.push(field(keys::STRATEGY, strategy));
    let node_selector = pairs_at(object, &["spec", "template", "spec", "nodeSelector"]);
    fields.push(field(
        keys::NODE_SELECTOR,
        node_selector.unwrap_or_else(|| "<none>".to_string()),
    ));
    fields.extend(selector_of(object));
    fields.extend(images_of(pod_spec(object)));
    fields
}

fn replica_set_fields(object: &Value) -> Vec<SummaryField> {
    let mut fields = vec![
        field(
            keys::DESIRED,
            int_at(object, &["spec", "replicas"])
                .unwrap_or(1)
                .to_string(),
        ),
        count(keys::CURRENT, object, &["status", "replicas"]),
        count(keys::READY, object, &["status", "readyReplicas"]),
        count(keys::AVAILABLE, object, &["status", "availableReplicas"]),
    ];
    fields.extend(selector_of(object));
    fields.extend(images_of(pod_spec(object)));
    fields
}

fn job_fields(object: &Value) -> Vec<SummaryField> {
    let succeeded = int_at(object, &["status", "succeeded"]).unwrap_or(0);
    let completions = int_at(object, &["spec", "completions"]);
    let mut fields = vec![field(
        keys::COMPLETIONS,
        match completions {
            Some(total) => format!("{succeeded}/{total}"),
            None => format!("{succeeded}/1"),
        },
    )];
    fields.extend(word(keys::PARALLELISM, object, &["spec", "parallelism"]));
    fields.push(field(keys::SUCCEEDED, succeeded.to_string()));
    fields.push(count(keys::FAILED, object, &["status", "failed"]));
    fields.push(count(keys::ACTIVE, object, &["status", "active"]));
    fields.push(field(
        keys::BACKOFF_LIMIT,
        int_at(object, &["spec", "backoffLimit"])
            .unwrap_or(6)
            .to_string(),
    ));
    fields.extend(time(keys::STARTED_AT, object, &["status", "startTime"]));
    fields.extend(time(
        keys::COMPLETED_AT,
        object,
        &["status", "completionTime"],
    ));
    if let Some(duration) = job_duration(object) {
        fields.push(field(keys::DURATION, duration));
    }
    fields.extend(images_of(pod_spec(object)));
    fields
}

/// The duration of a finished Job (`completionTime - startTime`), like `kubectl`.
fn job_duration(object: &Value) -> Option<String> {
    let start: jiff::Timestamp = text_at(object, &["status", "startTime"])?.parse().ok()?;
    let end: jiff::Timestamp = text_at(object, &["status", "completionTime"])?
        .parse()
        .ok()?;
    let seconds = end.as_second() - start.as_second();
    Some(human_duration(seconds))
}

/// A duration in seconds written like `kubectl` does: `45s`, `3m4s`, `75m`, `5h12m`,
/// `3d4h`, `12d`.
pub fn human_duration(seconds: i64) -> String {
    let seconds = seconds.max(0);
    let minutes = seconds / 60;
    let hours = minutes / 60;
    let days = hours / 24;
    if seconds < 120 {
        format!("{seconds}s")
    } else if minutes < 10 {
        format!("{minutes}m{}s", seconds % 60)
    } else if minutes < 180 {
        format!("{minutes}m")
    } else if hours < 8 {
        format!("{hours}h{}m", minutes % 60)
    } else if hours < 48 {
        format!("{hours}h")
    } else if hours < 192 {
        format!("{days}d{}h", hours % 24)
    } else {
        format!("{days}d")
    }
}

fn cron_job_fields(object: &Value) -> Vec<SummaryField> {
    let mut fields = Vec::new();
    fields.extend(word(keys::SCHEDULE, object, &["spec", "schedule"]));
    fields.extend(word(keys::TIME_ZONE, object, &["spec", "timeZone"]));
    let suspend = value_at(object, &["spec", "suspend"])
        .and_then(Value::as_bool)
        .unwrap_or(false);
    fields.push(field(keys::SUSPEND, suspend.to_string()));
    fields.push(field(
        keys::CONCURRENCY,
        text_at(object, &["spec", "concurrencyPolicy"]).unwrap_or("Allow"),
    ));
    fields.extend(time(
        keys::LAST_SCHEDULE,
        object,
        &["status", "lastScheduleTime"],
    ));
    fields.extend(time(
        keys::LAST_SUCCESS,
        object,
        &["status", "lastSuccessfulTime"],
    ));
    let active = value_at(object, &["status", "active"])
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    fields.push(field(keys::ACTIVE_JOBS, active.to_string()));
    let kept_succeeded = int_at(object, &["spec", "successfulJobsHistoryLimit"]).unwrap_or(3);
    let kept_failed = int_at(object, &["spec", "failedJobsHistoryLimit"]).unwrap_or(1);
    fields.push(field(
        keys::HISTORY,
        format!("{kept_succeeded} / {kept_failed}"),
    ));
    let template = value_at(object, &["spec", "jobTemplate", "spec", "template", "spec"]);
    fields.extend(images_of(template));
    fields
}

// --- Relations --------------------------------------------------------------------

/// The related objects found so far, without repeats.
#[derive(Default)]
struct Related {
    items: Vec<RelatedObject>,
    seen: BTreeSet<(String, Option<String>, String)>,
}

impl Related {
    fn push(
        &mut self,
        relation: RelationKind,
        label: Option<&str>,
        kind_name: &str,
        namespace: Option<&str>,
        name: &str,
        key: Option<ObjectKey>,
    ) {
        let id = (
            kind_name.to_string(),
            namespace.map(str::to_string),
            name.to_string(),
        );
        if self.items.len() >= MAX_RELATED * 3 || !self.seen.insert(id) {
            return;
        }
        self.items.push(RelatedObject {
            relation,
            label: label.map(str::to_string),
            kind_name: kind_name.to_string(),
            namespace: namespace.map(str::to_string),
            name: name.to_string(),
            key,
        });
    }

    /// A related object of a kind known by name (`Secret`), openable when discovered.
    fn link(
        &mut self,
        context: &RelationContext<'_>,
        label: &str,
        kind_name: &str,
        namespace: Option<&str>,
        name: &str,
    ) {
        let key = context.key_of(kind_name, namespace, name);
        self.push(
            RelationKind::Related,
            Some(label),
            kind_name,
            namespace,
            name,
            key,
        );
    }

    fn pod(&mut self, context: &RelationContext<'_>, key: &ObjectKey, label: &str) {
        let entry = context.pod(key, label);
        self.push(
            entry.relation,
            Some(label),
            "Pod",
            key.namespace.as_deref(),
            &key.name,
            entry.key,
        );
    }
}

/// Whether `child` is named `<parent>-<suffix>` with a suffix made of letters and
/// digits only (a ReplicaSet of a Deployment, a Job of a CronJob).
pub fn is_generated_child(parent: &str, child: &str) -> bool {
    child
        .strip_prefix(parent)
        .and_then(|rest| rest.strip_prefix('-'))
        .is_some_and(|suffix| {
            !suffix.is_empty() && suffix.bytes().all(|byte| byte.is_ascii_alphanumeric())
        })
}

/// Whether a loaded row of a generic table is owned by `uid`.
fn row_owned_by(context: &RelationContext<'_>, key_name: &str, owner_uid: &str) -> bool {
    !owner_uid.is_empty()
        && context.rows.iter().any(|row| {
            row.key.name == key_name && row.owners.iter().any(|owner| owner.uid == owner_uid)
        })
}

/// The Pods owned by an object of kind `owner_kind` whose name `matches`, in a
/// namespace, with the names of those owners.
fn pods_of_owners<'a>(
    context: &'a RelationContext<'_>,
    namespace: Option<&str>,
    owner_kind: &str,
    matches: impl Fn(&str, &Uid) -> bool,
) -> Vec<(&'a ObjectKey, String)> {
    context
        .state
        .pods
        .iter()
        .filter(|(key, _)| key.namespace.as_deref() == namespace)
        .filter_map(|(key, pod)| {
            let owner = pod.meta.owner_references.iter().find(|owner| {
                owner.kind.as_str() == owner_kind && matches(owner.name.as_str(), &owner.uid)
            })?;
            Some((key, owner.name.to_string()))
        })
        .collect()
}

/// A Deployment: its ReplicaSets (from the loaded ReplicaSets and the owners of the
/// Pods), then the Pods of those ReplicaSets.
fn deployment_relations(
    related: &mut Related,
    context: &RelationContext<'_>,
    namespace: Option<&str>,
    name: &str,
    uid: &str,
) {
    // ReplicaSets of the loaded rows owned by this Deployment.
    let owned_uids: BTreeSet<Uid> = context
        .rows
        .iter()
        .filter(|row| {
            row.owners
                .iter()
                .any(|owner| owner.uid == uid && !uid.is_empty())
        })
        .filter_map(|row| Uid::parse(row.uid.as_deref()?).ok())
        .collect();
    let pods = pods_of_owners(context, namespace, "ReplicaSet", |owner_name, owner_uid| {
        owned_uids.contains(owner_uid) || is_generated_child(name, owner_name)
    });
    let mut replica_sets: BTreeSet<&str> = BTreeSet::new();
    for (_, replica_set) in &pods {
        replica_sets.insert(replica_set.as_str());
    }
    for replica_set in replica_sets {
        // The generic children list a loaded ReplicaSet already.
        if !row_owned_by(context, replica_set, uid) {
            let key = context.key_of("ReplicaSet", namespace, replica_set);
            related.push(
                RelationKind::Child,
                None,
                "ReplicaSet",
                namespace,
                replica_set,
                key,
            );
        }
    }
    for (key, _) in pods.into_iter().take(MAX_RELATED) {
        related.pod(context, key, relation_keys::MANAGED_POD);
    }
}

/// A StatefulSet: its governing Service and the claims of its volume claim templates
/// (`<template>-<name>-<ordinal>`, from the first ordinal of the set).
fn stateful_set_relations(
    related: &mut Related,
    context: &RelationContext<'_>,
    namespace: Option<&str>,
    name: &str,
    object: &Value,
) {
    if let Some(service) = text_at(object, &["spec", "serviceName"]).filter(|text| !text.is_empty())
    {
        related.link(
            context,
            relation_keys::GOVERNING_SERVICE,
            "Service",
            namespace,
            service,
        );
    }
    let replicas = int_at(object, &["spec", "replicas"]).unwrap_or(1);
    let replicas = replicas.clamp(0, MAX_RELATED as i64);
    let first = int_at(object, &["spec", "ordinals", "start"]).unwrap_or(0);
    for template in claim_template_names(object) {
        for ordinal in first..first.saturating_add(replicas) {
            let claim = format!("{template}-{name}-{ordinal}");
            related.link(
                context,
                relation_keys::CLAIM_TEMPLATE,
                "PersistentVolumeClaim",
                namespace,
                &claim,
            );
        }
    }
}

/// A DaemonSet: the Nodes its Pods run on.
fn node_relations(related: &mut Related, context: &RelationContext<'_>, uid: &str) {
    let Ok(uid) = Uid::parse(uid) else {
        return;
    };
    let nodes: BTreeSet<&str> = context
        .state
        .pods
        .values()
        .filter(|pod| {
            pod.meta
                .owner_references
                .iter()
                .any(|owner| owner.uid == uid)
        })
        .filter_map(|pod| pod.node_name.as_ref().map(|node| node.as_str()))
        .collect();
    for node in nodes.into_iter().take(MAX_RELATED) {
        related.link(context, relation_keys::RUNS_ON, "Node", None, node);
    }
}

/// A CronJob: its active Jobs (`status.active`), its other Jobs (from the owners of
/// the Pods), then the Pods of those Jobs.
fn cron_job_relations(
    related: &mut Related,
    context: &RelationContext<'_>,
    namespace: Option<&str>,
    name: &str,
    uid: &str,
    object: &Value,
) {
    let active = value_at(object, &["status", "active"]).and_then(Value::as_array);
    for job in active.into_iter().flatten() {
        if let Some(job_name) = job.get("name").and_then(Value::as_str) {
            let job_namespace = job.get("namespace").and_then(Value::as_str).or(namespace);
            related.link(
                context,
                relation_keys::ACTIVE_JOB,
                "Job",
                job_namespace,
                job_name,
            );
        }
    }
    let owned_uids: BTreeSet<Uid> = context
        .rows
        .iter()
        .filter(|row| {
            row.owners
                .iter()
                .any(|owner| owner.uid == uid && !uid.is_empty())
        })
        .filter_map(|row| Uid::parse(row.uid.as_deref()?).ok())
        .collect();
    let pods = pods_of_owners(context, namespace, "Job", |owner_name, owner_uid| {
        owned_uids.contains(owner_uid) || is_generated_child(name, owner_name)
    });
    let jobs: BTreeSet<&str> = pods.iter().map(|(_, job)| job.as_str()).collect();
    for job in jobs {
        if !row_owned_by(context, job, uid) {
            let key = context.key_of("Job", namespace, job);
            related.push(RelationKind::Child, None, "Job", namespace, job, key);
        }
    }
    for (key, _) in pods.into_iter().take(MAX_RELATED) {
        related.pod(context, key, relation_keys::MANAGED_POD);
    }
}

/// The ServiceAccount, Secrets, ConfigMaps and claims a Pod template names (names
/// only: a literal `env` value is never read).
fn template_relations(
    related: &mut Related,
    context: &RelationContext<'_>,
    namespace: Option<&str>,
    spec: Option<&Value>,
) {
    let Some(spec) = spec else {
        return;
    };
    let account = spec
        .get("serviceAccountName")
        .and_then(Value::as_str)
        .unwrap_or("default");
    related.link(
        context,
        relation_keys::SERVICE_ACCOUNT,
        "ServiceAccount",
        namespace,
        account,
    );
    for (kind_name, name) in template_references(spec) {
        related.link(context, relation_keys::USES, kind_name, namespace, &name);
    }
}

/// The `(kind, name)` of the Secrets, ConfigMaps and claims a Pod spec names, in
/// order and without repeats.
pub fn template_references(spec: &Value) -> Vec<(&'static str, String)> {
    let mut found: Vec<(&'static str, String)> = Vec::new();
    let mut add = |kind: &'static str, name: Option<&str>| {
        if let Some(name) = name.filter(|name| !name.is_empty()) {
            let entry = (kind, name.to_string());
            if !found.contains(&entry) {
                found.push(entry);
            }
        }
    };
    let list = |name: &str| {
        spec.get(name)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
    };
    for volume in list("volumes") {
        add("Secret", text_at(volume, &["secret", "secretName"]));
        add("ConfigMap", text_at(volume, &["configMap", "name"]));
        add(
            "PersistentVolumeClaim",
            text_at(volume, &["persistentVolumeClaim", "claimName"]),
        );
        let sources = value_at(volume, &["projected", "sources"]).and_then(Value::as_array);
        for source in sources.into_iter().flatten() {
            add("Secret", text_at(source, &["secret", "name"]));
            add("ConfigMap", text_at(source, &["configMap", "name"]));
        }
    }
    for pull in list("imagePullSecrets") {
        add("Secret", pull.get("name").and_then(Value::as_str));
    }
    for container in list("initContainers").chain(list("containers")) {
        let env_from = container.get("envFrom").and_then(Value::as_array);
        for source in env_from.into_iter().flatten() {
            add("Secret", text_at(source, &["secretRef", "name"]));
            add("ConfigMap", text_at(source, &["configMapRef", "name"]));
        }
        let env = container.get("env").and_then(Value::as_array);
        for variable in env.into_iter().flatten() {
            add(
                "Secret",
                text_at(variable, &["valueFrom", "secretKeyRef", "name"]),
            );
            add(
                "ConfigMap",
                text_at(variable, &["valueFrom", "configMapKeyRef", "name"]),
            );
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_read_like_kubectl() {
        assert_eq!(human_duration(45), "45s");
        assert_eq!(human_duration(184), "3m4s");
        assert_eq!(human_duration(75 * 60), "75m");
        assert_eq!(human_duration(5 * 3600 + 12 * 60), "5h12m");
        assert_eq!(human_duration(30 * 3600), "30h");
        assert_eq!(human_duration(76 * 3600), "3d4h");
        assert_eq!(human_duration(12 * 86_400), "12d");
    }

    #[test]
    fn generated_children_have_one_suffix() {
        assert!(is_generated_child("api", "api-5c8d7f9b4c"));
        assert!(is_generated_child("report", "report-29384710"));
        assert!(!is_generated_child("api", "api-gateway-5c8d7f9b4c"));
        assert!(!is_generated_child("api", "apiserver-1"));
        assert!(!is_generated_child("api", "api-"));
    }

    #[test]
    fn availability_gives_a_severity() {
        assert_eq!(availability(Some(3), Some(3)), Severity::Healthy);
        assert_eq!(availability(Some(3), Some(1)), Severity::Warning);
        assert_eq!(availability(Some(3), Some(0)), Severity::Failing);
        assert_eq!(availability(Some(0), Some(0)), Severity::Unknown);
        assert_eq!(availability(None, Some(1)), Severity::Unknown);
    }
}
