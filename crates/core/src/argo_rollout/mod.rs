//! A Rollout of Argo Rollouts: where its new version stands and why it waits ([`depth`]),
//! its analyses ([`read_runs`]), and the orders of `kubectl argo rollouts` ([`send_order`]).
//! Everything goes through the Kubernetes API: no plugin, no dashboard.
//!
//! # Use
//!
//! ```no_run
//! # async fn run(transport: std::sync::Arc<dyn kd_core::live::ApiTransport>) {
//! use kd_api::argo_rollout::RolloutOrder;
//! use kd_core::argo_rollout::{read_order, read_runs, send_order};
//! use kd_core::confirmed::WriteObject;
//!
//! let api = WriteObject {
//!     group: "argoproj.io".to_string(),
//!     version: "v1alpha1".to_string(),
//!     plural: "rollouts".to_string(),
//!     namespace: Some("shop".to_string()),
//!     name: "api".to_string(),
//!     uid: "0b7c1d4e-0000-4000-8000-000000000002".to_string(),
//!     kind_name: "Rollout".to_string(),
//! };
//! // The analyses of the detail, then what the popup says, then the confirmed order.
//! let _ = read_runs(&*transport, &api, true).await;
//! if let Ok(shown) = read_order(&*transport, &api, RolloutOrder::Promote).await {
//!     let now = 1_798_191_000_000;
//!     let _ = send_order(&*transport, &api, RolloutOrder::Promote, &shown, now).await;
//! }
//! # }
//! ```
//!
//! # Rules
//!
//! - **The phase** is the one the plugin shows: a spec, or the spec of the Deployment it
//!   points to, that the controller has not read yet is a progress; a Rollout that leaves its
//!   pause too; else `status.phase`.
//! - **The weight wanted** is the one of the last `setWeight` at or before the current step,
//!   0 after an abort, the whole after the last step. **The weight in place** is what the
//!   traffic router was told (`status.canary.weights`); without a router it is the share of
//!   the Pods of the new version (`updatedReplicas` of `replicas`), and says so.
//! - **What can hold a password** (the arguments, the queries, the addresses and the measured
//!   values of an analysis) never leaves this module; [`hide_analysis_values`] takes it out
//!   of the object the assistant reads. A message of the controller loses the user name, the
//!   password and the query of the addresses it quotes ([`said`]).
//! - **The orders** are in [`orders`], **the two requests of an open Rollout** in [`runs`].

mod orders;
mod runs;
#[cfg(test)]
mod tests;

use kd_api::argo_rollout::{
    MAX_PODS, MAX_STEPS, Plan, ROLLOUTS, RolloutDepth, RolloutPhase, RolloutPod, RolloutStep,
    StepKind, VersionRole, VersionSide, Why, percent,
};
use kd_api::key::{Kind, ObjectKey};
use kd_api::resources::ResourceId;
use kd_api::resources::argo::GROUP;
use kd_api::text::display_safe;
use kd_api::{UnixMillis, rows::Severity};
use serde_json::{Value, json};

pub use self::orders::{OrderRefused, Patches, patches, read_order, send_order};
pub use self::runs::{asks_for_analyses, read_runs, runs_stamp};
use crate::auth::sanitize::REDACTED;
use crate::model::pod_status::display_status;
use crate::model::time::parse_rfc3339_millis;
use crate::model::{Pod, State};
use crate::operate::shown;

/// The label of the Pods and of the ReplicaSets of a version.
pub(crate) const HASH_LABEL: &str = "rollouts-pod-template-hash";

/// The number of a version, on the Rollout and on its ReplicaSets.
pub(crate) const REVISION: &str = "rollout.argoproj.io/revision";

/// The generation of the Deployment a Rollout points to, as the controller saw it change.
const WORKLOAD_GENERATION: &str = "rollout.argoproj.io/workload-generation";

/// The most characters of a message of the controller.
const MAX_MESSAGE_CHARS: usize = 1_000;

/// Whether `kind` is the Rollouts of Argo Rollouts.
pub fn is_rollout(kind: Kind) -> bool {
    kind == Kind::Resource(ResourceId::of(GROUP, ROLLOUTS))
}

/// The Rollout whose ReplicaSet `replica_set` owns `pod`: its name without the
/// `-<rollouts-pod-template-hash>` of the Pod.
pub(crate) fn rollout_of<'a>(replica_set: &'a str, pod: &Pod) -> Option<&'a str> {
    let hash = hash_of(pod)?;
    let rollout = replica_set.strip_suffix(hash)?.strip_suffix('-')?;
    (!rollout.is_empty()).then_some(rollout)
}

fn hash_of(pod: &Pod) -> Option<&str> {
    let hash = pod.meta.labels.get(HASH_LABEL)?.as_str();
    (!hash.is_empty()).then_some(hash)
}

/// Where `rollout` (as read) stands, with its Pods from `state`.
pub fn depth(rollout: &Value, state: &State, key: &ObjectKey) -> RolloutDepth {
    depth_with(rollout, &crate::workload_pods::pods_of(state, key))
}

/// [`depth`], with the Pods of the Rollout.
fn depth_with(rollout: &Value, pods: &[&Pod]) -> RolloutDepth {
    let place = Place::of(rollout);
    let versions = versions(rollout, &place, pods);
    let (phase, message) = phase(rollout);
    let (why, since) = why(rollout, &place, phase, &versions);
    RolloutDepth {
        phase,
        why,
        since,
        message,
        wanted: place.canary.then_some(place.wanted),
        actual: place.actual,
        by_pods: place.canary && place.router.is_none(),
        in_progress: place.in_progress,
        revision: revision(rollout),
        versions,
        has_analyses: asks_for_analyses(rollout),
        workload: text(rollout, "/spec/workloadRef/kind")
            .zip(text(rollout, "/spec/workloadRef/name")),
        router: place.router,
        plan: if place.canary {
            Plan::Canary {
                steps: place.steps,
                done: place.done,
                max_weight: place.max_weight,
            }
        } else if is_blue_green(rollout) {
            Plan::BlueGreen
        } else {
            Plan::None
        },
    }
}

/// Where the new version of a Rollout stands: what the detail, the list and the orders share.
pub(crate) struct Place {
    /// It is a canary.
    pub canary: bool,
    /// The hash its template has.
    pub current: String,
    /// The hash of the stable version.
    pub stable: String,
    /// The two differ.
    pub in_progress: bool,
    /// It was aborted.
    pub aborted: bool,
    /// The steps of the canary.
    pub steps: Vec<RolloutStep>,
    /// How many are done.
    pub done: u32,
    /// The weight the steps ask for now.
    pub wanted: u32,
    /// The weight in place.
    pub actual: Option<u32>,
    /// The weight of the whole.
    pub max_weight: u32,
    /// The traffic router.
    pub router: Option<String>,
}

impl Place {
    pub fn of(rollout: &Value) -> Self {
        let hash = |name: &str| text(rollout, &format!("/status/{name}")).unwrap_or_default();
        let (current, stable) = (hash("currentPodHash"), hash("stableRS"));
        let canary = rollout
            .pointer("/spec/strategy/canary")
            .is_some_and(Value::is_object);
        // The first version of a Rollout has nothing to go back to: it follows no step.
        let in_progress = !current.is_empty() && !stable.is_empty() && current != stable;
        let aborted = is_true(rollout.pointer("/status/abort"));
        let max_weight = number(
            rollout,
            "/spec/strategy/canary/trafficRouting/maxTrafficWeight",
        )
        .unwrap_or(100);
        let steps = steps(rollout);
        let count = u32::try_from(steps.len()).unwrap_or(u32::MAX);
        let done = if in_progress {
            number(rollout, "/status/currentStepIndex")
                .unwrap_or(0)
                .min(count)
        } else {
            count
        };
        let wanted = if in_progress && aborted {
            0
        } else if in_progress {
            weight_at(&steps, done, max_weight)
        } else {
            max_weight
        };
        let router = router(rollout);
        let actual = if !canary {
            None
        } else if !in_progress {
            Some(max_weight)
        } else if router.is_some() {
            number(rollout, "/status/canary/weights/canary/weight")
        } else {
            share_of_pods(rollout)
        };
        Self {
            canary,
            current,
            stable,
            in_progress,
            aborted,
            steps,
            done,
            wanted,
            actual,
            max_weight,
            router,
        }
    }
}

/// The weight of the new version at the step `index` (from 0); the whole after the last one.
pub(crate) fn weight_at(steps: &[RolloutStep], index: u32, max_weight: u32) -> u32 {
    usize::try_from(index)
        .ok()
        .and_then(|index| steps.get(index))
        .map_or(max_weight, |step| step.weight)
}

/// The share of the Pods that are of the new version, in percent.
fn share_of_pods(rollout: &Value) -> Option<u32> {
    let pods = number(rollout, "/status/replicas").filter(|pods| *pods > 0)?;
    let new = number(rollout, "/status/updatedReplicas").unwrap_or(0);
    Some(new.min(pods).saturating_mul(100) / pods)
}

/// The cell "Step" of the list: `5/8`; none without a step.
pub(crate) fn step_cell(rollout: &Value) -> Value {
    let place = Place::of(rollout);
    if place.steps.is_empty() {
        return Value::Null;
    }
    let count = place.steps.len();
    let done = usize::try_from(place.done).unwrap_or(count);
    json!(format!("{}/{count}", (done + 1).min(count)))
}

/// The cell "Weight" of the list: the weight in place, in percent; none for a blue-green.
pub(crate) fn weight_cell(rollout: &Value) -> Value {
    let place = Place::of(rollout);
    match place.actual {
        None => Value::Null,
        // A number without a decimal, but for a whole that is not 100.
        Some(weight) if place.max_weight == 100 => json!(weight),
        Some(weight) => json!(percent(weight, place.max_weight)),
    }
}

/// The steps of the canary of `rollout`, each with the weight it leaves.
fn steps(rollout: &Value) -> Vec<RolloutStep> {
    let mut weight = 0;
    array(rollout, "/spec/strategy/canary/steps")
        .take(MAX_STEPS)
        .map(|step| {
            let kind = step_kind(step);
            if let StepKind::Weight { weight: set } = kind {
                weight = set;
            }
            RolloutStep { kind, weight }
        })
        .collect()
}

fn step_kind(step: &Value) -> StepKind {
    let has = |name: &str| step.get(name).is_some_and(|value| !value.is_null());
    if let Some(weight) = number(step, "/setWeight") {
        StepKind::Weight { weight }
    } else if has("pause") {
        StepKind::Pause {
            seconds: step.pointer("/pause/duration").and_then(seconds),
        }
    } else if let Some(analysis) = step.get("analysis").filter(|value| value.is_object()) {
        StepKind::Analysis {
            templates: templates(analysis),
        }
    } else if has("experiment") {
        StepKind::Experiment
    } else if has("setCanaryScale") {
        StepKind::Scale
    } else if has("setHeaderRoute") {
        StepKind::HeaderRoute
    } else if has("setMirrorRoute") {
        StepKind::MirrorRoute
    } else if has("plugin") {
        StepKind::Plugin {
            name: text(step, "/plugin/name").unwrap_or_default(),
        }
    } else {
        StepKind::Other
    }
}

/// The names of the templates of an analysis, never its arguments.
pub(crate) fn templates(analysis: &Value) -> Vec<String> {
    array(analysis, "/templates")
        .filter_map(|template| text(template, "/templateName"))
        .collect()
}

/// A duration of a pause: seconds, or a text of Go (`90`, `1h30m`, `1.5m`). `None` for zero
/// and for what is not one: Argo Rollouts then waits for a promotion.
fn seconds(value: &Value) -> Option<u64> {
    let read = match value {
        Value::Number(number) => number.as_u64()?,
        Value::String(text) => match text.trim().parse::<u64>() {
            Ok(seconds) => seconds,
            Err(_) => go_duration(text.trim())?,
        },
        _ => return None,
    };
    (read > 0).then_some(read)
}

/// The whole seconds of a duration of Go.
fn go_duration(text: &str) -> Option<u64> {
    let mut rest = text;
    let mut millis = 0f64;
    if rest.is_empty() {
        return None;
    }
    while !rest.is_empty() {
        let end = rest.find(|c: char| !(c.is_ascii_digit() || c == '.'))?;
        let number: f64 = rest[..end].parse().ok()?;
        rest = &rest[end..];
        let unit = rest
            .find(|c: char| c.is_ascii_digit() || c == '.')
            .unwrap_or(rest.len());
        millis += number
            * match &rest[..unit] {
                "h" => 3_600_000.0,
                "m" => 60_000.0,
                "s" => 1_000.0,
                "ms" => 1.0,
                _ => return None,
            };
        rest = &rest[unit..];
    }
    let seconds = (millis / 1_000.0).floor();
    // The longest pause this can be: a century.
    (0.0..=3_155_760_000.0)
        .contains(&seconds)
        .then_some(seconds as u64)
}

fn is_blue_green(rollout: &Value) -> bool {
    rollout
        .pointer("/spec/strategy/blueGreen")
        .is_some_and(Value::is_object)
}

/// What shares the traffic: the first name under `trafficRouting` that is one.
fn router(rollout: &Value) -> Option<String> {
    const SETTINGS: [&str; 2] = ["managedRoutes", "maxTrafficWeight"];
    let routing = rollout
        .pointer("/spec/strategy/canary/trafficRouting")?
        .as_object()?;
    let name = routing
        .iter()
        .find(|(name, value)| !SETTINGS.contains(&name.as_str()) && !value.is_null())?
        .0;
    // A plugin says its own name.
    if name == "plugins" {
        return routing[name]
            .as_object()?
            .keys()
            .next()
            .map(|plugin| display_safe(plugin).into_owned());
    }
    Some(display_safe(name).into_owned())
}

/// The phase and its message, as `kubectl argo rollouts` finds them.
fn phase(rollout: &Value) -> (RolloutPhase, Option<String>) {
    if !is_observed(rollout) || is_unpausing(rollout) {
        return (RolloutPhase::Progressing, None);
    }
    (
        rollout
            .pointer("/status/phase")
            .and_then(Value::as_str)
            .map(RolloutPhase::of)
            .unwrap_or_default(),
        said(rollout.pointer("/status/message")),
    )
}

/// Whether the controller has read the spec, and the Deployment it points to.
fn is_observed(rollout: &Value) -> bool {
    let seen = rollout
        .pointer("/status/observedGeneration")
        .and_then(Value::as_str)
        .and_then(|text| text.parse::<i64>().ok());
    let asked = rollout
        .pointer("/metadata/generation")
        .and_then(Value::as_i64);
    let workload_seen = rollout
        .pointer("/status/workloadObservedGeneration")
        .and_then(Value::as_str);
    let workload = annotation(rollout, WORKLOAD_GENERATION);
    // A number that is not one comes from a Rollout before 1.0.
    (seen.is_none() || asked.is_none() || seen == asked)
        && (workload_seen.is_none() || workload.is_none() || workload_seen == workload)
}

/// Its pauses were taken away and the controller has not gone on yet.
fn is_unpausing(rollout: &Value) -> bool {
    is_true(rollout.pointer("/status/controllerPause")) && first_pause(rollout).is_none()
}

/// The pause it is in (`status.pauseConditions`).
fn first_pause(rollout: &Value) -> Option<&Value> {
    array(rollout, "/status/pauseConditions").next()
}

/// Why `rollout` is there, and since when.
fn why(
    rollout: &Value,
    place: &Place,
    phase: RolloutPhase,
    versions: &[VersionSide],
) -> (Option<Why>, Option<UnixMillis>) {
    let step = (place.canary && place.in_progress && !place.steps.is_empty())
        .then(|| place.done.saturating_add(1).min(count(&place.steps)));
    let condition = |kind: &str, status: &str| {
        array(rollout, "/status/conditions").find(|held| {
            held.get("type").and_then(Value::as_str) == Some(kind)
                && held.get("status").and_then(Value::as_str) == Some(status)
        })
    };
    let changed = |held: &Value| time(held.get("lastTransitionTime"));
    if !is_observed(rollout) {
        return (Some(Why::NotObserved), None);
    }
    if place.aborted {
        let by_analysis = rollout
            .pointer("/status/message")
            .and_then(Value::as_str)
            .and_then(|message| message.split_once("update to revision"))
            .is_some_and(|(_, rest)| rest.contains(": "));
        return (
            Some(Why::Aborted { by_analysis }),
            time(rollout.pointer("/status/abortedAt")),
        );
    }
    if let Some(pause) = first_pause(rollout) {
        let since = time(pause.get("startTime"));
        let until = |seconds: Option<u64>| {
            since
                .zip(seconds.and_then(|seconds| i64::try_from(seconds).ok()))
                .map(|(start, seconds)| start.saturating_add(seconds.saturating_mul(1_000)))
        };
        let reason = pause.get("reason").and_then(Value::as_str);
        let why = match reason {
            Some("BlueGreenPause") => Why::PreviewPause {
                until: until(
                    rollout
                        .pointer("/spec/strategy/blueGreen/autoPromotionSeconds")
                        .and_then(seconds),
                ),
            },
            Some("InconclusiveAnalysisRun" | "InconclusiveExperiment") => {
                Why::Inconclusive { step }
            }
            _ => match (step, current_kind(place)) {
                (Some(step), Some(StepKind::Pause { seconds })) => Why::StepPause {
                    step,
                    until: until(*seconds),
                },
                (Some(step), _) => Why::StepPause { step, until: None },
                (None, _) => Why::SpecPaused,
            },
        };
        return (Some(why), since);
    }
    if is_true(rollout.pointer("/spec/paused")) {
        return (
            Some(Why::SpecPaused),
            condition("Paused", "True").and_then(changed),
        );
    }
    match phase {
        RolloutPhase::Degraded => {
            if let Some(invalid) = condition("InvalidSpec", "True") {
                return (Some(Why::InvalidSpec), changed(invalid));
            }
            let late = condition("Progressing", "False");
            let deadline = late.filter(|held| {
                held.get("reason").and_then(Value::as_str) == Some("ProgressDeadlineExceeded")
            });
            match deadline {
                Some(deadline) => (Some(Why::Deadline), changed(deadline)),
                None => (Some(Why::Degraded), late.and_then(changed)),
            }
        }
        RolloutPhase::Progressing => (Some(moving(rollout, place, step, versions)), None),
        _ => (None, None),
    }
}

/// What a Rollout that moves waits for.
fn moving(rollout: &Value, place: &Place, step: Option<u32>, versions: &[VersionSide]) -> Why {
    let runs = |pointer: &str| {
        matches!(
            rollout.pointer(pointer).and_then(Value::as_str),
            Some("Running" | "Pending")
        )
    };
    match (step, current_kind(place)) {
        (Some(step), Some(StepKind::Analysis { .. })) => return Why::Analysis { step },
        (Some(step), Some(StepKind::Experiment)) => return Why::Experiment { step },
        _ => {}
    }
    if place.in_progress && runs("/status/blueGreen/prePromotionAnalysisRunStatus/status") {
        return Why::PrePromotion;
    }
    if place.in_progress && runs("/status/blueGreen/postPromotionAnalysisRunStatus/status") {
        return Why::PostPromotion;
    }
    let (ready, pods) = versions
        .iter()
        .find(|version| version.hash == place.current)
        .map_or((0, 0), |version| (version.ready, version.pod_count));
    Why::Pods { step, ready, pods }
}

/// The kind of the current step.
fn current_kind(place: &Place) -> Option<&StepKind> {
    place
        .steps
        .get(usize::try_from(place.done).ok()?)
        .map(|step| &step.kind)
}

/// The versions of `rollout`: the new one first, then the stable one.
fn versions(rollout: &Value, place: &Place, pods: &[&Pod]) -> Vec<VersionSide> {
    let active = text(rollout, "/status/blueGreen/activeSelector");
    let mut hashes = vec![place.current.as_str()];
    if place.stable != place.current {
        hashes.push(place.stable.as_str());
    }
    hashes
        .into_iter()
        .filter(|hash| !hash.is_empty())
        .map(|hash| {
            let is_new = hash == place.current && place.in_progress;
            let role = match (place.canary, is_new) {
                (true, true) => VersionRole::New,
                (true, false) => VersionRole::Stable,
                (false, _) if active.as_deref() == Some(hash) => VersionRole::Active,
                // The first version, before its Service points to it.
                (false, false) if active.is_none() => VersionRole::Active,
                (false, _) => VersionRole::Preview,
            };
            let weight = match role {
                VersionRole::New => place.actual,
                VersionRole::Stable => place.actual.map(|new| {
                    if place.in_progress {
                        place.max_weight.saturating_sub(new)
                    } else {
                        new
                    }
                }),
                VersionRole::Active => Some(100),
                VersionRole::Preview => Some(0),
            };
            let mine: Vec<&&Pod> = pods
                .iter()
                .filter(|pod| hash_of(pod) == Some(hash))
                .collect();
            let mut images = Vec::new();
            if hash == place.current {
                array(rollout, "/spec/template/spec/containers")
                    .filter_map(|container| text(container, "/image"))
                    .for_each(|image| push_once(&mut images, image));
            }
            // A template that is in a Deployment, or an older version: its Pods say it.
            if images.is_empty() {
                mine.first()
                    .into_iter()
                    .flat_map(|pod| &pod.containers)
                    .filter_map(|container| container.image.as_ref())
                    .map(|image| display_safe(image.as_str()).into_owned())
                    .for_each(|image| push_once(&mut images, image));
            }
            version_side(role, hash, weight, images, &mine)
        })
        .collect()
}

fn push_once(images: &mut Vec<String>, image: String) {
    if !image.is_empty() && !images.contains(&image) {
        images.push(image);
    }
}

fn version_side(
    role: VersionRole,
    hash: &str,
    weight: Option<u32>,
    images: Vec<String>,
    pods: &[&&Pod],
) -> VersionSide {
    let alive: Vec<&&&Pod> = pods
        .iter()
        .filter(|pod| !pod.phase.as_ref().is_some_and(|phase| phase.is_terminal()))
        .collect();
    let shown: Vec<RolloutPod> = alive
        .iter()
        .take(MAX_PODS)
        .map(|pod| RolloutPod {
            name: display_safe(pod.meta.name.as_str()).into_owned(),
            severity: display_status(pod).severity,
            ready: pod.is_ready(),
        })
        .collect();
    VersionSide {
        role,
        hash: hash.to_string(),
        weight,
        images,
        pods: shown,
        pod_count: count(&alive),
        ready: count_of(alive.iter().filter(|pod| pod.is_ready()).count()),
    }
}

/// The number of the version the template of `object` asks for.
pub(crate) fn revision(object: &Value) -> Option<u64> {
    annotation(object, REVISION)?.parse().ok()
}

pub(crate) fn annotation<'v>(object: &'v Value, name: &str) -> Option<&'v str> {
    object
        .pointer("/metadata/annotations")?
        .get(name)?
        .as_str()
        .filter(|text| !text.is_empty())
}

pub(crate) fn text(value: &Value, pointer: &str) -> Option<String> {
    shown(value.pointer(pointer))
}

pub(crate) fn number(value: &Value, pointer: &str) -> Option<u32> {
    u32::try_from(value.pointer(pointer)?.as_u64()?).ok()
}

pub(crate) fn array<'v>(value: &'v Value, pointer: &str) -> impl Iterator<Item = &'v Value> {
    value
        .pointer(pointer)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

pub(crate) fn time(value: Option<&Value>) -> Option<UnixMillis> {
    parse_rfc3339_millis(value?.as_str()?).ok()
}

pub(crate) fn is_true(value: Option<&Value>) -> bool {
    value.and_then(Value::as_bool) == Some(true)
}

fn count<T>(list: &[T]) -> u32 {
    count_of(list.len())
}

fn count_of(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// A message of a controller, word for word, but the user name, the password and the query of
/// the addresses it quotes: display-safe and cut; `None` when it is empty.
pub(crate) fn said(value: Option<&Value>) -> Option<String> {
    let raw = value?.as_str()?.trim();
    let mut safe = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(at) = rest.find("://") {
        let after = at + 3;
        safe.push_str(&rest[..after]);
        rest = &rest[after..];
        let end = rest
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | ')' | '>' | ','))
            .unwrap_or(rest.len());
        let address = &rest[..end];
        let host_end = address.find(['/', '?']).unwrap_or(address.len());
        let from = address[..host_end].rfind('@').map_or(0, |at| at + 1);
        match address.find('?') {
            Some(query) => {
                safe.push_str(&address[from.min(query)..query]);
                safe.push_str("?…");
            }
            None => safe.push_str(&address[from..]),
        }
        rest = &rest[end..];
    }
    safe.push_str(rest);
    let safe: String = display_safe(&safe)
        .chars()
        .take(MAX_MESSAGE_CHARS)
        .collect();
    (!safe.is_empty()).then_some(safe)
}

/// Replaces what an analysis can hold of a password with `[REDACTED]` in `object`, a Rollout,
/// an AnalysisRun or one of its templates: the values of its arguments, of its headers and of
/// its measurements. How many there were.
pub fn hide_analysis_values(object: &mut Value) -> u32 {
    let mut hidden = 0u32;
    let mut hide = |value: Option<&mut Value>| {
        if let Some(value) = value.filter(|value| !is_blank(value)) {
            *value = json!(REDACTED);
            hidden = hidden.saturating_add(1);
        }
    };
    if let Value::Object(fields) = &mut *object {
        for (name, list) in fields.iter_mut() {
            let Value::Array(items) = list else { continue };
            for item in items.iter_mut().filter(|item| item.is_object()) {
                match name.as_str() {
                    // The arguments of a container are texts, not objects.
                    "args" | "headers" => hide(item.get_mut("value")),
                    "measurements" => {
                        hide(item.get_mut("value"));
                        hide(item.get_mut("metadata"));
                    }
                    _ => {}
                }
            }
        }
    }
    let inside: Vec<&mut Value> = match object {
        Value::Object(fields) => fields.values_mut().collect(),
        Value::Array(items) => items.iter_mut().collect(),
        _ => Vec::new(),
    };
    inside
        .into_iter()
        .map(hide_analysis_values)
        .fold(hidden, u32::saturating_add)
}

fn is_blank(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.is_empty(),
        Value::Object(fields) => fields.is_empty(),
        _ => false,
    }
}

/// The severity of a Rollout of the list, from its phase.
pub(crate) fn severity(phase: Option<&str>) -> Severity {
    phase.map_or(Severity::Unknown, |phase| {
        RolloutPhase::of(phase).severity()
    })
}
