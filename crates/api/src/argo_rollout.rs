//! A Rollout of Argo Rollouts: where its new version stands, why it waits, its analyses, and
//! what an order (promote, abort, retry, restart) does to it. Everything comes from the
//! Kubernetes API: no `kubectl` plugin, no dashboard.
//!
//! # What is not here
//!
//! The arguments of an analysis, the values it measured, the queries and the addresses of its
//! metrics: they can hold what somebody typed as a password. A metric has its name, the kind
//! of its provider, and how each measurement ended.
//!
//! # A weight is not always a share of the traffic
//!
//! With a traffic router (an ingress, a mesh), the weight is the share of the requests, as
//! the router was told. Without one, Argo Rollouts only counts Pods: 20 % is the share of the
//! Pods ([`RolloutDepth::by_pods`]), and the Service spreads the requests as it does.

use serde::{Deserialize, Serialize};

use crate::Code;
use crate::codes::Params;
use crate::key::ObjectKey;
use crate::rows::Severity;
use crate::time::UnixMillis;

/// The plural of Rollouts, in the group `argoproj.io`.
pub const ROLLOUTS: &str = "rollouts";

/// The plural of the AnalysisRuns, in the same group.
pub const ANALYSIS_RUNS: &str = "analysisruns";

/// Most steps of a canary shown.
pub const MAX_STEPS: usize = 100;

/// Most Pods of one version shown; [`VersionSide::pod_count`] counts them all.
pub const MAX_PODS: usize = 60;

/// Most analyses kept, the newest first.
pub const MAX_RUNS: usize = 50;

/// Most measurements of one metric kept, the last ones.
pub const MAX_MEASUREMENTS: usize = 30;

/// `weight` in percent of `whole` (`maxTrafficWeight`, 100 for most Rollouts), with one
/// decimal at most.
pub fn percent(weight: u32, whole: u32) -> f64 {
    if whole == 0 || whole == 100 {
        return f64::from(weight);
    }
    (f64::from(weight) * 1_000.0 / f64::from(whole)).round() / 10.0
}

/// The phase of a Rollout (`status.phase`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RolloutPhase {
    /// Its new version is the stable one, or it has only one.
    Healthy,
    /// Its new version comes.
    Progressing,
    /// It waits: a pause, or somebody.
    Paused,
    /// It was aborted, or it cannot go on.
    Degraded,
    /// The controller has not said.
    #[default]
    Unknown,
}

impl RolloutPhase {
    /// The phase from the word of the controller.
    pub fn of(text: &str) -> Self {
        match text {
            "Healthy" => Self::Healthy,
            "Progressing" => Self::Progressing,
            "Paused" => Self::Paused,
            "Degraded" => Self::Degraded,
            _ => Self::Unknown,
        }
    }

    /// How it goes, for a dot or a badge.
    pub const fn severity(self) -> Severity {
        match self {
            Self::Healthy => Severity::Healthy,
            Self::Progressing => Severity::Progressing,
            Self::Paused => Severity::Warning,
            Self::Degraded => Severity::Failing,
            Self::Unknown => Severity::Unknown,
        }
    }
}

/// Why a Rollout is where it is. The numbers of the steps begin at 1.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "why", rename_all = "snake_case")]
pub enum Why {
    /// A pause of its steps. `until`: when it goes on by itself; `None`: it waits for a
    /// promotion.
    StepPause {
        /// The step.
        step: u32,
        /// When it goes on by itself.
        until: Option<UnixMillis>,
    },
    /// A blue-green whose new version waits in preview.
    PreviewPause {
        /// When it goes on by itself (`autoPromotionSeconds`).
        until: Option<UnixMillis>,
    },
    /// An analysis or an experiment ended without a yes or a no: somebody decides.
    Inconclusive {
        /// The step, for a canary.
        step: Option<u32>,
    },
    /// `spec.paused`: nothing moves until a promotion.
    SpecPaused,
    /// An analysis of its steps runs.
    Analysis {
        /// The step.
        step: u32,
    },
    /// The analysis before the switch of a blue-green runs.
    PrePromotion,
    /// The analysis after the switch of a blue-green runs.
    PostPromotion,
    /// An experiment runs.
    Experiment {
        /// The step.
        step: u32,
    },
    /// It waits for Pods of the new version.
    Pods {
        /// The step, for a canary.
        step: Option<u32>,
        /// The Pods of the new version that are ready.
        ready: u32,
        /// The Pods of the new version.
        pods: u32,
    },
    /// It was aborted: the stable version has the traffic again. The step where it stopped is
    /// known from its analysis only (an abort resets the index of the step).
    Aborted {
        /// Its analysis ended it, not somebody.
        by_analysis: bool,
    },
    /// The new version did not come in time (`progressDeadlineSeconds`).
    Deadline,
    /// The controller refuses its spec.
    InvalidSpec,
    /// It is degraded for another reason: the message says it.
    Degraded,
    /// The controller has not read the last change yet.
    NotObserved,
}

/// What a step does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum StepKind {
    /// It gives a weight to the new version.
    Weight {
        /// The weight.
        weight: u32,
    },
    /// It waits.
    Pause {
        /// How long; `None`: until a promotion.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seconds: Option<u64>,
    },
    /// It runs analyses.
    Analysis {
        /// The names of their templates.
        templates: Vec<String>,
    },
    /// It runs an experiment.
    Experiment,
    /// It sets how many Pods the new version has, whatever its weight.
    Scale,
    /// It sends the requests with a header to the new version.
    HeaderRoute,
    /// It copies requests to the new version.
    MirrorRoute,
    /// A plugin.
    Plugin {
        /// Its name.
        name: String,
    },
    /// A step this app does not know.
    Other,
}

/// One step of a canary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RolloutStep {
    /// What it does.
    pub kind: StepKind,
    /// The weight of the new version once it is done.
    pub weight: u32,
}

/// How a Rollout brings its new version.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "strategy", rename_all = "snake_case")]
pub enum Plan {
    /// Step by step.
    Canary {
        /// Its steps; none: it replaces the Pods as a Deployment does.
        steps: Vec<RolloutStep>,
        /// How many are done: the number of the current step is one more. All of them once
        /// the new version is the stable one.
        done: u32,
        /// The weight of the whole traffic (`maxTrafficWeight`, 100 by default).
        max_weight: u32,
    },
    /// In one switch, from the active Service to the preview one.
    BlueGreen,
    /// None is set: the controller refuses it.
    #[default]
    None,
}

/// What a version is for the Rollout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VersionRole {
    /// The one that comes, in a canary.
    New,
    /// The one to go back to.
    Stable,
    /// The one of the active Service.
    Active,
    /// The one of the preview Service.
    Preview,
}

/// One Pod of a version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RolloutPod {
    /// Its name (it is in the namespace of the Rollout).
    pub name: String,
    /// How it goes.
    pub severity: Severity,
    /// It answers.
    pub ready: bool,
}

/// One version of a Rollout, with its Pods as the core holds them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionSide {
    /// What it is.
    pub role: VersionRole,
    /// The hash of its template (`rollouts-pod-template-hash`), the end of the name of its
    /// ReplicaSet.
    pub hash: String,
    /// Its share, of the traffic or of the Pods ([`RolloutDepth::by_pods`]); `None` when
    /// nothing says it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<u32>,
    /// Its images, from its Pods, or from the template of the Rollout for the new one.
    pub images: Vec<String>,
    /// Its Pods, at most [`MAX_PODS`].
    pub pods: Vec<RolloutPod>,
    /// How many it has.
    pub pod_count: u32,
    /// How many are ready.
    pub ready: u32,
}

/// Where a Rollout stands, from the object itself and the Pods the core holds.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RolloutDepth {
    /// Its phase.
    pub phase: RolloutPhase,
    /// Why it is there; `None` when there is nothing to say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<Why>,
    /// Since when.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<UnixMillis>,
    /// What the controller says, word for word.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Its strategy and its steps.
    pub plan: Plan,
    /// A version comes: the stable one is not the one its template asks for.
    pub in_progress: bool,
    /// The number of the version its template asks for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<u64>,
    /// The weight its steps ask for now, for a canary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wanted: Option<u32>,
    /// The weight in place, for a canary; `None` when nothing says it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actual: Option<u32>,
    /// No traffic router: a weight is the share of the Pods, not of the requests.
    pub by_pods: bool,
    /// What shares the traffic (`nginx`, `istio`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub router: Option<String>,
    /// Its versions: the new one (or the one in preview) first, then the stable one.
    pub versions: Vec<VersionSide>,
    /// Its analyses are asked for: the strategy names some.
    pub has_analyses: bool,
    /// The workload that holds its Pod template (`workloadRef`): its kind and its name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workload: Option<(String, String)>,
}

impl RolloutDepth {
    /// The number of the current step (from 1) and how many there are; `None` without steps.
    pub fn step(&self) -> Option<(u32, u32)> {
        match &self.plan {
            Plan::Canary { steps, done, .. } if !steps.is_empty() => {
                let count = u32::try_from(steps.len()).unwrap_or(u32::MAX);
                Some((done.saturating_add(1).min(count), count))
            }
            _ => None,
        }
    }

    /// The weight that stands for all of it: [`percent`] needs it.
    pub const fn whole(&self) -> u32 {
        match self.plan {
            Plan::Canary { max_weight, .. } => max_weight,
            Plan::BlueGreen | Plan::None => 100,
        }
    }
}

/// How an analysis, a metric or a measurement ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunPhase {
    /// It has not begun.
    #[default]
    Pending,
    /// It runs.
    Running,
    /// Yes.
    Successful,
    /// No.
    Failed,
    /// It could not measure.
    Error,
    /// Neither yes nor no.
    Inconclusive,
}

impl RunPhase {
    /// The phase from the word of the controller.
    pub fn of(text: &str) -> Self {
        match text {
            "Running" => Self::Running,
            "Successful" => Self::Successful,
            "Failed" => Self::Failed,
            "Error" => Self::Error,
            "Inconclusive" => Self::Inconclusive,
            _ => Self::Pending,
        }
    }

    /// How it goes, for a dot.
    pub const fn severity(self) -> Severity {
        match self {
            Self::Pending | Self::Running => Severity::Progressing,
            Self::Successful => Severity::Healthy,
            Self::Failed | Self::Error => Severity::Failing,
            Self::Inconclusive => Severity::Warning,
        }
    }

    /// It is over.
    pub const fn ended(self) -> bool {
        !matches!(self, Self::Pending | Self::Running)
    }
}

/// When an analysis runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "when", rename_all = "snake_case")]
pub enum RunMoment {
    /// At a step of a canary, from 1.
    Step {
        /// The step.
        step: u32,
    },
    /// During the whole canary.
    Background,
    /// Before the switch of a blue-green.
    PrePromotion,
    /// After it.
    PostPromotion,
}

/// One metric of an analysis.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RunMetric {
    /// Its name.
    pub name: String,
    /// The kind of its provider (`prometheus`, `web`, `job`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// How it goes.
    pub phase: RunPhase,
    /// What the controller says of it, or of its last measurement that did not pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// It does not decide (`dryRun`).
    #[serde(default)]
    pub dry_run: bool,
    /// How its measurements ended, the oldest first: the last ones it keeps.
    pub measurements: Vec<RunPhase>,
    /// How many were made.
    pub count: u32,
    /// How many failed.
    pub failed: u32,
    /// How many failures it allows (`failureLimit`).
    pub allowed: u32,
}

/// One analysis of the version that comes (an AnalysisRun).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnalysisRun {
    /// The name of the object.
    pub name: String,
    /// The names of its templates, from the step or the strategy that started it; its own
    /// name stands for them when they are not known.
    pub templates: Vec<String>,
    /// When it runs.
    pub moment: RunMoment,
    /// How it goes.
    pub phase: RunPhase,
    /// What the controller says of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// When it began.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<UnixMillis>,
    /// When it ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<UnixMillis>,
    /// Its metrics: the ones that did not pass first.
    pub metrics: Vec<RunMetric>,
}

/// The number and the images of one version, from its ReplicaSet.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct VersionNumber {
    /// The hash of its template.
    pub hash: String,
    /// Its number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<u64>,
    /// Its images.
    pub images: Vec<String>,
}

/// Why a read of the analyses or of the ReplicaSets gave nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunsRefused {
    /// The code.
    pub code: Code,
    /// Its parameters.
    #[serde(default)]
    pub params: Params,
}

/// What two more requests say of an open Rollout.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RolloutRuns {
    /// The numbers and the images of its versions. Empty when they could not be read: the
    /// versions are then named without a number.
    pub versions: Vec<VersionNumber>,
    /// The analyses of the version that comes, the newest first.
    pub runs: Vec<AnalysisRun>,
    /// The ones not kept.
    #[serde(default)]
    pub more: u32,
    /// The analyses could not be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<RunsRefused>,
}

impl RolloutRuns {
    /// One of them still runs: they are worth reading again.
    pub fn moves(&self) -> bool {
        self.runs.iter().any(|run| !run.phase.ended())
    }

    /// The last analysis that did not pass.
    pub fn failed(&self) -> Option<&AnalysisRun> {
        self.runs
            .iter()
            .find(|run| run.phase.severity() == Severity::Failing)
    }

    /// The number of the version `hash`.
    pub fn revision(&self, hash: &str) -> Option<u64> {
        self.versions
            .iter()
            .find(|version| version.hash == hash)?
            .revision
    }
}

/// The reads of the open Rollout, as the UI holds them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum RolloutRunsState {
    /// They are asked for.
    Reading,
    /// They are read.
    Read {
        /// What they say.
        runs: Box<RolloutRuns>,
    },
}

/// The reads of one Rollout.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RolloutRunsUpdate {
    /// The Rollout.
    pub key: ObjectKey,
    /// What was read.
    pub state: RolloutRunsState,
}

/// What to ask a Rollout: the orders of `kubectl argo rollouts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RolloutOrder {
    /// Go to the next step, or end the pause (`promote`).
    Promote,
    /// Go to the end, without the steps, the pauses and the analyses left (`promote --full`).
    PromoteFull,
    /// Give all the traffic back to the stable version (`abort`).
    Abort,
    /// Begin the steps again after an abort (`retry rollout`).
    Retry,
    /// Replace the Pods with the same version (`restart`).
    Restart,
}

impl RolloutOrder {
    /// Every order.
    pub const ALL: [Self; 5] = [
        Self::Promote,
        Self::PromoteFull,
        Self::Abort,
        Self::Retry,
        Self::Restart,
    ];

    /// It changes the `status` of the Rollout (`patch rollouts/status`), not its spec only.
    pub const fn on_status(self) -> bool {
        !matches!(self, Self::Restart)
    }
}

/// What the popup of an order says, read from the Rollout when it opens. The order leaves only
/// if a second read says the same.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RolloutFacts {
    /// The hash of the version that comes (or runs, for a restart).
    pub hash: String,
    /// Its number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<u64>,
    /// It is a canary, else a blue-green.
    pub canary: bool,
    /// No traffic router: a weight is the share of the Pods.
    pub by_pods: bool,
    /// The step now and the one after, from 1, and how many there are. The one after is
    /// `None` when all the steps are then done.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<StepChange>,
    /// The weight of the new version now and after.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<(u32, u32)>,
    /// The weight that stands for all the traffic ([`percent`]).
    #[serde(default)]
    pub max_weight: u32,
    /// The step where the Rollout then waits for a promotion again; `None`: it goes to the
    /// end by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stops_at: Option<u32>,
    /// The steps left are not run, and some of them are analyses.
    #[serde(default)]
    pub skips_analyses: bool,
    /// The active Service already sends to the new version (a blue-green after its switch).
    #[serde(default)]
    pub switched: bool,
    /// The Pods it asks for.
    pub pods: u32,
    /// How many Pods a restart replaces at a time (`maxUnavailable`, as written).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_a_time: Option<String>,
}

/// The step now and the one after.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct StepChange {
    /// The step now, from 1; `None` when it begins again after an abort.
    pub from: Option<u32>,
    /// The step after.
    pub to: Option<u32>,
    /// How many there are.
    pub count: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_current_step_is_counted_from_one_and_never_after_the_last() {
        let at = |steps: usize, done: u32| {
            RolloutDepth {
                plan: Plan::Canary {
                    steps: vec![
                        RolloutStep {
                            kind: StepKind::Scale,
                            weight: 0
                        };
                        steps
                    ],
                    done,
                    max_weight: 100,
                },
                ..RolloutDepth::default()
            }
            .step()
        };
        assert_eq!(at(8, 0), Some((1, 8)));
        assert_eq!(at(8, 4), Some((5, 8)));
        assert_eq!(at(8, 8), Some((8, 8)));
        assert_eq!(at(0, 0), None);
        assert_eq!(RolloutDepth::default().step(), None);
    }

    #[test]
    fn a_weight_is_said_in_percent_whatever_the_whole_is() {
        assert_eq!((percent(20, 100), percent(0, 100)), (20.0, 0.0));
        // `maxTrafficWeight: 1000`.
        assert_eq!((percent(250, 1_000), percent(1_000, 1_000)), (25.0, 100.0));
        assert_eq!(percent(5, 1_000), 0.5);
        assert_eq!(percent(1, 3), 33.3);
        // A whole nobody wrote is not a division by zero.
        assert_eq!(percent(20, 0), 20.0);
    }

    #[test]
    fn a_phase_that_is_not_known_is_never_healthy() {
        for (text, severity) in [
            ("Healthy", Severity::Healthy),
            ("Paused", Severity::Warning),
            ("Degraded", Severity::Failing),
            ("Progressing", Severity::Progressing),
            ("", Severity::Unknown),
            ("Later", Severity::Unknown),
        ] {
            assert_eq!(RolloutPhase::of(text).severity(), severity, "{text}");
        }
        assert_eq!(RunPhase::of("Assessing"), RunPhase::Pending);
        assert!(!RunPhase::Running.ended() && RunPhase::Inconclusive.ended());
    }
}
