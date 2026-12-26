//! The "Configuration" group of the generic browser: ConfigMaps, Secrets (metadata only: never a value), HorizontalPodAutoscalers,
//! PodDisruptionBudgets, ResourceQuotas, LimitRanges, PriorityClasses, then RuntimeClasses,
//! Leases and the admission webhook configurations (mutating, validating), as in Lens.
//!
//! RuntimeClasses, Leases and the webhook configurations have the default hooks: the
//! columns of the server (handler, holder, webhook count), no severity, no summary line
//! of their own.
//!
//! - Severity (from the `Table` cells): a Secret without any key is a warning; an HPA
//!   whose metric is `<unknown>`, or that sits at its maximum while a metric is above
//!   its target, is a warning; a PDB that allows no disruption is a warning (it blocks
//!   node drains); a ResourceQuota used at 90 % or more is a warning, above 100 % it is
//!   failing. ConfigMaps, LimitRanges and PriorityClasses are healthy.
//! - "Résumé": the key names of a ConfigMap (never its values); the scale target,
//!   replica bounds and metrics (current against target) of an HPA; the budget and
//!   status of a PDB; used against hard per resource of a ResourceQuota; the limits of a
//!   LimitRange; the value and policy of a PriorityClass. A Secret is metadata only:
//!   this hook is not called for it.
//! - "Relations": the Pods that use a ConfigMap or a Secret (env, envFrom, volumes,
//!   `imagePullSecrets`), the ExternalSecret that writes a Secret, the workload an HPA
//!   scales, the Pods a PDB selects.
//!
//! Every value is a Kubernetes word, a name or a number: the labels are catalog keys
//! (`kinds.field.…`, `kinds.relation.…`), and the text is in the catalog.

use kd_api::resources::{KindCategory, RelatedObject, RelationKind, ResourceKind, SummaryField};
use kd_api::rows::Severity;
use kd_api::view::ListView;
use kd_api::{Kind, ObjectKey};
use serde_json::{Map, Value};

use super::{KindEnricher, KindRef, RelationContext, RowCells, field, text_at, value_at};
use crate::model::Pod;
use crate::model::pod::RefKind;

/// The kinds of the group, in sidebar order.
const KINDS: &[KindRef] = &[
    KindRef::namespaced("", "v1", "configmaps", "ConfigMap"),
    KindRef::namespaced("", "v1", "secrets", "Secret"),
    KindRef::namespaced(
        "autoscaling",
        "v2",
        "horizontalpodautoscalers",
        "HorizontalPodAutoscaler",
    ),
    KindRef::namespaced(
        "policy",
        "v1",
        "poddisruptionbudgets",
        "PodDisruptionBudget",
    ),
    KindRef::namespaced("", "v1", "resourcequotas", "ResourceQuota"),
    KindRef::namespaced("", "v1", "limitranges", "LimitRange"),
    KindRef::cluster(
        "scheduling.k8s.io",
        "v1",
        "priorityclasses",
        "PriorityClass",
    ),
    KindRef::cluster("node.k8s.io", "v1", "runtimeclasses", "RuntimeClass"),
    KindRef::namespaced("coordination.k8s.io", "v1", "leases", "Lease"),
    KindRef::cluster(
        ADMISSION_GROUP,
        "v1",
        "mutatingwebhookconfigurations",
        "MutatingWebhookConfiguration",
    ),
    KindRef::cluster(
        ADMISSION_GROUP,
        "v1",
        "validatingwebhookconfigurations",
        "ValidatingWebhookConfiguration",
    ),
];

/// The API group of the admission webhook configurations.
const ADMISSION_GROUP: &str = "admissionregistration.k8s.io";

/// "Clés" of a ConfigMap: the names of `data`, sorted.
pub const FIELD_CM_KEYS: &str = "kinds.field.cm_keys";
/// "Clés binaires" of a ConfigMap: the names of `binaryData`.
pub const FIELD_CM_BINARY_KEYS: &str = "kinds.field.cm_binary_keys";
/// "Nombre de clés" of a ConfigMap.
pub const FIELD_CM_KEY_COUNT: &str = "kinds.field.cm_key_count";
/// "Immuable" (`immutable: true`).
pub const FIELD_IMMUTABLE: &str = "kinds.field.cfg_immutable";
/// "Cible" of an HPA: `Deployment/web`.
pub const FIELD_HPA_TARGET: &str = "kinds.field.hpa_target";
/// "Réplicas min." of an HPA.
pub const FIELD_HPA_MIN: &str = "kinds.field.hpa_min_replicas";
/// "Réplicas max." of an HPA.
pub const FIELD_HPA_MAX: &str = "kinds.field.hpa_max_replicas";
/// "Réplicas actuels" of an HPA.
pub const FIELD_HPA_CURRENT: &str = "kinds.field.hpa_current_replicas";
/// "Réplicas voulus" of an HPA.
pub const FIELD_HPA_DESIRED: &str = "kinds.field.hpa_desired_replicas";
/// "Métrique" of an HPA, one line per metric: `cpu: 42%/80%` (current/target).
pub const FIELD_HPA_METRIC: &str = "kinds.field.hpa_metric";
/// "Dernière mise à l'échelle" of an HPA (`status.lastScaleTime`).
pub const FIELD_HPA_LAST_SCALE: &str = "kinds.field.hpa_last_scale";
/// "Disponibles min." of a PDB.
pub const FIELD_PDB_MIN_AVAILABLE: &str = "kinds.field.pdb_min_available";
/// "Indisponibles max." of a PDB.
pub const FIELD_PDB_MAX_UNAVAILABLE: &str = "kinds.field.pdb_max_unavailable";
/// "Interruptions permises" of a PDB.
pub const FIELD_PDB_ALLOWED: &str = "kinds.field.pdb_allowed_disruptions";
/// "Pods sains" of a PDB: `current/desired`.
pub const FIELD_PDB_HEALTHY: &str = "kinds.field.pdb_healthy";
/// "Pods attendus" of a PDB.
pub const FIELD_PDB_EXPECTED: &str = "kinds.field.pdb_expected_pods";
/// "Sélecteur" of a PDB: `app=web, tier in (a,b)`.
pub const FIELD_PDB_SELECTOR: &str = "kinds.field.pdb_selector";
/// "Éviction des Pods non sains" of a PDB.
pub const FIELD_PDB_EVICTION: &str = "kinds.field.pdb_unhealthy_eviction";
/// "Quota", one line per resource: `requests.cpu: 4/20 (20%)` (used/hard).
pub const FIELD_QUOTA: &str = "kinds.field.quota_usage";
/// "Portées" of a ResourceQuota (`spec.scopes`).
pub const FIELD_QUOTA_SCOPES: &str = "kinds.field.quota_scopes";
/// "Sélecteur de portée" of a ResourceQuota.
pub const FIELD_QUOTA_SCOPE_SELECTOR: &str = "kinds.field.quota_scope_selector";
/// "Par défaut" of a LimitRange: `Container cpu: 500m`.
pub const FIELD_LIMIT_DEFAULT: &str = "kinds.field.limit_default";
/// "Requête par défaut" of a LimitRange.
pub const FIELD_LIMIT_DEFAULT_REQUEST: &str = "kinds.field.limit_default_request";
/// "Minimum" of a LimitRange.
pub const FIELD_LIMIT_MIN: &str = "kinds.field.limit_min";
/// "Maximum" of a LimitRange.
pub const FIELD_LIMIT_MAX: &str = "kinds.field.limit_max";
/// "Ratio limite/requête max." of a LimitRange.
pub const FIELD_LIMIT_RATIO: &str = "kinds.field.limit_ratio";
/// "Valeur" of a PriorityClass.
pub const FIELD_PC_VALUE: &str = "kinds.field.pc_value";
/// "Par défaut du cluster" of a PriorityClass (`globalDefault`).
pub const FIELD_PC_GLOBAL_DEFAULT: &str = "kinds.field.pc_global_default";
/// "Préemption" of a PriorityClass.
pub const FIELD_PC_PREEMPTION: &str = "kinds.field.pc_preemption";
/// "Description" of a PriorityClass.
pub const FIELD_PC_DESCRIPTION: &str = "kinds.field.pc_description";

/// "Utilisé par" (a Pod that uses a ConfigMap or a Secret).
pub const RELATION_USED_BY: &str = "kinds.relation.config_used_by";
/// "Écrit par" (the ExternalSecret that writes a Secret).
pub const RELATION_WRITTEN_BY: &str = "kinds.relation.config_written_by";
/// "Met à l'échelle" (the workload of an HPA).
pub const RELATION_SCALES: &str = "kinds.relation.hpa_scales";
/// "Protège" (a Pod selected by a PDB).
pub const RELATION_PROTECTS: &str = "kinds.relation.pdb_protects";

/// Most Pods listed in the relations ("Related").
const MAX_PODS: usize = 50;

/// Most key names written on one summary line.
const MAX_KEYS: usize = 50;

/// A quota used at this ratio or more is a warning.
const QUOTA_WARNING_RATIO: f64 = 0.9;

/// The hooks of the "Configuration" group.
#[derive(Debug, Clone, Copy, Default)]
pub struct ConfigKinds;

impl KindEnricher for ConfigKinds {
    fn views(&self, kind: &ResourceKind) -> &'static [ListView] {
        match kind.plural.as_str() {
            "secrets" | "horizontalpodautoscalers" | "poddisruptionbudgets" => super::WARNING,
            "resourcequotas" => super::FAILING_WARNING,
            _ => &[],
        }
    }

    fn category(&self) -> KindCategory {
        KindCategory::Config
    }

    fn kinds(&self) -> &'static [KindRef] {
        KINDS
    }

    fn severity(&self, kind: &ResourceKind, row: RowCells<'_>) -> Severity {
        match kind.plural.as_str() {
            "configmaps" | "limitranges" | "priorityclasses" => Severity::Healthy,
            "secrets" => match row.integer("Data") {
                Some(0) => Severity::Warning,
                Some(_) => Severity::Healthy,
                None => Severity::Unknown,
            },
            "horizontalpodautoscalers" => hpa_severity(
                row.text("Targets"),
                row.integer("Replicas"),
                row.integer("MaxPods"),
            ),
            "poddisruptionbudgets" => match row.integer("Allowed Disruptions") {
                Some(0) => Severity::Warning,
                Some(_) => Severity::Healthy,
                None => Severity::Unknown,
            },
            "resourcequotas" => quota_severity(&[row.text("Request"), row.text("Limit")]),
            _ => Severity::Unknown,
        }
    }

    fn summary_fields(&self, kind: &ResourceKind, object: &Value) -> Vec<SummaryField> {
        match kind.plural.as_str() {
            "configmaps" => config_map_fields(object),
            "horizontalpodautoscalers" => hpa_fields(object),
            "poddisruptionbudgets" => pdb_fields(object),
            "resourcequotas" => quota_fields(object),
            "limitranges" => limit_range_fields(object),
            "priorityclasses" => priority_class_fields(object),
            // A Secret is metadata only: nothing else is read.
            _ => Vec::new(),
        }
    }

    fn relations(
        &self,
        kind: &ResourceKind,
        object: &Value,
        context: &RelationContext<'_>,
    ) -> Vec<RelatedObject> {
        let namespace = text_at(object, &["metadata", "namespace"]).unwrap_or_default();
        let name = text_at(object, &["metadata", "name"]).unwrap_or_default();
        match kind.plural.as_str() {
            "configmaps" => pods_using(context, namespace, RefKind::ConfigMap, name),
            "secrets" => {
                let mut relations = external_secret_of(object, context, namespace, name);
                relations.extend(pods_using(context, namespace, RefKind::Secret, name));
                relations
            }
            "horizontalpodautoscalers" => scale_target(object, context, namespace),
            "poddisruptionbudgets" => selected_pods(object, context, namespace),
            _ => Vec::new(),
        }
    }
}

// ---------- Severity ----------

/// The severity of an HPA row: `Targets` (`cpu: 42%/80%, memory: <unknown>/70%`),
/// `Replicas` and `MaxPods`.
pub fn hpa_severity(targets: Option<&str>, replicas: Option<i64>, max: Option<i64>) -> Severity {
    let Some(targets) = targets else {
        return Severity::Unknown;
    };
    let metrics = parse_targets(targets);
    if metrics.iter().any(|metric| metric.current.is_none()) {
        return Severity::Warning;
    }
    let above = metrics
        .iter()
        .any(|metric| matches!((metric.current, metric.target), (Some(current), Some(target)) if current > target));
    match (replicas, max) {
        (Some(replicas), Some(max)) if max > 0 && replicas >= max && above => Severity::Warning,
        _ => Severity::Healthy,
    }
}

/// One metric of the `Targets` cell of an HPA, as numbers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TargetMetric {
    /// The current value, `None` for `<unknown>`.
    pub current: Option<f64>,
    /// The target, `None` when it cannot be read.
    pub target: Option<f64>,
}

/// The metrics of a `Targets` cell (`cpu: 42%/80%, 512Mi/1Gi (avg)`); `<none>` and
/// `+ 2 more...` give nothing.
pub fn parse_targets(cell: &str) -> Vec<TargetMetric> {
    cell.split(", ")
        .filter_map(|entry| {
            // `cpu: 42%/80%` (Kubernetes 1.30 and later) or `42%/80%`.
            let entry = entry.split_once(": ").map_or(entry, |(_, rest)| rest);
            // `... + 1 more...` ends the last entry.
            let entry = entry.split(" + ").next().unwrap_or(entry).trim();
            let (current, target) = entry.rsplit_once('/')?;
            let number = |text: &str| {
                let text = text.trim().trim_end_matches(" (avg)").trim_end_matches('%');
                parse_quantity(text)
            };
            let target = number(target);
            let current = current.trim();
            if current == "<unknown>" {
                return Some(TargetMetric {
                    current: None,
                    target,
                });
            }
            Some(TargetMetric {
                current: Some(number(current)?),
                target,
            })
        })
        .collect()
}

/// The severity of a ResourceQuota from its `Request` and `Limit` cells
/// (`pods: 12/50, requests.cpu: 4/20`): the highest ratio decides.
pub fn quota_severity(cells: &[Option<&str>]) -> Severity {
    let ratios: Vec<f64> = cells
        .iter()
        .flatten()
        .flat_map(|cell| parse_quota_cell(cell))
        .filter_map(|(_, used, hard)| usage_ratio(&used, &hard))
        .collect();
    if ratios.is_empty() {
        return if cells.iter().any(Option::is_some) {
            Severity::Healthy
        } else {
            Severity::Unknown
        };
    }
    let highest = ratios.into_iter().fold(0.0_f64, f64::max);
    if highest > 1.0 {
        Severity::Failing
    } else if highest >= QUOTA_WARNING_RATIO {
        Severity::Warning
    } else {
        Severity::Healthy
    }
}

/// The entries of a quota cell: resource, used, hard.
pub fn parse_quota_cell(cell: &str) -> Vec<(String, String, String)> {
    cell.split(", ")
        .filter_map(|entry| {
            let (resource, usage) = entry.split_once(": ")?;
            let (used, hard) = usage.split_once('/')?;
            Some((
                resource.trim().to_string(),
                used.trim().to_string(),
                hard.trim().to_string(),
            ))
        })
        .collect()
}

/// `used / hard` as a number; a hard limit of 0 with nothing used is 0, with
/// something used is above 1.
pub fn usage_ratio(used: &str, hard: &str) -> Option<f64> {
    let used = parse_quantity(used)?;
    let hard = parse_quantity(hard)?;
    if hard <= 0.0 {
        return Some(if used > 0.0 { f64::INFINITY } else { 0.0 });
    }
    Some(used / hard)
}

/// A Kubernetes quantity as a number: `500m` is 0.5, `2Gi` is 2·2³⁰, `1k` is 1000,
/// `1e3` is 1000. `None` when it is not one.
pub fn parse_quantity(text: &str) -> Option<f64> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    const SUFFIXES: [(&str, f64); 15] = [
        ("Ki", 1024.0),
        ("Mi", 1_048_576.0),
        ("Gi", 1_073_741_824.0),
        ("Ti", 1_099_511_627_776.0),
        ("Pi", 1_125_899_906_842_624.0),
        ("Ei", 1_152_921_504_606_846_976.0),
        ("n", 1e-9),
        ("u", 1e-6),
        ("m", 1e-3),
        ("k", 1e3),
        ("M", 1e6),
        ("G", 1e9),
        ("T", 1e12),
        ("P", 1e15),
        ("E", 1e18),
    ];
    for (suffix, factor) in SUFFIXES {
        if let Some(number) = text.strip_suffix(suffix) {
            // `1E` is an exponent without digits, not exa: refuse it like the API.
            return number.parse::<f64>().ok().map(|value| value * factor);
        }
    }
    text.parse::<f64>().ok().filter(|value| value.is_finite())
}

// ---------- Résumé ----------

/// A JSON scalar as text: a string as is, a number or a boolean written out.
fn scalar(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

/// A field from the scalar at a path, when there is one.
fn scalar_field(object: &Value, path: &[&str], label: &str) -> Option<SummaryField> {
    value_at(object, path)
        .and_then(scalar)
        .map(|value| field(label, value))
}

/// The keys of a JSON object, sorted.
fn key_names(object: &Value, path: &[&str]) -> Vec<String> {
    let mut keys: Vec<String> = value_at(object, path)
        .and_then(Value::as_object)
        .map(|map| map.keys().cloned().collect())
        .unwrap_or_default();
    keys.sort();
    keys
}

/// Names joined by `, `, at most [`MAX_KEYS`] of them (then `…`).
fn joined(names: &[String]) -> String {
    let mut text = names
        .iter()
        .take(MAX_KEYS)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    if names.len() > MAX_KEYS {
        text.push_str(", …");
    }
    text
}

/// The key names of a ConfigMap (never its values).
fn config_map_fields(object: &Value) -> Vec<SummaryField> {
    let data = key_names(object, &["data"]);
    let binary = key_names(object, &["binaryData"]);
    let mut fields = vec![field(
        FIELD_CM_KEY_COUNT,
        (data.len() + binary.len()).to_string(),
    )];
    if !data.is_empty() {
        fields.push(field(FIELD_CM_KEYS, joined(&data)));
    }
    if !binary.is_empty() {
        fields.push(field(FIELD_CM_BINARY_KEYS, joined(&binary)));
    }
    if value_at(object, &["immutable"]).and_then(Value::as_bool) == Some(true) {
        fields.push(field(FIELD_IMMUTABLE, "true"));
    }
    fields
}

/// Scale target, replica bounds and counts, then one line per metric.
fn hpa_fields(object: &Value) -> Vec<SummaryField> {
    let mut fields = Vec::new();
    if let (Some(kind), Some(name)) = (
        text_at(object, &["spec", "scaleTargetRef", "kind"]),
        text_at(object, &["spec", "scaleTargetRef", "name"]),
    ) {
        fields.push(field(FIELD_HPA_TARGET, format!("{kind}/{name}")));
    }
    // `minReplicas` defaults to 1.
    let min = value_at(object, &["spec", "minReplicas"])
        .and_then(scalar)
        .unwrap_or_else(|| "1".to_string());
    fields.push(field(FIELD_HPA_MIN, min));
    fields.extend(scalar_field(
        object,
        &["spec", "maxReplicas"],
        FIELD_HPA_MAX,
    ));
    fields.extend(scalar_field(
        object,
        &["status", "currentReplicas"],
        FIELD_HPA_CURRENT,
    ));
    fields.extend(scalar_field(
        object,
        &["status", "desiredReplicas"],
        FIELD_HPA_DESIRED,
    ));
    let current = value_at(object, &["status", "currentMetrics"])
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    for metric in value_at(object, &["spec", "metrics"])
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        if let Some(line) = metric_line(metric, current) {
            fields.push(field(FIELD_HPA_METRIC, line));
        }
    }
    fields.extend(scalar_field(
        object,
        &["status", "lastScaleTime"],
        FIELD_HPA_LAST_SCALE,
    ));
    fields
}

/// The source of an `autoscaling/v2` metric (`resource`, `pods`, ...) and its name.
fn metric_source(metric: &Value) -> Option<(&str, &Value, String)> {
    let metric_type = metric.get("type")?.as_str()?;
    let (field_name, name) = match metric_type {
        "Resource" => (
            "resource",
            text_at(metric, &["resource", "name"])?.to_string(),
        ),
        "ContainerResource" => {
            let container = text_at(metric, &["containerResource", "container"])?;
            let name = text_at(metric, &["containerResource", "name"])?;
            ("containerResource", format!("{container}/{name}"))
        }
        "Pods" => (
            "pods",
            text_at(metric, &["pods", "metric", "name"])?.to_string(),
        ),
        "Object" => (
            "object",
            text_at(metric, &["object", "metric", "name"])?.to_string(),
        ),
        "External" => (
            "external",
            text_at(metric, &["external", "metric", "name"])?.to_string(),
        ),
        _ => return None,
    };
    Some((metric_type, metric.get(field_name)?, name))
}

/// `cpu: 42%/80%`: the current value of the same metric in `status.currentMetrics`
/// (`<unknown>` when absent) against the target of the spec.
fn metric_line(metric: &Value, current: &[Value]) -> Option<String> {
    let (metric_type, source, name) = metric_source(metric)?;
    let target = source.get("target")?;
    let utilization = target.get("type").and_then(Value::as_str) == Some("Utilization");
    let target_text = if utilization {
        format!("{}%", scalar(target.get("averageUtilization")?)?)
    } else {
        target
            .get("averageValue")
            .or_else(|| target.get("value"))
            .and_then(scalar)?
    };
    let current_text = current
        .iter()
        .filter_map(metric_source)
        .find(|(kind, _, other)| *kind == metric_type && *other == name)
        .and_then(|(_, source, _)| {
            let current = source.get("current")?;
            if utilization {
                Some(format!("{}%", scalar(current.get("averageUtilization")?)?))
            } else {
                current
                    .get("averageValue")
                    .or_else(|| current.get("value"))
                    .and_then(scalar)
            }
        })
        .unwrap_or_else(|| "<unknown>".to_string());
    Some(format!("{name}: {current_text}/{target_text}"))
}

/// The budget, the status counts, the selector and the eviction policy.
fn pdb_fields(object: &Value) -> Vec<SummaryField> {
    let mut fields = Vec::new();
    fields.extend(scalar_field(
        object,
        &["spec", "minAvailable"],
        FIELD_PDB_MIN_AVAILABLE,
    ));
    fields.extend(scalar_field(
        object,
        &["spec", "maxUnavailable"],
        FIELD_PDB_MAX_UNAVAILABLE,
    ));
    fields.extend(scalar_field(
        object,
        &["status", "disruptionsAllowed"],
        FIELD_PDB_ALLOWED,
    ));
    if let (Some(current), Some(desired)) = (
        value_at(object, &["status", "currentHealthy"]).and_then(scalar),
        value_at(object, &["status", "desiredHealthy"]).and_then(scalar),
    ) {
        fields.push(field(FIELD_PDB_HEALTHY, format!("{current}/{desired}")));
    }
    fields.extend(scalar_field(
        object,
        &["status", "expectedPods"],
        FIELD_PDB_EXPECTED,
    ));
    if let Some(selector) = value_at(object, &["spec", "selector"]) {
        fields.push(field(FIELD_PDB_SELECTOR, selector_text(selector)));
    }
    fields.extend(scalar_field(
        object,
        &["spec", "unhealthyPodEvictionPolicy"],
        FIELD_PDB_EVICTION,
    ));
    fields
}

/// A label selector as `kubectl` writes it: `app=web, tier in (a,b), !canary`; an
/// empty selector is `<all>`.
pub fn selector_text(selector: &Value) -> String {
    let mut parts: Vec<String> = selector
        .get("matchLabels")
        .and_then(Value::as_object)
        .map(|labels| {
            labels
                .iter()
                .filter_map(|(key, value)| Some(format!("{key}={}", value.as_str()?)))
                .collect()
        })
        .unwrap_or_default();
    for expression in selector
        .get("matchExpressions")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        let Some(key) = expression.get("key").and_then(Value::as_str) else {
            continue;
        };
        let values = string_list(expression.get("values")).join(",");
        match expression.get("operator").and_then(Value::as_str) {
            Some("In") => parts.push(format!("{key} in ({values})")),
            Some("NotIn") => parts.push(format!("{key} notin ({values})")),
            Some("Exists") => parts.push(key.to_string()),
            Some("DoesNotExist") => parts.push(format!("!{key}")),
            _ => {}
        }
    }
    if parts.is_empty() {
        "<all>".to_string()
    } else {
        parts.join(", ")
    }
}

fn string_list(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|values| {
            values
                .iter()
                .filter_map(|value| value.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// One line per resource of `status.hard` (used/hard and the percentage), then the
/// scopes.
fn quota_fields(object: &Value) -> Vec<SummaryField> {
    let mut fields = Vec::new();
    let empty = Map::new();
    let hard = value_at(object, &["status", "hard"])
        .or_else(|| value_at(object, &["spec", "hard"]))
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let used = value_at(object, &["status", "used"])
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let mut resources: Vec<&String> = hard.keys().collect();
    resources.sort();
    for resource in resources {
        let Some(hard_text) = hard.get(resource).and_then(scalar) else {
            continue;
        };
        let used_text = used
            .get(resource)
            .and_then(scalar)
            .unwrap_or_else(|| "0".to_string());
        let mut line = format!("{resource}: {used_text}/{hard_text}");
        if let Some(ratio) = usage_ratio(&used_text, &hard_text).filter(|ratio| ratio.is_finite()) {
            line.push_str(&format!(" ({}%)", (ratio * 100.0).round() as i64));
        }
        fields.push(field(FIELD_QUOTA, line));
    }
    let scopes = string_list(value_at(object, &["spec", "scopes"]));
    if !scopes.is_empty() {
        fields.push(field(FIELD_QUOTA_SCOPES, scopes.join(", ")));
    }
    for expression in value_at(object, &["spec", "scopeSelector", "matchExpressions"])
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        let scope = expression
            .get("scopeName")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let operator = expression
            .get("operator")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let values = string_list(expression.get("values")).join(",");
        let text = if values.is_empty() {
            format!("{scope} {operator}")
        } else {
            format!("{scope} {operator} ({values})")
        };
        fields.push(field(FIELD_QUOTA_SCOPE_SELECTOR, text));
    }
    fields
}

/// One line per entry type and resource of each limit map: `Container cpu: 500m`.
fn limit_range_fields(object: &Value) -> Vec<SummaryField> {
    const MAPS: [(&str, &str); 5] = [
        ("default", FIELD_LIMIT_DEFAULT),
        ("defaultRequest", FIELD_LIMIT_DEFAULT_REQUEST),
        ("min", FIELD_LIMIT_MIN),
        ("max", FIELD_LIMIT_MAX),
        ("maxLimitRequestRatio", FIELD_LIMIT_RATIO),
    ];
    let mut fields = Vec::new();
    for limit in value_at(object, &["spec", "limits"])
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        let limit_type = limit
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("Container");
        for (map_name, label) in MAPS {
            let Some(map) = limit.get(map_name).and_then(Value::as_object) else {
                continue;
            };
            let mut resources: Vec<(&String, &Value)> = map.iter().collect();
            resources.sort_by(|left, right| left.0.cmp(right.0));
            for (resource, value) in resources {
                if let Some(value) = scalar(value) {
                    fields.push(field(label, format!("{limit_type} {resource}: {value}")));
                }
            }
        }
    }
    fields
}

/// Value, global default, preemption policy and description.
fn priority_class_fields(object: &Value) -> Vec<SummaryField> {
    let mut fields = Vec::new();
    fields.extend(scalar_field(object, &["value"], FIELD_PC_VALUE));
    let global = value_at(object, &["globalDefault"])
        .and_then(Value::as_bool)
        .unwrap_or(false);
    fields.push(field(FIELD_PC_GLOBAL_DEFAULT, global.to_string()));
    // `preemptionPolicy` defaults to `PreemptLowerPriority`.
    let preemption = text_at(object, &["preemptionPolicy"]).unwrap_or("PreemptLowerPriority");
    fields.push(field(FIELD_PC_PREEMPTION, preemption));
    fields.extend(scalar_field(object, &["description"], FIELD_PC_DESCRIPTION));
    fields
}

// ---------- Relations ----------

/// Whether a Pod references a Secret or a ConfigMap of its namespace (env, envFrom,
/// volumes and projected volumes, and `imagePullSecrets` for a Secret).
pub fn pod_uses(pod: &Pod, kind: RefKind, name: &str) -> bool {
    let in_containers = pod.all_containers().any(|container| {
        container
            .env_key_refs
            .iter()
            .any(|reference| reference.kind == kind && reference.name.as_str() == name)
            || container
                .env_from
                .iter()
                .any(|reference| reference.kind == kind && reference.name.as_str() == name)
    });
    in_containers
        || pod
            .volumes
            .iter()
            .any(|volume| volume.kind == kind && volume.name.as_str() == name)
        || (kind == RefKind::Secret
            && pod
                .image_pull_secrets
                .iter()
                .any(|secret| secret.as_str() == name))
}

/// The Pods of the namespace that use a Secret or a ConfigMap, at most [`MAX_PODS`].
fn pods_using(
    context: &RelationContext<'_>,
    namespace: &str,
    kind: RefKind,
    name: &str,
) -> Vec<RelatedObject> {
    if name.is_empty() {
        return Vec::new();
    }
    let start = ObjectKey::namespaced(Kind::Pod, namespace, "");
    context
        .state
        .pods
        .range(start..)
        .take_while(|(key, _)| key.kind == Kind::Pod && key.namespace.as_deref() == Some(namespace))
        .filter(|(_, pod)| pod_uses(pod, kind, name))
        .take(MAX_PODS)
        .map(|(key, _)| context.pod(key, RELATION_USED_BY))
        .collect()
}

/// The ExternalSecrets of the namespace that write this Secret, unless the Secret
/// already names one as its owner (the owner chain lists it).
fn external_secret_of(
    object: &Value,
    context: &RelationContext<'_>,
    namespace: &str,
    name: &str,
) -> Vec<RelatedObject> {
    let owned_by_external_secret = value_at(object, &["metadata", "ownerReferences"])
        .and_then(Value::as_array)
        .is_some_and(|owners| {
            owners
                .iter()
                .any(|owner| owner.get("kind").and_then(Value::as_str) == Some("ExternalSecret"))
        });
    if owned_by_external_secret {
        return Vec::new();
    }
    context
        .state
        .external_secrets
        .iter()
        .filter(|(key, external_secret)| {
            key.namespace.as_deref() == Some(namespace)
                && external_secret.target_secret_name().as_str() == name
        })
        .map(|(key, _)| RelatedObject {
            relation: RelationKind::Related,
            label: Some(RELATION_WRITTEN_BY.to_string()),
            kind_name: "ExternalSecret".to_string(),
            namespace: key.namespace.clone(),
            name: key.name.clone(),
            key: Some(key.clone()),
        })
        .collect()
}

/// The workload of `spec.scaleTargetRef`.
fn scale_target(
    object: &Value,
    context: &RelationContext<'_>,
    namespace: &str,
) -> Vec<RelatedObject> {
    let (Some(kind_name), Some(name)) = (
        text_at(object, &["spec", "scaleTargetRef", "kind"]),
        text_at(object, &["spec", "scaleTargetRef", "name"]),
    ) else {
        return Vec::new();
    };
    vec![RelatedObject {
        relation: RelationKind::Related,
        label: Some(RELATION_SCALES.to_string()),
        kind_name: kind_name.to_string(),
        namespace: Some(namespace.to_string()),
        name: name.to_string(),
        key: context.key_in(
            text_at(object, &["spec", "scaleTargetRef", "apiVersion"]),
            kind_name,
            Some(namespace),
            name,
        ),
    }]
}

/// The Pods of the namespace that `spec.selector` matches (a missing selector selects
/// none; an empty one selects all), at most [`MAX_PODS`].
fn selected_pods(
    object: &Value,
    context: &RelationContext<'_>,
    namespace: &str,
) -> Vec<RelatedObject> {
    let Some(selector) = value_at(object, &["spec", "selector"]) else {
        return Vec::new();
    };
    let start = ObjectKey::namespaced(Kind::Pod, namespace, "");
    context
        .state
        .pods
        .range(start..)
        .take_while(|(key, _)| key.kind == Kind::Pod && key.namespace.as_deref() == Some(namespace))
        .filter(|(_, pod)| {
            selector_matches(selector, |label| {
                pod.meta.labels.get(label).map(|value| value.as_str())
            })
        })
        .take(MAX_PODS)
        .map(|(key, _)| context.pod(key, RELATION_PROTECTS))
        .collect()
}

/// Whether a label selector (`matchLabels`, `matchExpressions`) matches the labels
/// that `label` reads. An unknown operator matches nothing.
pub fn selector_matches<'a>(selector: &Value, label: impl Fn(&str) -> Option<&'a str>) -> bool {
    let labels_match = selector
        .get("matchLabels")
        .and_then(Value::as_object)
        .is_none_or(|wanted| {
            wanted
                .iter()
                .all(|(key, value)| label(key).is_some_and(|actual| Some(actual) == value.as_str()))
        });
    if !labels_match {
        return false;
    }
    selector
        .get("matchExpressions")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .all(|expression| {
            let Some(key) = expression.get("key").and_then(Value::as_str) else {
                return false;
            };
            let values = string_list(expression.get("values"));
            let actual = label(key);
            match expression.get("operator").and_then(Value::as_str) {
                Some("In") => actual.is_some_and(|actual| values.iter().any(|v| v == actual)),
                Some("NotIn") => actual.is_none_or(|actual| values.iter().all(|v| v != actual)),
                Some("Exists") => actual.is_some(),
                Some("DoesNotExist") => actual.is_none(),
                _ => false,
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantities_read_like_the_api() {
        assert_eq!(parse_quantity("500m"), Some(0.5));
        assert_eq!(parse_quantity("2Gi"), Some(2.0 * 1_073_741_824.0));
        assert_eq!(parse_quantity("1k"), Some(1000.0));
        assert_eq!(parse_quantity("12"), Some(12.0));
        assert_eq!(parse_quantity("1e3"), Some(1000.0));
        assert_eq!(parse_quantity("<unknown>"), None);
        assert_eq!(parse_quantity(""), None);
    }

    #[test]
    fn hpa_targets_give_their_severity() {
        assert_eq!(
            parse_targets("cpu: 42%/80%, memory: <unknown>/70%"),
            vec![
                TargetMetric {
                    current: Some(42.0),
                    target: Some(80.0)
                },
                TargetMetric {
                    current: None,
                    target: Some(70.0)
                },
            ]
        );
        assert!(parse_targets("<none>").is_empty());
        assert_eq!(
            hpa_severity(Some("cpu: 42%/80%"), Some(3), Some(10)),
            Severity::Healthy
        );
        assert_eq!(
            hpa_severity(Some("<unknown>/80%"), Some(1), Some(10)),
            Severity::Warning
        );
        assert_eq!(
            hpa_severity(Some("cpu: 95%/80%"), Some(10), Some(10)),
            Severity::Warning
        );
        assert_eq!(
            hpa_severity(Some("1500m/1 (avg)"), Some(4), Some(10)),
            Severity::Healthy
        );
        assert_eq!(hpa_severity(None, None, None), Severity::Unknown);
    }

    #[test]
    fn quotas_warn_near_their_limit() {
        assert_eq!(
            quota_severity(&[Some("pods: 12/50, requests.cpu: 4/20"), None]),
            Severity::Healthy
        );
        assert_eq!(
            quota_severity(&[Some("requests.memory: 9500Mi/10Gi"), Some("")]),
            Severity::Warning
        );
        assert_eq!(
            quota_severity(&[Some("pods: 0/0, services.loadbalancers: 1/0")]),
            Severity::Failing
        );
        assert_eq!(quota_severity(&[None, None]), Severity::Unknown);
    }

    #[test]
    fn selectors_match_labels_and_expressions() {
        let selector = serde_json::json!({
            "matchLabels": {"app": "web"},
            "matchExpressions": [
                {"key": "tier", "operator": "In", "values": ["front", "edge"]},
                {"key": "canary", "operator": "DoesNotExist"}
            ]
        });
        let labels = |pairs: &'static [(&'static str, &'static str)]| {
            move |key: &str| {
                pairs
                    .iter()
                    .find(|(candidate, _)| *candidate == key)
                    .map(|(_, value)| *value)
            }
        };
        assert!(selector_matches(
            &selector,
            labels(&[("app", "web"), ("tier", "front")])
        ));
        assert!(!selector_matches(
            &selector,
            labels(&[("app", "web"), ("tier", "front"), ("canary", "1")])
        ));
        assert!(!selector_matches(
            &selector,
            labels(&[("app", "api"), ("tier", "front")])
        ));
        assert!(selector_matches(&serde_json::json!({}), labels(&[])));
        assert_eq!(
            selector_text(&selector),
            "app=web, tier in (front,edge), !canary"
        );
    }
}
