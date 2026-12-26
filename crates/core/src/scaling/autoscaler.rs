//! A HorizontalPodAutoscaler as its controller leaves it: its bounds, its metrics now and
//! against their target, its pace, and what its conditions say.

use kd_api::deletion::Said;
use kd_api::scaling::{
    Amount, AutoscalerHop, DEFAULT_TOLERANCE_PERMILLE, MAX_METRICS, MetricHop, MetricSource, Pace,
    PacePolicy, autoscalers,
};
use kd_api::text::display_safe;
use kd_api::{Kind, ObjectKey};
use serde_json::Value;

use super::clean::{Hidden, time_of};
use super::keda::KedaFacts;
use super::read::{conditions, number, status_of};
use super::says::{MissingRequest, missing_request};
use crate::model::quantity::Share;
use crate::reach::{count, text};

/// The stabilization window of a scale-down that sets none.
const DEFAULT_DOWN_WINDOW: u32 = 300;

/// The autoscaler, and what its controller says of it.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct AutoscalerFacts {
    pub(super) hop: AutoscalerHop,
    pub(super) conditions: Vec<Condition>,
    /// The kind and the name of the workload it names.
    pub(super) target: Reference,
}

/// A condition of the autoscaler.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Condition {
    /// `None`: `Unknown`.
    pub(super) status: Option<bool>,
    /// Its type, its reason and its message, cleaned.
    pub(super) said: Said,
    /// The request its message says is missing.
    pub(super) missing: Option<MissingRequest>,
}

/// What an autoscaler names as its workload.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct Reference {
    /// The group alone: an autoscaler can name an older version.
    pub(super) group: String,
    pub(super) kind: String,
    pub(super) name: String,
}

impl Reference {
    /// The reference at `pointer`; `usual`: its kind and its group when it says none.
    pub(super) fn at(object: &Value, pointer: &str, usual: Option<(&str, &str)>) -> Reference {
        let part = |name: &str| text(object, &format!("{pointer}/{name}"));
        let group = part("apiVersion").map(|version| match version.split_once('/') {
            Some((group, _)) => group.to_string(),
            None => String::new(),
        });
        Reference {
            group: group
                .or_else(|| usual.map(|(_, group)| group.to_string()))
                .unwrap_or_default(),
            kind: part("kind")
                .or_else(|| usual.map(|(kind, _)| kind.to_string()))
                .unwrap_or_default(),
            name: part("name").unwrap_or_default(),
        }
    }
}

impl AutoscalerFacts {
    /// The condition of the type `name`.
    pub(super) fn condition(&self, name: &str) -> Option<&Condition> {
        self.conditions
            .iter()
            .find(|condition| condition.said.source == name)
    }
}

/// The workload an autoscaler names.
pub(super) fn target_of(object: &Value) -> Reference {
    Reference::at(object, "/spec/scaleTargetRef", None)
}

/// The facts of the autoscaler `object`, of the namespace `namespace`. `keda`: the object of
/// KEDA that owns it, which names its metrics better than it does.
pub(super) fn facts(
    object: &Value,
    namespace: &str,
    keda: Option<&KedaFacts>,
    hidden: &Hidden,
) -> Option<AutoscalerFacts> {
    let name = text(object, "/metadata/name")?;
    let current = number(object, "/status/currentReplicas").unwrap_or(0);
    let up = pace(object, "scaleUp", 0);
    let specs = object
        .pointer("/spec/metrics")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let statuses = object
        .pointer("/status/currentMetrics")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let metrics = specs
        .iter()
        .take(MAX_METRICS)
        .filter_map(|spec| metric(spec, statuses, current, up.tolerance_permille))
        .map(|mut metric| {
            let trigger = keda.and_then(|keda| keda.trigger_of(&metric.name));
            if let Some(trigger) = trigger {
                metric.name = trigger.name.clone().unwrap_or_else(|| trigger.kind.clone());
            }
            metric
        })
        .collect();
    Some(AutoscalerFacts {
        hop: AutoscalerHop {
            key: ObjectKey::namespaced(Kind::Resource(autoscalers()), namespace, &name),
            minimum: number(object, "/spec/minReplicas").unwrap_or(1),
            maximum: number(object, "/spec/maxReplicas").unwrap_or(0),
            current,
            desired: number(object, "/status/desiredReplicas").unwrap_or(0),
            last_scale_at: time_of(object, &["/status/lastScaleTime"]),
            metrics,
            more_metrics: count(specs.len().saturating_sub(MAX_METRICS)),
            up,
            down: pace(object, "scaleDown", DEFAULT_DOWN_WINDOW),
        },
        conditions: conditions(object)
            .map(|condition| Condition {
                status: status_of(condition),
                said: hidden.said(condition),
                missing: condition
                    .get("message")
                    .and_then(Value::as_str)
                    .and_then(missing_request),
            })
            .collect(),
        target: target_of(object),
    })
}

/// How it goes in the direction `name`; `window`: the usual stabilization window.
fn pace(object: &Value, name: &str, window: u32) -> Pace {
    let rules = object
        .pointer("/spec/behavior")
        .and_then(|all| all.get(name));
    let field = |pointer: &str| rules.and_then(|rules| rules.pointer(pointer));
    let policies = field("/policies")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|policy| {
            Some(PacePolicy {
                percent: policy.get("type").and_then(Value::as_str) == Some("Percent"),
                value: number(policy, "/value")?,
                period_seconds: number(policy, "/periodSeconds")?,
            })
        })
        .collect();
    Pace {
        window_seconds: rules
            .and_then(|rules| number(rules, "/stabilizationWindowSeconds"))
            .unwrap_or(window),
        off: field("/selectPolicy").and_then(Value::as_str) == Some("Disabled"),
        policies,
        tolerance_permille: field("/tolerance")
            .and_then(Value::as_str)
            .and_then(|tolerance| Share::of(tolerance, "1")?.permille())
            .unwrap_or(DEFAULT_TOLERANCE_PERMILLE),
    }
}

/// The field of a metric, by its type, and where its name is.
const SOURCES: [(&str, &str, MetricSource, &str); 5] = [
    ("Resource", "resource", MetricSource::Resource, "/name"),
    (
        "ContainerResource",
        "containerResource",
        MetricSource::Container,
        "/name",
    ),
    ("Pods", "pods", MetricSource::Pods, "/metric/name"),
    ("Object", "object", MetricSource::Object, "/metric/name"),
    (
        "External",
        "external",
        MetricSource::External,
        "/metric/name",
    ),
];

/// One metric of the spec with what the status says of it now.
fn metric(spec: &Value, statuses: &[Value], current: u32, tolerance: u32) -> Option<MetricHop> {
    let kind = spec.get("type").and_then(Value::as_str)?;
    let (_, field, source, name_at) = SOURCES.iter().find(|(known, ..)| *known == kind)?;
    let asked = spec.get(field)?;
    let name = text(asked, name_at)?;
    let container = text(asked, "/container");
    // The controller leaves an empty place for a metric it could not read.
    let status = statuses
        .iter()
        .filter_map(|status| status.get(field))
        .find(|status| {
            text(status, name_at).as_ref() == Some(&name)
            && text(status, "/container") == container
            // Two metrics of two objects can have the same name.
            && status.get("describedObject") == asked.get("describedObject")
        });
    let (at, target) = [
        "/target/averageUtilization",
        "/target/averageValue",
        "/target/value",
    ]
    .into_iter()
    .find_map(|at| Some((at, amount(asked, at)?)))
    .map_or((None, None), |(at, target)| (Some(at), Some(target)));
    let now = at
        .zip(status)
        .and_then(|(at, status)| amount(status, &at.replacen("/target", "/current", 1)));
    let share = target.as_ref().zip(now.as_ref()).and_then(share_of);
    let ratio_permille = share.and_then(Share::permille);
    let wants = share.zip(ratio_permille).and_then(|(share, ratio)| {
        // So close to its target that nothing changes.
        if ratio.abs_diff(1_000) <= tolerance {
            Some(current)
        } else {
            share.times(current)
        }
    });
    Some(MetricHop {
        source: *source,
        name,
        container: container.map(|name| display_safe(&name).into_owned()),
        target,
        now,
        per_pod: at != Some("/target/value"),
        ratio_permille,
        wants,
    })
}

fn amount(object: &Value, pointer: &str) -> Option<Amount> {
    if pointer.ends_with("Utilization") {
        return number(object, pointer).map(Amount::Percent);
    }
    text(object, pointer).map(Amount::Quantity)
}

fn share_of((target, now): (&Amount, &Amount)) -> Option<Share> {
    match (now, target) {
        (Amount::Percent(now), Amount::Percent(target)) => Share::of_numbers(*now, *target),
        (Amount::Quantity(now), Amount::Quantity(target)) => Share::of(now, target),
        _ => None,
    }
}
