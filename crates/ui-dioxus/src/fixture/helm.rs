//! Fixture data of the releases of Helm: their list, the detail of one, and the content of
//! a revision. Every release, address and value is invented.

use std::sync::Arc;

use kd_api::detail::{DetailSummary, DetailTab, DetailView};
use kd_api::helm::{
    GROUP, KIND_NAME, RELEASES, ReleaseChart, ReleaseContent, ReleaseObject, ReleaseRevision,
    ReleaseSummary, VERSION, columns, release_key, releases,
};
use kd_api::resources::{
    CellValue, ColumnDef, ColumnType, GenericRow, KindCategory, KindMode, KindView, ResourceId,
    ResourceKind,
};
use kd_api::rows::Severity;
use kd_api::secret_values::RevealedEncoding;
use kd_api::{Kind, ObjectKey};

use super::{DAY, HOUR, NOW, detail_ui, resource_detail, screen_two};
use crate::helm::{ReleaseData, ReleaseState};
use crate::protected::fixture::value;
use crate::source::Fixture;
use crate::state::{Screen, UiState};

/// An invented value a user set, which must never reach a log.
pub const WITNESS: &str = "kd-fake-helm-password";

/// The release of [`detail`].
pub fn release() -> ObjectKey {
    release_key("checkout", "checkout-api")
}

fn kind(id: ResourceId, group: &str, version: &str, plural: &str, name: &str) -> ResourceKind {
    ResourceKind {
        id,
        kind: Kind::Resource(id),
        name: name.to_string(),
        group: group.to_string(),
        version: version.to_string(),
        plural: plural.to_string(),
        namespaced: true,
        can_list: true,
        can_watch: true,
        category: if group == GROUP {
            KindCategory::Helm
        } else {
            KindCategory::Workloads
        },
        dedicated_page: false,
    }
}

/// Serves the releases, and the kinds the objects of [`content`] open.
fn serve(fixture: &mut Fixture) {
    let mut kinds = (*fixture.kinds).clone();
    for added in [
        kind(releases(), GROUP, VERSION, RELEASES, KIND_NAME),
        kind(
            ResourceId::of("apps", "deployments"),
            "apps",
            "v1",
            "deployments",
            "Deployment",
        ),
        kind(
            ResourceId::of("", "services"),
            "",
            "v1",
            "services",
            "Service",
        ),
    ] {
        if kinds.get(added.id).is_none() {
            kinds.kinds.push(added);
        }
    }
    fixture.kinds = Arc::new(kinds);
}

/// The list of the releases: `rows` are the namespace, the name, the status, the revision,
/// its age and its severity.
fn list_of(rows: &[(&str, &str, &str, u32, i64, Severity)]) -> (Fixture, UiState) {
    let mut fixture = screen_two();
    serve(&mut fixture);
    let mut view = KindView::closed();
    view.kind = Some(releases());
    view.mode = KindMode::Watching;
    view.columns = [
        (columns::NAME, ColumnType::String),
        (columns::STATUS, ColumnType::String),
        (columns::REVISION, ColumnType::Integer),
        (columns::UPDATED, ColumnType::Date),
    ]
    .map(|(name, column_type)| ColumnDef {
        name: name.to_string(),
        column_type,
        format: String::new(),
        priority: 0,
    })
    .to_vec();
    view.primary_columns = view.columns.len();
    view.table.context_gen = 1;
    view.table.view_gen = 1;
    view.table.unfiltered_count = u32::try_from(rows.len()).unwrap_or_default();
    for (namespace, name, status, revision, age, severity) in rows {
        let cells = vec![
            CellValue::Text((*name).to_string()),
            CellValue::Text((*status).to_string()),
            CellValue::Integer(i64::from(*revision)),
            CellValue::Date(NOW - age),
        ];
        view.table.rows.push_back_mut(GenericRow {
            key: release_key(namespace, name),
            uid: None,
            resource_version: Some(format!("{revision}")),
            primary_cells: 4,
            cells,
            created_at: None,
            deleting_at: None,
            severity: *severity,
            marks: Default::default(),
            labels: Vec::new(),
            owners: Vec::new(),
            volume: None,
            meters: Default::default(),
            deleted: false,
        });
    }
    fixture.kind_view = Arc::new(view);
    let ui = UiState {
        screen: Screen::Kind(releases()),
        ..UiState::default()
    };
    (fixture, ui)
}

/// The releases of a cluster: most are fine, one failed, one has been upgrading for long.
pub fn list() -> (Fixture, UiState) {
    use Severity::{Failing, Healthy, Warning};
    // As the host sorts them: what needs attention first.
    list_of(&[
        ("monitoring", "grafana", "failed", 27, 41 * 60_000, Failing),
        (
            "payments",
            "ledger",
            "pending-upgrade",
            8,
            2 * HOUR,
            Warning,
        ),
        (
            "checkout",
            "checkout-api",
            "deployed",
            14,
            3 * HOUR,
            Healthy,
        ),
        ("data", "clickhouse", "deployed", 5, 21 * DAY, Healthy),
        ("ingress", "edge-router", "deployed", 9, 6 * DAY, Healthy),
        (
            "monitoring",
            "kube-prometheus",
            "deployed",
            31,
            9 * DAY,
            Healthy,
        ),
        ("search", "opensearch", "deployed", 3, 64 * DAY, Healthy),
    ])
}

/// A cluster without any release.
pub fn empty() -> (Fixture, UiState) {
    list_of(&[])
}

/// The history of [`release`].
pub fn summary() -> ReleaseSummary {
    let revision = |revision: u32, status: &str, age: i64| ReleaseRevision {
        revision,
        status: status.to_string(),
        updated_at: Some(NOW - age),
    };
    ReleaseSummary {
        history: vec![
            revision(14, "deployed", 3 * HOUR),
            revision(13, "failed", 4 * HOUR),
            revision(12, "superseded", 2 * DAY),
            revision(11, "superseded", 9 * DAY),
            revision(10, "superseded", 23 * DAY),
        ],
        more: 0,
    }
}

/// The detail of [`release`].
pub fn detail() -> DetailView {
    let mut detail = resource_detail(release(), Vec::new(), None);
    if let DetailSummary::Resource(shown) = &mut detail.summary {
        shown.kind_name = KIND_NAME.to_string();
        shown.api_version = format!("{GROUP}/{VERSION}");
        shown.release = Some(Box::new(summary()));
    }
    detail
}

/// The detail of [`release`] open over its list, its content in `state`.
pub fn detail_over_list(state: Option<(u32, ReleaseState)>) -> (Fixture, UiState) {
    let (mut fixture, mut ui) = list();
    fixture.data.detail = Some(Box::new(detail()));
    fixture.data.release = state.map(|(revision, state)| ReleaseData {
        release: release(),
        revision,
        state,
    });
    ui.detail = detail_ui(release(), DetailTab::Overview).detail;
    (fixture, ui)
}

/// The content of the last revision of [`release`].
pub fn content() -> ReleaseContent {
    let text = |text: &str| Some(value(RevealedEncoding::Text, text));
    let object =
        |api_version: &str, kind: &str, namespace: Option<&str>, name: &str| ReleaseObject {
            api_version: api_version.to_string(),
            kind: kind.to_string(),
            namespace: namespace.map(str::to_string),
            name: name.to_string(),
        };
    ReleaseContent {
        chart: Some(ReleaseChart {
            name: "web-service".to_string(),
            version: "4.2.1".to_string(),
            app_version: Some("2026.12.3".to_string()),
        }),
        description: text("Upgrade complete"),
        notes: text(
            "checkout-api is up.\n\nIt answers on http://checkout-api.checkout.svc:8080\n\
             Follow it with: kubectl -n checkout rollout status deployment/checkout-api",
        ),
        user_values: text(&format!(
            "database:\n  host: orders.db.example.com\n  password: {WITNESS}\n\
             image:\n  tag: \"2026.12.3\"\nreplicas: 4\nresources:\n  limits:\n    \
             memory: 512Mi\n  requests:\n    cpu: 250m\n    memory: 384Mi\n"
        )),
        all_values: text(&format!(
            "autoscaling:\n  enabled: false\ndatabase:\n  host: orders.db.example.com\n  \
             password: {WITNESS}\n  port: 5432\nimage:\n  repository: registry.example.com/web\n  \
             tag: \"2026.12.3\"\nreplicas: 4\nservice:\n  port: 8080\n"
        )),
        objects: vec![
            object("v1", "ServiceAccount", None, "checkout-api"),
            object("v1", "Secret", None, "checkout-api-db"),
            object("v1", "Service", None, "checkout-api"),
            object("apps/v1", "Deployment", None, "checkout-api"),
            object(
                "example.com/v1",
                "Widget",
                Some("shared"),
                "checkout-banner",
            ),
        ],
        more_objects: 0,
    }
}
