//! The detail hooks of the "Workloads" group (Pods, Deployments, StatefulSets,
//! DaemonSets, ReplicaSets, Jobs, CronJobs).
//!
//! [`summary`] draws an "État" part above the generic summary: one state word with its
//! tone, read from the conditions and the fields kd-core gives
//! (`kinds::workloads::field_keys`), and for the kinds with replicas how many Pods
//! are ready:
//! - Deployment: rollout complete, in progress, stalled (deadline exceeded), paused,
//!   or not enough Pods available;
//! - StatefulSet and DaemonSet: every Pod up to date, or an update in progress;
//! - ReplicaSet: ready or not enough Pods available;
//! - Job: complete, failed, running or suspended;
//! - CronJob: schedule active or suspended.
//!
//! Every text comes from the catalog (`kd_catalog`, file `kinds/workloads.rs`).

use dioxus::prelude::*;
use kd_api::detail::{ConditionState, ConditionView};
use kd_api::resources::{ResourceKind, ResourceSummary};

use crate::table::StatusTone;
use crate::ui::View;

/// Catalog keys of kd-core (`kinds::workloads::field_keys`) read here.
const DESIRED: &str = "kinds.field.desired";
const READY: &str = "kinds.field.ready";
const UPDATED: &str = "kinds.field.updated";
const AVAILABLE: &str = "kinds.field.available";
const PAUSED: &str = "kinds.field.paused";
const CURRENT_REVISION: &str = "kinds.field.current_revision";
const UPDATE_REVISION: &str = "kinds.field.update_revision";
const SUSPEND: &str = "kinds.field.suspend";

/// Catalog keys of this part.
const STATE: &str = "kinds.workloads.state";
const UNKNOWN: &str = "kinds.workloads.state.unknown";
const PODS_READY: &str = "kinds.workloads.pods_ready";

/// The extra part of the Overview tab of a kind of the group, `None` for none.
pub fn summary(view: &View, kind: &ResourceKind, summary: &ResourceSummary) -> Option<Element> {
    // Nothing to add while the object is not read yet.
    if summary.fields.is_empty() {
        return None;
    }
    let (key, tone) = workload_state(&kind.plural, summary)?;
    let catalog = view.catalog();
    let title = catalog.text(STATE);
    let text = catalog.text(key);
    let class = tone.css_class();
    let pods = match (field_number(summary, READY), field_number(summary, DESIRED)) {
        (Some(ready), Some(desired)) if desired > 0 => Some(catalog.text_with(
            PODS_READY,
            &[
                ("ready", &ready.to_string()),
                ("desired", &desired.to_string()),
            ],
        )),
        _ => None,
    };
    Some(rsx! {
        section { class: "dsec workload-state",
            h3 { "{title}" }
            p {
                span { class: class,
                    i {}
                    span { "{text}" }
                }
            }
            if let Some(pods) = pods {
                p { class: "muted", "{pods}" }
            }
        }
    })
}

/// The value of a summary field.
fn field<'a>(summary: &'a ResourceSummary, label: &str) -> Option<&'a str> {
    summary
        .fields
        .iter()
        .find(|field| field.label == label)
        .map(|field| field.value.as_str())
}

/// The number of a summary field.
fn field_number(summary: &ResourceSummary, label: &str) -> Option<i64> {
    field(summary, label)?.trim().parse().ok()
}

/// A condition of the object.
fn condition<'a>(summary: &'a ResourceSummary, condition_type: &str) -> Option<&'a ConditionView> {
    summary
        .conditions
        .iter()
        .find(|condition| condition.condition_type == condition_type)
}

fn is_true(condition: Option<&ConditionView>) -> bool {
    condition.is_some_and(|condition| condition.status == ConditionState::True)
}

/// The catalog key and tone of the state of a workload, `None` when the kind has no
/// state part.
fn workload_state(plural: &str, summary: &ResourceSummary) -> Option<(&'static str, StatusTone)> {
    let number = |label: &str| field_number(summary, label).unwrap_or(0);
    let state = match plural {
        "deployments" => deployment_state(summary),
        "statefulsets" => {
            let current = field(summary, CURRENT_REVISION);
            let update = field(summary, UPDATE_REVISION);
            if current.is_some() && update.is_some() && current != update {
                ("kinds.workloads.update.running", StatusTone::Progress)
            } else if number(READY) < number(DESIRED) {
                ("kinds.workloads.rollout.unavailable", StatusTone::Warning)
            } else {
                ("kinds.workloads.update.done", StatusTone::Good)
            }
        }
        "daemonsets" => {
            if number(UPDATED) < number(DESIRED) {
                ("kinds.workloads.update.running", StatusTone::Progress)
            } else if number(AVAILABLE) < number(DESIRED) {
                ("kinds.workloads.rollout.unavailable", StatusTone::Warning)
            } else {
                ("kinds.workloads.update.done", StatusTone::Good)
            }
        }
        "replicasets" => {
            if number(DESIRED) == 0 {
                return None;
            }
            if number(AVAILABLE) < number(DESIRED) {
                ("kinds.workloads.rollout.unavailable", StatusTone::Warning)
            } else {
                ("kinds.workloads.update.done", StatusTone::Good)
            }
        }
        "jobs" => {
            if is_true(condition(summary, "Failed")) {
                ("kinds.workloads.job.failed", StatusTone::Critical)
            } else if is_true(condition(summary, "Complete")) {
                ("kinds.workloads.job.complete", StatusTone::Good)
            } else if is_true(condition(summary, "Suspended")) {
                ("kinds.workloads.job.suspended", StatusTone::Warning)
            } else {
                ("kinds.workloads.job.running", StatusTone::Progress)
            }
        }
        "cronjobs" => match field(summary, SUSPEND) {
            Some("true") => ("kinds.workloads.cron.suspended", StatusTone::Warning),
            Some(_) => ("kinds.workloads.cron.active", StatusTone::Good),
            None => (UNKNOWN, StatusTone::Done),
        },
        _ => return None,
    };
    Some(state)
}

/// The rollout state of a Deployment, from its `Progressing` and `Available`
/// conditions (as `kubectl rollout status` reads them).
fn deployment_state(summary: &ResourceSummary) -> (&'static str, StatusTone) {
    let progressing = condition(summary, "Progressing");
    let reason = progressing.and_then(|condition| condition.reason.as_deref());
    if reason == Some("ProgressDeadlineExceeded") {
        return ("kinds.workloads.rollout.stalled", StatusTone::Critical);
    }
    if reason == Some("DeploymentPaused") || field(summary, PAUSED) == Some("true") {
        return ("kinds.workloads.rollout.paused", StatusTone::Done);
    }
    let in_progress = matches!(
        reason,
        Some("ReplicaSetUpdated" | "NewReplicaSetCreated" | "FoundNewReplicaSet")
    );
    let updated = field_number(summary, UPDATED).unwrap_or(0);
    let desired = field_number(summary, DESIRED).unwrap_or(0);
    if in_progress || updated < desired {
        return ("kinds.workloads.rollout.progressing", StatusTone::Progress);
    }
    let available = condition(summary, "Available");
    // The controller's own verdict first (`maxUnavailable` allows a few missing Pods);
    // without the condition, any missing Pod.
    let unavailable = match available {
        Some(condition) => condition.status == ConditionState::False,
        None => field_number(summary, AVAILABLE).unwrap_or(0) < desired,
    };
    if unavailable {
        return ("kinds.workloads.rollout.unavailable", StatusTone::Warning);
    }
    if reason == Some("NewReplicaSetAvailable") || is_true(available) {
        return ("kinds.workloads.rollout.complete", StatusTone::Good);
    }
    (UNKNOWN, StatusTone::Done)
}
