//! Fixture data of the changes of a Helm release: its upgrade edited then simulated, its roll
//! back, and one that runs or ended. Every release, address and value is invented.
//!
//! The handle of the releases ([`crate::source::Fixture::releases`]) is drawn by the test that
//! wants a popup or a change that runs: `ReleaseChanges::draw_view`,
//! `ReleaseChanges::draw_operation`.

use std::sync::Arc;

use kd_api::ObjectKey;
use kd_api::edit::{EditChange, EditChangeKind};
use kd_api::helm::{ReleaseChart, ReleaseObject};
use kd_api::helm_change::{
    ChangeGoal, ChangeHook, ChangeReview, ChangeStep, ChangeView, ChartVersion, ChartVersions,
    KeptChart, ObjectChange, OperationState, ReleaseOperation, UpgradeBase,
};
use kd_api::protected::ProtectedAction;
use kd_api::secret_values::{RevealedEncoding, RevealedValue};

use super::NOW;
use super::helm::{WITNESS, detail_over_list, release};
use crate::protected::fixture::value;
use crate::release_changes::{ChangeUi, Wanted};
use crate::source::Fixture;
use crate::state::UiState;

/// The number of the change drawn.
pub const CHANGE: u64 = 7;

/// The latest revision of [`release`].
pub const LATEST: u32 = 14;

/// The values the user gave for the revision [`LATEST`].
pub fn values() -> String {
    format!(
        "database:\n  host: orders.db.example.com\n  password: {WITNESS}\nimage:\n  tag: \
         \"2026.12.3\"\nreplicas: 4\nresources:\n  limits:\n    memory: 512Mi\n  requests:\n    \
         cpu: 250m\n    memory: 384Mi\n"
    )
}

/// What `helm` says, as its error output.
pub fn said(text: &str) -> RevealedValue {
    value(RevealedEncoding::Text, text)
}

fn chart(version: &str, app: &str) -> ReleaseChart {
    ReleaseChart {
        name: "web-service".to_string(),
        version: version.to_string(),
        app_version: Some(app.to_string()),
    }
}

/// What the editor of an upgrade starts from; `kept`: whether its chart can be used again.
pub fn base(kept: KeptChart) -> UpgradeBase {
    UpgradeBase {
        chart: chart("4.2.1", "2026.12.3"),
        kept,
        values: said(&values()),
    }
}

fn field(path: &str, before: Option<&str>, after: Option<&str>) -> EditChange {
    EditChange {
        path: path.to_string(),
        kind: match (before, after) {
            (None, _) => EditChangeKind::Added,
            (_, None) => EditChangeKind::Removed,
            _ => EditChangeKind::Changed,
        },
        before: before.map(str::to_string),
        after: after.map(str::to_string),
        masked: false,
    }
}

fn masked(path: &str) -> EditChange {
    EditChange {
        path: path.to_string(),
        kind: EditChangeKind::Changed,
        before: None,
        after: None,
        masked: true,
    }
}

fn object(
    api_version: &str,
    kind: &str,
    name: &str,
    change: EditChangeKind,
    fields: Vec<EditChange>,
) -> ObjectChange {
    ObjectChange {
        object: ReleaseObject {
            api_version: api_version.to_string(),
            kind: kind.to_string(),
            namespace: None,
            name: name.to_string(),
        },
        kind: change,
        fields,
        more_fields: 0,
    }
}

/// The upgrade to the version 4.3.0 of the chart, with two values changed.
pub fn upgrade_review() -> ChangeReview {
    use EditChangeKind::{Added, Changed, Removed};
    ChangeReview {
        chart_before: chart("4.2.1", "2026.12.3"),
        chart_after: chart("4.3.0", "2026.12.4"),
        objects: vec![
            object(
                "apps/v1",
                "Deployment",
                "checkout-api",
                Changed,
                vec![
                    field("spec.replicas", Some("4"), Some("6")),
                    field(
                        "spec.template.spec.containers[web].image",
                        Some("registry.example.io/checkout/api:2026.12.3"),
                        Some("registry.example.io/checkout/api:2026.12.4"),
                    ),
                    field(
                        "spec.template.spec.containers[web].readinessProbe.timeoutSeconds",
                        None,
                        Some("3"),
                    ),
                ],
            ),
            object(
                "v1",
                "Secret",
                "checkout-api-db",
                Changed,
                vec![masked("data.password")],
            ),
            object(
                "v1",
                "ConfigMap",
                "checkout-api-config",
                Changed,
                vec![field("data.LOG_LEVEL", Some("info"), Some("warn"))],
            ),
            object(
                "networking.k8s.io/v1",
                "NetworkPolicy",
                "checkout-api",
                Added,
                Vec::new(),
            ),
            object(
                "policy/v1",
                "PodDisruptionBudget",
                "checkout-api-legacy",
                Removed,
                Vec::new(),
            ),
        ],
        more_objects: 0,
        same_objects: 2,
        values: vec![
            field("image.tag", Some("2026.12.3"), Some("2026.12.4")),
            field("replicas", Some("4"), Some("6")),
        ],
        more_values: 0,
        hooks: vec![ChangeHook {
            kind: "Job".to_string(),
            name: "checkout-api-migrate".to_string(),
            before: true,
        }],
        flux: false,
    }
}

/// The roll back to the revision 12.
pub fn rollback_review() -> ChangeReview {
    use EditChangeKind::{Added, Changed};
    ChangeReview {
        chart_before: chart("4.2.1", "2026.12.3"),
        chart_after: chart("4.1.3", "2026.11.9"),
        objects: vec![
            object(
                "apps/v1",
                "Deployment",
                "checkout-api",
                Changed,
                vec![
                    field("spec.replicas", Some("4"), Some("3")),
                    field(
                        "spec.template.spec.containers[web].image",
                        Some("registry.example.io/checkout/api:2026.12.3"),
                        Some("registry.example.io/checkout/api:2026.11.9"),
                    ),
                ],
            ),
            object(
                "v1",
                "ConfigMap",
                "checkout-api-config",
                Changed,
                vec![field("data.LOG_LEVEL", Some("info"), Some("debug"))],
            ),
            object(
                "batch/v1",
                "CronJob",
                "checkout-api-cleanup",
                Added,
                Vec::new(),
            ),
        ],
        more_objects: 0,
        same_objects: 4,
        values: vec![
            masked("database.password"),
            field("image.tag", Some("2026.12.3"), Some("2026.11.9")),
            field("replicas", Some("4"), Some("3")),
        ],
        more_values: 0,
        hooks: Vec::new(),
        flux: false,
    }
}

/// The change [`CHANGE`] of [`release`] at `step`.
pub fn view(goal: ChangeGoal, step: ChangeStep, kept: KeptChart) -> ChangeView {
    ChangeView {
        id: CHANGE,
        release: release(),
        from: LATEST,
        goal,
        base: (goal == ChangeGoal::Upgrade).then(|| Arc::new(base(kept))),
        step,
    }
}

/// An upgrade at `step`.
pub fn upgrade(step: ChangeStep) -> ChangeView {
    view(ChangeGoal::Upgrade, step, KeptChart::Whole)
}

/// A roll back to the revision 12 at `step`.
pub fn rollback(step: ChangeStep) -> ChangeView {
    view(ChangeGoal::Rollback { to: 12 }, step, KeptChart::Whole)
}

/// The versions of the chart in the repositories of `helm`.
pub fn versions() -> ChartVersions {
    let version = |version: &str, app: &str| ChartVersion {
        chart: "example/web-service".to_string(),
        version: version.to_string(),
        app_version: Some(app.to_string()),
    };
    ChartVersions {
        reads: false,
        found: Some(Arc::from([
            version("4.4.0", "2026.12.5"),
            version("4.3.0", "2026.12.4"),
            version("4.2.1", "2026.12.3"),
            version("4.2.0", "2026.11.9"),
            version("4.1.3", "2026.10.2"),
        ])),
        problem: None,
    }
}

/// The detail of [`release`] with `view` in the place of its Overview, after `edit`.
pub fn page(view: ChangeView, edit: impl FnOnce(&mut ChangeUi)) -> (Fixture, UiState) {
    let (fixture, mut ui) = detail_over_list(None);
    let wanted = match view.goal {
        ChangeGoal::Upgrade => Wanted::Upgrade,
        ChangeGoal::Rollback { to } => Wanted::Rollback { to: Some(to) },
    };
    let mut change = ChangeUi::drawn(wanted, view);
    edit(&mut change);
    if let Some(detail) = ui.detail.as_mut() {
        detail.release.change = Some(change);
    }
    (fixture, ui)
}

/// A change of [`release`] in `state`, started 24 seconds ago.
pub fn operation(goal: ChangeGoal, state: OperationState) -> ReleaseOperation {
    ReleaseOperation {
        id: CHANGE,
        release: release(),
        goal,
        from: LATEST,
        to: LATEST + 1,
        started_at: NOW - 24_000,
        state,
    }
}

/// The protected action of the popup of `goal`.
pub fn action(goal: ChangeGoal, revert: bool) -> ProtectedAction {
    let release: ObjectKey = release();
    match goal {
        ChangeGoal::Upgrade => ProtectedAction::UpgradeRelease {
            release,
            change: CHANGE,
            revert,
        },
        ChangeGoal::Rollback { to } => ProtectedAction::RollBackRelease {
            release,
            change: CHANGE,
            revision: to,
        },
    }
}
