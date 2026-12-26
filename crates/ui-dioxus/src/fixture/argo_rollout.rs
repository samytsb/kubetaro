//! Fixture data of the Rollouts of Argo Rollouts: a canary of eight steps that waits, the same
//! one aborted by an analysis, and a blue-green in preview. Every name, image and hash is
//! invented.

use std::sync::Arc;

use kd_api::argo_rollout::{
    AnalysisRun, Plan, ROLLOUTS, RolloutDepth, RolloutFacts, RolloutOrder, RolloutPhase,
    RolloutPod, RolloutRuns, RolloutRunsState, RolloutStep, RunMetric, RunMoment, RunPhase,
    StepChange, StepKind, VersionNumber, VersionRole, VersionSide, Why,
};
use kd_api::detail::{ConditionState, ConditionView, DetailSummary, DetailView};
use kd_api::protected::{ConfirmationRequest, ProtectedAction};
use kd_api::resources::{KindCategory, KindList, ResourceId, ResourceKind};
use kd_api::rows::Severity;
use kd_api::{Kind, ObjectKey};

use super::{MINUTE, NOW, resource_detail, summary_field};
use crate::argo_rollout::RunsData;
use crate::protected::fixture::{live_fixture, write_confirmation};
use crate::source::Fixture;

const DAY: i64 = 24 * 60 * MINUTE;

/// The hash of the version that comes.
pub const NEW: &str = "7c9d5b6f48";

/// The hash of the stable version.
pub const STABLE: &str = "6d8f4c7b95";

/// The images of the canary, without their tag.
const IMAGE: &str = "registry.example.com/shop/checkout-api";

/// A kind of the group `argoproj.io` the cluster of the fixtures serves.
pub(super) fn served(name: &str, plural: &str) -> ResourceKind {
    let id = ResourceId::of("argoproj.io", plural);
    ResourceKind {
        id,
        kind: Kind::Resource(id),
        name: name.to_string(),
        group: "argoproj.io".to_string(),
        version: "v1alpha1".to_string(),
        plural: plural.to_string(),
        namespaced: true,
        can_list: true,
        can_watch: true,
        category: KindCategory::Custom,
        dedicated_page: false,
    }
}

/// A condition of a detail, `minutes` old.
pub(super) fn condition(
    condition_type: &str,
    status: ConditionState,
    reason: &str,
    minutes: i64,
) -> ConditionView {
    ConditionView {
        condition_type: condition_type.to_string(),
        status,
        reason: Some(reason.to_string()),
        message: None,
        last_transition_at: Some(NOW - minutes * MINUTE),
    }
}

/// The Rollout `checkout/checkout-api`.
pub fn rollout() -> ObjectKey {
    ObjectKey::namespaced(
        Kind::Resource(ResourceId::of("argoproj.io", ROLLOUTS)),
        "checkout",
        "checkout-api",
    )
}

/// The eight steps of the canary.
pub fn steps() -> Vec<RolloutStep> {
    let analysis = |names: &[&str]| StepKind::Analysis {
        templates: names.iter().map(ToString::to_string).collect(),
    };
    let pause = |seconds: Option<u64>| StepKind::Pause { seconds };
    [
        (StepKind::Weight { weight: 5 }, 5),
        (pause(Some(300)), 5),
        (analysis(&["success-rate"]), 5),
        (StepKind::Weight { weight: 20 }, 20),
        (pause(None), 20),
        (StepKind::Weight { weight: 50 }, 50),
        (analysis(&["success-rate", "latency"]), 50),
        (pause(Some(600)), 50),
    ]
    .map(|(kind, weight)| RolloutStep { kind, weight })
    .to_vec()
}

/// A version with `ready` Pods ready of `count`.
pub fn side(role: VersionRole, hash: &str, image: &str, count: u32, ready: u32) -> VersionSide {
    let pods = (0..count)
        .map(|index| {
            let up = index < ready;
            RolloutPod {
                name: format!("{hash}-{index}"),
                severity: if up {
                    Severity::Healthy
                } else {
                    Severity::Progressing
                },
                ready: up,
            }
        })
        .collect();
    VersionSide {
        role,
        hash: hash.to_string(),
        weight: None,
        images: vec![image.to_string()],
        pods,
        pod_count: count,
        ready,
    }
}

/// The canary that waits at its step 5 for a promotion.
pub fn canary() -> RolloutDepth {
    let mut new = side(VersionRole::New, NEW, &format!("{IMAGE}:2.15.0"), 2, 2);
    new.weight = Some(20);
    let mut stable = side(
        VersionRole::Stable,
        STABLE,
        &format!("{IMAGE}:2.14.3"),
        8,
        8,
    );
    stable.weight = Some(80);
    RolloutDepth {
        phase: RolloutPhase::Paused,
        why: Some(Why::StepPause {
            step: 5,
            until: None,
        }),
        since: Some(NOW - 12 * MINUTE),
        message: Some("CanaryPauseStep".to_string()),
        plan: Plan::Canary {
            steps: steps(),
            done: 4,
            max_weight: 100,
        },
        in_progress: true,
        revision: Some(13),
        wanted: Some(20),
        actual: Some(20),
        by_pods: false,
        router: Some("nginx".to_string()),
        versions: vec![new, stable],
        has_analyses: true,
        workload: Some(("Deployment".to_string(), "checkout-api".to_string())),
    }
}

/// The same canary, aborted at its step 7 by an analysis.
pub fn aborted() -> RolloutDepth {
    let mut depth = canary();
    depth.phase = RolloutPhase::Degraded;
    depth.why = Some(Why::Aborted { by_analysis: true });
    depth.since = Some(NOW - 26 * MINUTE);
    depth.message = Some(
        "RolloutAborted: Rollout aborted update to revision 13: Step-based analysis phase \
         error/failed: Metric \"success-rate\" assessed Failed due to failed (3) > failureLimit \
         (2)"
        .to_string(),
    );
    if let Plan::Canary { done, .. } = &mut depth.plan {
        *done = 0;
    }
    depth.wanted = Some(0);
    depth.actual = Some(0);
    depth.versions = vec![
        side(VersionRole::New, NEW, &format!("{IMAGE}:2.15.0"), 0, 0),
        side(
            VersionRole::Stable,
            STABLE,
            &format!("{IMAGE}:2.14.3"),
            10,
            10,
        ),
    ];
    depth.versions[0].weight = Some(0);
    depth.versions[1].weight = Some(100);
    depth
}

/// The blue-green whose new version waits in preview.
pub fn blue_green() -> RolloutDepth {
    let mut preview = side(VersionRole::Preview, NEW, &format!("{IMAGE}:2.15.0"), 4, 4);
    preview.weight = Some(0);
    let mut active = side(
        VersionRole::Active,
        STABLE,
        &format!("{IMAGE}:2.14.3"),
        4,
        4,
    );
    active.weight = Some(100);
    RolloutDepth {
        phase: RolloutPhase::Paused,
        why: Some(Why::PreviewPause { until: None }),
        since: Some(NOW - 4 * MINUTE),
        message: Some("BlueGreenPause".to_string()),
        plan: Plan::BlueGreen,
        in_progress: true,
        revision: Some(8),
        versions: vec![preview, active],
        has_analyses: true,
        ..RolloutDepth::default()
    }
}

/// The canary once its version is the stable one.
pub fn healthy() -> RolloutDepth {
    let mut stable = side(VersionRole::Stable, NEW, &format!("{IMAGE}:2.15.0"), 10, 10);
    stable.weight = Some(100);
    RolloutDepth {
        phase: RolloutPhase::Healthy,
        why: None,
        since: None,
        message: None,
        plan: Plan::Canary {
            steps: steps(),
            done: 8,
            max_weight: 100,
        },
        in_progress: false,
        wanted: Some(100),
        actual: Some(100),
        versions: vec![stable],
        ..canary()
    }
}

/// A metric read from Prometheus whose measurements ended as `measurements`.
pub fn metric(
    name: &str,
    phase: RunPhase,
    measurements: &[RunPhase],
    message: Option<&str>,
) -> RunMetric {
    let failed = measurements
        .iter()
        .filter(|phase| **phase == RunPhase::Failed)
        .count();
    let number = |count: usize| u32::try_from(count).unwrap_or(u32::MAX);
    RunMetric {
        name: name.to_string(),
        provider: Some("prometheus".to_string()),
        phase,
        message: message.map(str::to_string),
        dry_run: false,
        measurements: measurements.to_vec(),
        count: number(measurements.len()),
        failed: number(failed),
        allowed: 2,
    }
}

/// An analysis that began `began` minutes ago and took `took`, or still runs.
fn run(
    name: &str,
    template: &str,
    moment: RunMoment,
    phase: RunPhase,
    (began, took): (i64, Option<i64>),
    metrics: Vec<RunMetric>,
) -> AnalysisRun {
    let started = NOW - began * MINUTE;
    AnalysisRun {
        name: name.to_string(),
        templates: vec![template.to_string()],
        moment,
        phase,
        message: None,
        started_at: Some(started),
        ended_at: took.map(|took| started + took * MINUTE),
        metrics,
    }
}

/// The numbers of the versions `new` and `stable`.
fn versions(new: u64, stable: u64) -> Vec<VersionNumber> {
    [(NEW, new), (STABLE, stable)]
        .map(|(hash, revision)| VersionNumber {
            hash: hash.to_string(),
            revision: Some(revision),
            images: Vec::new(),
        })
        .to_vec()
}

const YES: RunPhase = RunPhase::Successful;
const NO: RunPhase = RunPhase::Failed;

/// The analyses of [`canary`]: one passed, one runs during the whole canary.
pub fn canary_runs() -> RolloutRuns {
    RolloutRuns {
        versions: versions(13, 12),
        runs: vec![
            run(
                "checkout-api-7c9d5b6f48-13",
                "error-budget",
                RunMoment::Background,
                RunPhase::Running,
                (35, None),
                vec![metric("error-budget", RunPhase::Running, &[YES; 7], None)],
            ),
            run(
                "checkout-api-7c9d5b6f48-13-2",
                "success-rate",
                RunMoment::Step { step: 3 },
                YES,
                (23, Some(5)),
                vec![metric("success-rate", YES, &[YES; 5], None)],
            ),
        ],
        more: 0,
        refused: None,
    }
}

/// The analyses of [`aborted`]: the one of the step 7 failed.
pub fn aborted_runs() -> RolloutRuns {
    let failed = run(
        "checkout-api-7c9d5b6f48-13-6",
        "success-rate",
        RunMoment::Step { step: 7 },
        NO,
        (31, Some(5)),
        vec![
            metric(
                "success-rate",
                NO,
                &[YES, NO, YES, NO, NO],
                Some(
                    "Metric \"success-rate\" assessed Failed due to failed (3) > failureLimit (2)",
                ),
            ),
            metric("latency", YES, &[YES; 5], None),
        ],
    );
    let passed = run(
        "checkout-api-7c9d5b6f48-13-2",
        "success-rate",
        RunMoment::Step { step: 3 },
        YES,
        (57, Some(5)),
        vec![metric("success-rate", YES, &[YES; 5], None)],
    );
    RolloutRuns {
        versions: versions(13, 12),
        runs: vec![failed, passed],
        more: 0,
        refused: None,
    }
}

/// The analysis of [`blue_green`], before its promotion.
pub fn blue_green_runs() -> RolloutRuns {
    RolloutRuns {
        versions: versions(8, 7),
        runs: vec![run(
            "checkout-api-7c9d5b6f48-8-pre",
            "smoke-tests",
            RunMoment::PrePromotion,
            YES,
            (6, Some(2)),
            vec![RunMetric {
                provider: Some("job".to_string()),
                ..metric("smoke-tests", YES, &[YES], None)
            }],
        )],
        more: 0,
        refused: None,
    }
}

/// The detail of the Rollout, which stands at `depth`.
pub fn detail(depth: RolloutDepth) -> DetailView {
    let mut view = resource_detail(
        rollout(),
        vec![
            summary_field("Ready", "10/10"),
            summary_field("Up-to-date", "2"),
        ],
        None,
    );
    view.metadata.created_at = NOW - 41 * DAY;
    if let DetailSummary::Resource(summary) = &mut view.summary {
        summary.kind_name = "Rollout".to_string();
        summary.api_version = "argoproj.io/v1alpha1".to_string();
        summary.severity = depth.phase.severity();
        if depth.phase == RolloutPhase::Paused {
            let (yes, no) = (ConditionState::True, ConditionState::False);
            summary.conditions = vec![
                condition("Available", yes.clone(), "AvailableReason", 41 * 24 * 60),
                condition("Completed", no.clone(), "RolloutCompleted", 35),
                condition("Healthy", no, "RolloutHealthy", 35),
                condition("Paused", yes, "RolloutPaused", 12),
            ];
        }
        summary.rollout = Some(Box::new(depth));
    }
    view
}

/// The live host that holds the detail of the Rollout at `depth`, and its analyses when they
/// were read. Its cluster serves the Rollouts.
pub fn fixture(depth: RolloutDepth, runs: Option<RolloutRuns>) -> Fixture {
    let mut fixture = live_fixture(detail(depth));
    fixture.kinds = Arc::new(KindList {
        kinds: vec![served("Rollout", ROLLOUTS)],
        ..KindList::default()
    });
    fixture.data.rollout_runs = runs.map(|runs| RunsData {
        rollout: rollout(),
        state: RolloutRunsState::Read {
            runs: Box::new(runs),
        },
    });
    fixture
}

/// The popup of `order` on the canary; `facts`: what the host read of it, `None` while it
/// reads.
pub fn order_confirmation(
    request: u64,
    order: RolloutOrder,
    facts: Option<RolloutFacts>,
) -> ConfirmationRequest {
    let action = ProtectedAction::OrderRollout {
        object: rollout(),
        order,
    };
    let mut confirmation = write_confirmation(request, action, "Rollout", Vec::new());
    if let Some(write) = confirmation.write.as_mut() {
        write.rollout = facts.map(Box::new);
    }
    confirmation
}

/// What the host reads of [`canary`] for its promotion by one step.
pub fn promote_facts() -> RolloutFacts {
    RolloutFacts {
        hash: NEW.to_string(),
        revision: Some(13),
        canary: true,
        by_pods: false,
        step: Some(StepChange {
            from: Some(5),
            to: Some(6),
            count: 8,
        }),
        weight: Some((20, 50)),
        max_weight: 100,
        stops_at: None,
        skips_analyses: false,
        switched: false,
        pods: 10,
        at_a_time: None,
    }
}
