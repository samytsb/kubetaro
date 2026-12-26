//! Fixture data of the ApplicationSets of Argo CD: one that cannot read its repository any
//! more, and one that updates its Applications step by step. Every name and address is
//! invented.

use std::sync::Arc;

use kd_api::application_set::{
    ApplicationSetDepth, Generator, MadeApplication, SetWhy, StepState, SyncStep,
};
use kd_api::detail::{ConditionState, DetailSummary, DetailView};
use kd_api::resources::{KindList, ResourceId};
use kd_api::rows::Severity;
use kd_api::{Kind, ObjectKey};

use super::argo_rollout::{condition, served};
use super::{MINUTE, NOW, resource_detail};
use crate::protected::fixture::live_fixture;
use crate::source::Fixture;

const DAY: i64 = 24 * 60 * MINUTE;

/// The ApplicationSet `argocd/tenants`.
pub fn application_set() -> ObjectKey {
    ObjectKey::namespaced(
        Kind::Resource(ResourceId::of("argoproj.io", "applicationsets")),
        "argocd",
        "tenants",
    )
}

/// The Application `name` it made.
pub fn made(name: &str, sync: &str, health: &str) -> MadeApplication {
    let key = ObjectKey::namespaced(
        Kind::Resource(ResourceId::of("argoproj.io", "applications")),
        "argocd",
        name,
    );
    MadeApplication {
        name: name.to_string(),
        namespace: Some("argocd".to_string()),
        key: Some(key),
        sync: Some(sync.to_string()),
        health: Some(health.to_string()),
        ..MadeApplication::default()
    }
}

/// `application` in the step `step`, where it is `state`, with the words of Argo CD.
pub fn in_step(
    application: MadeApplication,
    step: Option<u32>,
    state: StepState,
    message: &str,
) -> MadeApplication {
    MadeApplication {
        step,
        state: Some(state),
        message: Some(message.to_string()),
        ..application
    }
}

fn generators() -> Vec<Generator> {
    vec![Generator {
        kind: "git".to_string(),
        source: Some("https://git.example.com/platform/tenants.git".to_string()),
        revision: Some("main".to_string()),
        paths: vec!["tenants/*".to_string()],
        ..Generator::default()
    }]
}

/// The one that cannot read its repository: its four Applications stay as they were.
pub fn failing() -> ApplicationSetDepth {
    ApplicationSetDepth {
        why: Some(SetWhy::Generator),
        reason: Some("ApplicationGenerationFromParamsError".to_string()),
        message: Some(
            "error generating params from git: failed to list refs for \
             https://git.example.com/platform/tenants.git: authentication required"
                .to_string(),
        ),
        since: Some(NOW - 41 * MINUTE),
        generators: generators(),
        applications: vec![
            made("tenant-nova", "Synced", "Degraded"),
            made("tenant-atlas", "OutOfSync", "Healthy"),
            made("tenant-boreal", "Synced", "Healthy"),
            made("tenant-cassis", "Synced", "Healthy"),
        ],
        listed: true,
        project: Some("tenants".to_string()),
        policy: Some("sync".to_string()),
        ..ApplicationSetDepth::default()
    }
}

/// The one whose step 2 waits for its step 1; one Application is in no step.
pub fn by_steps() -> ApplicationSetDepth {
    let moved = "Application resource became Progressing, updating status from Pending to \
                 Progressing.";
    let done = "Application resource became Healthy, updating status from Progressing to Healthy.";
    let waits = "Application has pending changes, setting status to Waiting.";
    ApplicationSetDepth {
        why: Some(SetWhy::Waiting),
        reason: Some("ApplicationSetModified".to_string()),
        message: Some("ApplicationSet is performing rollout of step 1".to_string()),
        since: Some(NOW - 9 * MINUTE),
        generators: generators(),
        applications: vec![
            in_step(
                made("tenant-nova", "Synced", "Progressing"),
                Some(1),
                StepState::Progressing,
                moved,
            ),
            in_step(
                made("tenant-atlas", "Synced", "Healthy"),
                Some(1),
                StepState::Healthy,
                done,
            ),
            in_step(
                made("tenant-boreal", "OutOfSync", "Healthy"),
                Some(2),
                StepState::Waiting,
                waits,
            ),
            in_step(
                made("tenant-cassis", "OutOfSync", "Healthy"),
                Some(2),
                StepState::Waiting,
                waits,
            ),
            in_step(
                made("tenant-dune", "OutOfSync", "Healthy"),
                None,
                StepState::Waiting,
                waits,
            ),
        ],
        listed: true,
        steps: vec![
            SyncStep {
                labels: vec!["env in (staging)".to_string()],
                at_a_time: None,
            },
            SyncStep {
                labels: vec!["env in (prod)".to_string()],
                at_a_time: Some("1".to_string()),
            },
        ],
        project: Some("tenants".to_string()),
        ..ApplicationSetDepth::default()
    }
}

/// The detail of the ApplicationSet with `depth`.
pub fn detail(depth: ApplicationSetDepth) -> DetailView {
    let mut view = resource_detail(application_set(), Vec::new(), None);
    view.metadata.created_at = NOW - 212 * DAY;
    if let DetailSummary::Resource(summary) = &mut view.summary {
        summary.kind_name = "ApplicationSet".to_string();
        summary.api_version = "argoproj.io/v1alpha1".to_string();
        let fails = depth.why.is_some_and(SetWhy::fails);
        let reason = depth.reason.as_deref().unwrap_or("ApplicationSetUpToDate");
        let holds = |yes: bool| {
            if yes {
                ConditionState::True
            } else {
                ConditionState::False
            }
        };
        summary.severity = if fails {
            Severity::Failing
        } else {
            Severity::Progressing
        };
        summary.conditions = vec![
            condition("ErrorOccurred", holds(fails), reason, 41),
            condition(
                "ParametersGenerated",
                holds(!fails),
                "ParametersGenerated",
                41,
            ),
            condition("ResourcesUpToDate", holds(!fails), reason, 41),
        ];
        if depth.why == Some(SetWhy::Waiting) {
            let moves = condition("RolloutProgressing", ConditionState::True, reason, 9);
            summary.conditions.push(moves);
        }
        summary.application_set = Some(Box::new(depth));
    }
    view
}

/// The live host that holds the detail of the ApplicationSet with `depth`. Its cluster serves
/// the kinds of Argo CD.
pub fn fixture(depth: ApplicationSetDepth) -> Fixture {
    let mut fixture = live_fixture(detail(depth));
    fixture.kinds = Arc::new(KindList {
        kinds: vec![
            served("Application", "applications"),
            served("ApplicationSet", "applicationsets"),
        ],
        ..KindList::default()
    });
    fixture
}
