//! What an open Rollout asks for beside itself: the ReplicaSets of its two versions, for their
//! numbers and their images, and the analyses of the version that comes.
//!
//! - One `GET` of the Rollout, then one `LIST` of the ReplicaSets with
//!   `rollouts-pod-template-hash in (<new>,<stable>)`: two objects.
//! - One `LIST` of the AnalysisRuns with the hash of the new version, only when its strategy
//!   names an analysis and the cluster serves the kind. Only the ones the Rollout controls
//!   are its own.
//! - Nothing of an analysis that can hold a password is kept: neither its arguments nor the
//!   values it measured.

use kd_api::argo_rollout::{
    ANALYSIS_RUNS, AnalysisRun, MAX_MEASUREMENTS, MAX_RUNS, RolloutRuns, RunMetric, RunMoment,
    RunPhase, RunsRefused, StepKind, VersionNumber,
};
use kd_api::rows::Severity;
use serde_json::{Value, json};

use super::{HASH_LABEL, Place, array, is_true, number, revision, said, templates, text, time};
use crate::confirmed::{MAX_OBJECT_BYTES, Refused, WriteObject, read_json};
use crate::live::ApiTransport;
use crate::rollout::{controlled_by, images, percent_encode};

/// The most objects of one list: a Rollout keeps a few analyses of each result.
const LIST_LIMIT: u32 = 200;

/// The most bytes of one list.
const MAX_LIST_BYTES: usize = 32 * 1024 * 1024;

/// Whether the strategy of `rollout` names an analysis.
pub fn asks_for_analyses(rollout: &Value) -> bool {
    let strategy = "/spec/strategy";
    let named = |path: &str| {
        rollout
            .pointer(&format!("{strategy}/{path}"))
            .is_some_and(|analysis| analysis.is_object())
    };
    named("canary/analysis")
        || named("blueGreen/prePromotionAnalysis")
        || named("blueGreen/postPromotionAnalysis")
        || array(rollout, "/spec/strategy/canary/steps")
            .any(|step| step.get("analysis").is_some_and(Value::is_object))
}

/// What `rollout` says of its versions and of its analyses: they are worth reading again when
/// it changes. `None` when there is nothing to read: no version in progress and no analysis in
/// its strategy.
pub fn runs_stamp(rollout: &Value) -> Option<String> {
    let place = Place::of(rollout);
    if !place.in_progress && !asks_for_analyses(rollout) {
        return None;
    }
    let status = |name: &str| rollout.pointer(&format!("/status/{name}"));
    let said = json!([
        place.current,
        place.stable,
        place.done,
        place.aborted,
        status("phase"),
        status("canary/currentStepAnalysisRunStatus"),
        status("canary/currentBackgroundAnalysisRunStatus"),
        status("blueGreen/prePromotionAnalysisRunStatus"),
        status("blueGreen/postPromotionAnalysisRunStatus"),
    ]);
    Some(said.to_string())
}

/// Reads the versions and the analyses of the Rollout `object`. `served`: the cluster serves
/// the AnalysisRuns. A refused list is said in the answer; only the read of the Rollout itself
/// makes it fail.
pub async fn read_runs(
    transport: &dyn ApiTransport,
    object: &WriteObject,
    served: bool,
) -> Result<RolloutRuns, Refused> {
    let path = object.path().ok_or_else(|| {
        Refused::of(
            object,
            kd_api::Code::ProtectedInvalidTarget,
            crate::confirmed::WriteStep::Read,
        )
    })?;
    let rollout = read_json(transport, object, &path, MAX_OBJECT_BYTES).await?;
    let place = Place::of(&rollout);
    let mut read = RolloutRuns::default();
    let Some(namespace) = object.namespace.as_deref() else {
        return Ok(read);
    };
    let uid = rollout.pointer("/metadata/uid").and_then(Value::as_str);
    let mut hashes = vec![place.current.as_str(), place.stable.as_str()];
    hashes.retain(|hash| !hash.is_empty());
    hashes.dedup();
    if hashes.is_empty() {
        return Ok(read);
    }
    let list = |base: String, selector: String| {
        let query = percent_encode(&selector);
        format!("{base}?labelSelector={query}&limit={LIST_LIMIT}")
    };
    let sets = list(
        format!("/apis/apps/v1/namespaces/{namespace}/replicasets"),
        format!("{HASH_LABEL} in ({})", hashes.join(",")),
    );
    // Without them a version has no number, and the rest is still worth showing.
    if let Ok(page) = read_json(transport, object, &sets, MAX_LIST_BYTES).await {
        read.versions = array(&page, "/items")
            .filter(|set| controlled_by(set, uid))
            .filter_map(version_number)
            .collect();
    }
    if served && asks_for_analyses(&rollout) && !place.current.is_empty() {
        let runs = list(
            format!(
                "/apis/{}/{}/namespaces/{namespace}/{ANALYSIS_RUNS}",
                object.group, object.version
            ),
            format!("{HASH_LABEL}={}", place.current),
        );
        match read_json(transport, object, &runs, MAX_LIST_BYTES).await {
            Ok(page) => {
                let mut mine: Vec<AnalysisRun> = array(&page, "/items")
                    .filter(|run| controlled_by(run, uid))
                    .filter_map(|run| analysis_run(run, &rollout, &place))
                    .collect();
                mine.sort_by(|a, b| (b.started_at, &b.name).cmp(&(a.started_at, &a.name)));
                let more = mine.len().saturating_sub(MAX_RUNS);
                mine.truncate(MAX_RUNS);
                read.runs = mine;
                read.more = u32::try_from(more).unwrap_or(u32::MAX);
            }
            Err(refused) => {
                let refused = refused.of_the_list("AnalysisRuns");
                read.refused = Some(RunsRefused {
                    code: refused.code,
                    params: refused.params,
                });
            }
        }
    }
    Ok(read)
}

/// The number and the images of the version of a ReplicaSet.
fn version_number(set: &Value) -> Option<VersionNumber> {
    let hash = set.pointer("/metadata/labels")?.get(HASH_LABEL)?.as_str()?;
    Some(VersionNumber {
        hash: hash.to_string(),
        revision: revision(set),
        images: images(set),
    })
}

/// One AnalysisRun of `rollout`.
pub(super) fn analysis_run(run: &Value, rollout: &Value, place: &Place) -> Option<AnalysisRun> {
    let label = |name: &str| run.pointer("/metadata/labels")?.get(name)?.as_str();
    let name = text(run, "/metadata/name")?;
    let moment = match label("rollout-type") {
        Some("Step") => RunMoment::Step {
            step: label("step-index")?.parse::<u32>().ok()?.saturating_add(1),
        },
        Some("PrePromotion") => RunMoment::PrePromotion,
        Some("PostPromotion") => RunMoment::PostPromotion,
        _ => RunMoment::Background,
    };
    let at = |path: &str| {
        rollout
            .pointer(&format!("/spec/strategy/{path}"))
            .map(templates)
            .unwrap_or_default()
    };
    let mut named = match moment {
        RunMoment::Step { step } => usize::try_from(step)
            .ok()
            .and_then(|step| place.steps.get(step.checked_sub(1)?))
            .and_then(|step| match &step.kind {
                StepKind::Analysis { templates } => Some(templates.clone()),
                _ => None,
            })
            .unwrap_or_default(),
        RunMoment::Background => at("canary/analysis"),
        RunMoment::PrePromotion => at("blueGreen/prePromotionAnalysis"),
        RunMoment::PostPromotion => at("blueGreen/postPromotionAnalysis"),
    };
    if named.is_empty() {
        named.push(name.clone());
    }
    let phase = phase_at(run, "/status/phase");
    let mut metrics = metrics(run);
    metrics.sort_by_key(|metric| match metric.phase.severity() {
        Severity::Failing => 0,
        Severity::Warning => 1,
        Severity::Progressing => 2,
        _ => 3,
    });
    Some(AnalysisRun {
        name,
        templates: named,
        moment,
        phase,
        message: said(run.pointer("/status/message")),
        started_at: time(run.pointer("/status/startedAt"))
            .or_else(|| time(run.pointer("/metadata/creationTimestamp"))),
        ended_at: time(run.pointer("/status/completedAt")),
        metrics,
    })
}

fn phase_at(value: &Value, pointer: &str) -> RunPhase {
    value
        .pointer(pointer)
        .and_then(Value::as_str)
        .map(RunPhase::of)
        .unwrap_or_default()
}

/// The metrics of `run`: the ones it asks for, with what was measured of each.
fn metrics(run: &Value) -> Vec<RunMetric> {
    array(run, "/spec/metrics")
        .filter_map(|metric| {
            let name = text(metric, "/name")?;
            let result = array(run, "/status/metricResults")
                .find(|result| text(result, "/name").as_deref() == Some(name.as_str()));
            let allowed = metric.get("failureLimit").and_then(|limit| {
                limit
                    .as_u64()
                    .or_else(|| limit.as_str()?.parse().ok())
                    .and_then(|limit| u32::try_from(limit).ok())
            });
            let mut read = RunMetric {
                name,
                provider: provider(metric),
                allowed: allowed.unwrap_or(0),
                ..RunMetric::default()
            };
            if let Some(result) = result {
                read.phase = phase_at(result, "/phase");
                read.dry_run = is_true(result.get("dryRun"));
                // Argo Rollouts counts the ones in error apart.
                read.count = number(result, "/count")
                    .unwrap_or(0)
                    .saturating_add(number(result, "/error").unwrap_or(0));
                read.failed = number(result, "/failed").unwrap_or(0);
                // The last measurement first: over a dry run, the message of the metric only
                // says that it is over its limit.
                let reason = |made: &Value| said(made.get("message"));
                read.message = array(result, "/measurements")
                    .last()
                    .and_then(reason)
                    .or_else(|| reason(result))
                    .or_else(|| array(result, "/measurements").filter_map(reason).last());
                let made: Vec<RunPhase> = array(result, "/measurements")
                    .map(|made| phase_at(made, "/phase"))
                    .collect();
                let from = made.len().saturating_sub(MAX_MEASUREMENTS);
                read.measurements = made[from..].to_vec();
            }
            Some(read)
        })
        .collect()
}

/// The kind of the provider of `metric`: its name only, never what is asked of it.
fn provider(metric: &Value) -> Option<String> {
    let provider = metric.get("provider")?.as_object()?;
    let (name, inside) = provider.iter().find(|(_, value)| !value.is_null())?;
    let name = if name == "plugin" {
        inside.as_object()?.keys().next()?
    } else {
        name
    };
    Some(kd_api::text::display_safe(name).into_owned())
}
