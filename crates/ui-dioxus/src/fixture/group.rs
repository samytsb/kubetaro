//! Fixture data of the checked rows and of a group action (V10, L8): three lists with rows
//! checked, and the popup of a group at each step.

use std::sync::Arc;
use std::time::Instant;

use kd_api::codes::param;
use kd_api::group::{
    GroupAction, GroupConfirmation, GroupEnd, GroupNote, GroupObject, GroupProgress, GroupReason,
    GroupReport, NamespaceCount, OwnerCount,
};
use kd_api::resources::{
    CellValue, ColumnDef, ColumnType, GenericRow, KindCategory, KindList, KindView, ResourceId,
    ResourceKind,
};
use kd_api::rows::Severity;
use kd_api::view::{TableChecks, TableId};
use kd_api::{Code, Kind, ObjectKey, Params};

use super::{DAY, HOUR, LONG_POD_NAME, NOW, screen_two};
use crate::group::GroupStep;
use crate::protected::fixture::{CONTEXT, IDENTITY};
use crate::protected::reconcile_popup;
use crate::source::Fixture;
use crate::state::{CLICK_GUARD, Clock, Screen, UiState};

/// The Pods checked in [`pods`]: five rows, in the order of the list.
pub fn checked_pods() -> Vec<ObjectKey> {
    [
        ("data", "etl-loader-6b9c7d4f8-v5k2s"),
        ("ingest", LONG_POD_NAME),
        ("payments", "payments-webhook-84f5c9-h7k3n"),
        ("batch", "report-gen-28841130-7xk2p"),
        ("search", "opensearch-data-2"),
    ]
    .map(|(namespace, name)| ObjectKey::namespaced(Kind::Pod, namespace, name))
    .to_vec()
}

/// The published checks of `keys`, `hidden` of them out of sight.
pub fn checks(keys: &[ObjectKey], hidden: u32) -> TableChecks {
    let mut checks = TableChecks {
        hidden,
        ..TableChecks::default()
    };
    for key in keys {
        checks.keys.insert_mut(key.clone());
    }
    checks
}

/// The Pods list with `keys` checked, `hidden` of them out of sight.
pub fn pods(keys: &[ObjectKey], hidden: u32) -> Fixture {
    let mut fixture = screen_two();
    let mut view = (*fixture.pods).clone();
    view.sections.clear();
    view.checks = checks(keys, hidden);
    fixture.pods = Arc::new(view);
    fixture
}

/// The state of the Pods list of [`pods`].
pub fn pods_ui() -> UiState {
    UiState::default()
}

fn kind_of(group: &str, plural: &str, name: &str, namespaced: bool) -> ResourceKind {
    let id = ResourceId::of(group, plural);
    ResourceKind {
        id,
        kind: Kind::Resource(id),
        name: name.to_string(),
        group: group.to_string(),
        version: "v1".to_string(),
        plural: plural.to_string(),
        namespaced,
        can_list: true,
        can_watch: true,
        category: if namespaced {
            KindCategory::Workloads
        } else {
            KindCategory::Cluster
        },
        dedicated_page: false,
    }
}

/// The kinds these fixtures name.
fn kinds() -> KindList {
    KindList {
        kinds: vec![
            kind_of("", "nodes", "Node", false),
            kind_of("apps", "deployments", "Deployment", true),
            kind_of("batch", "cronjobs", "CronJob", true),
        ],
        ..KindList::default()
    }
}

/// The list of the kind `id`: `rows` give the object, its cells after the name, and its
/// age. The first `checked` rows are checked.
pub(super) fn list(
    id: ResourceId,
    columns: &[&str],
    rows: Vec<(ObjectKey, Vec<CellValue>, i64)>,
    checked: usize,
) -> Fixture {
    let mut fixture = screen_two();
    let mut all = (*fixture.kinds).clone();
    for kind in kinds().kinds {
        if all.get(kind.id).is_none() {
            all.kinds.push(kind);
        }
    }
    fixture.kinds = Arc::new(all);
    let mut view = KindView::closed();
    view.kind = Some(id);
    view.columns = std::iter::once(&"Name")
        .chain(columns)
        .map(|name| ColumnDef {
            name: (*name).to_string(),
            column_type: ColumnType::String,
            format: String::new(),
            priority: 0,
        })
        .collect();
    let shown = u16::try_from(view.columns.len()).unwrap_or(u16::MAX);
    view.primary_columns = view.columns.len();
    view.table.context_gen = 1;
    view.table.view_gen = 1;
    view.table.unfiltered_count = u32::try_from(rows.len()).unwrap_or_default();
    let keys: Vec<ObjectKey> = rows
        .iter()
        .take(checked)
        .map(|(key, ..)| key.clone())
        .collect();
    view.table.checks = checks(&keys, 0);
    for (key, cells, age) in rows {
        let cells: Vec<CellValue> = std::iter::once(CellValue::Text(key.name.clone()))
            .chain(cells)
            .collect();
        view.table.rows.push_back_mut(GenericRow {
            key,
            uid: None,
            resource_version: None,
            primary_cells: shown,
            cells,
            created_at: Some(NOW - age),
            deleting_at: None,
            severity: Severity::Healthy,
            marks: Default::default(),
            labels: Vec::new(),
            owners: Vec::new(),
            volume: None,
            meters: Default::default(),
            deleted: false,
        });
    }
    fixture.kind_view = Arc::new(view);
    fixture
}

/// The state of the list of the kind of `id`.
pub(super) fn list_ui(id: ResourceId) -> UiState {
    let mut ui = UiState::default();
    ui.show_screen(Screen::Kind(id));
    ui
}

/// Seven Deployments, the first three checked.
pub fn deployments() -> (Fixture, UiState) {
    let id = ResourceId::of("apps", "deployments");
    let rows = [
        ("checkout", "checkout-api", "3/3", 3, 12),
        ("payments", "payments-api", "2/3", 3, 40),
        ("payments", "payments-webhook", "1/1", 1, 40),
        ("web", "storefront", "4/4", 4, 3),
        ("search", "search-indexer", "2/2", 2, 90),
        ("monitoring", "grafana", "1/1", 1, 200),
        ("ingest", "ingest-worker-eu-west-1-shard-07", "6/6", 6, 7),
    ]
    .into_iter()
    .map(|(namespace, name, ready, count, days)| {
        (
            ObjectKey::namespaced(Kind::Resource(id), namespace, name),
            vec![
                CellValue::Text(ready.to_string()),
                CellValue::Integer(count),
                CellValue::Integer(count),
            ],
            days * DAY,
        )
    })
    .collect();
    let fixture = list(id, &["Ready", "Up-to-date", "Available"], rows, 3);
    (fixture, list_ui(id))
}

/// Six Nodes, the first two checked.
pub fn nodes() -> (Fixture, UiState) {
    let id = ResourceId::of("", "nodes");
    let rows = [
        ("ip-10-0-11-8", "Ready"),
        ("ip-10-0-12-41", "Ready,SchedulingDisabled"),
        ("ip-10-0-13-9", "Ready"),
        ("ip-10-0-14-77", "Ready"),
        ("ip-10-0-15-120", "Ready"),
        ("ip-10-0-16-3", "NotReady"),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, (name, status))| {
        (
            ObjectKey::cluster(Kind::Resource(id), name),
            vec![
                CellValue::Text(status.to_string()),
                CellValue::Text("worker".to_string()),
                CellValue::Text("v1.33.4".to_string()),
            ],
            (index as i64 + 1) * 5 * HOUR,
        )
    })
    .collect();
    let fixture = list(id, &["Status", "Roles", "Version"], rows, 2);
    (fixture, list_ui(id))
}

/// Four CronJobs, the first three checked.
pub fn cron_jobs() -> (Fixture, UiState) {
    let id = ResourceId::of("batch", "cronjobs");
    let rows = ["backup", "cleanup-sessions", "invoice-export", "report-gen"]
        .into_iter()
        .map(|name| {
            (
                ObjectKey::namespaced(Kind::Resource(id), "batch", name),
                vec![
                    CellValue::Text("0 3 * * *".to_string()),
                    CellValue::Bool(false),
                ],
                90 * DAY,
            )
        })
        .collect();
    let fixture = list(id, &["Schedule", "Suspend"], rows, 3);
    (fixture, list_ui(id))
}

/// The request of the popups of these fixtures.
pub const REQUEST: u64 = 31;

/// The uid of the object `index` of a popup.
pub fn uid(index: usize) -> String {
    format!(
        "{:08x}-3b4d-4e5f-8a7b-9c0d1e2f3a4b",
        0x6f1c_2a9e + index * 0x0101_7001
    )
}

/// The popup of `action` on `keys`, objects of `kind_name` checked in `table`.
pub fn confirmation(
    action: GroupAction,
    kind_name: &str,
    table: TableId,
    keys: &[ObjectKey],
) -> GroupConfirmation {
    let mut namespaces: Vec<NamespaceCount> = Vec::new();
    for name in keys.iter().filter_map(|key| key.namespace.as_ref()) {
        match namespaces.iter_mut().find(|one| &one.name == name) {
            Some(one) => one.count += 1,
            None => namespaces.push(NamespaceCount {
                name: name.clone(),
                count: 1,
            }),
        }
    }
    namespaces.sort_by(|left, right| left.name.cmp(&right.name));
    GroupConfirmation {
        request: REQUEST,
        table,
        action,
        context: CONTEXT.to_string(),
        identity: IDENTITY.to_string(),
        kind_name: kind_name.to_string(),
        objects: keys
            .iter()
            .enumerate()
            .map(|(index, key)| GroupObject {
                namespace: key.namespace.clone(),
                name: key.name.clone(),
                uid: uid(index),
                replicas: matches!(action, GroupAction::Scale { .. }).then_some(index as u32 + 1),
                job: (action == GroupAction::Trigger)
                    .then(|| format!("{}-manual-tq6nv{index}", key.name)),
            })
            .collect(),
        namespaces,
        notes: Vec::new(),
        skipped: Vec::new(),
    }
}

/// The popup of the delete of [`checked_pods`]: three have a controller, a sixth one is
/// left out.
pub fn delete_pods() -> GroupConfirmation {
    let owner = |name: &str| OwnerCount {
        kind: "ReplicaSet".to_string(),
        name: name.to_string(),
        count: 1,
    };
    GroupConfirmation {
        notes: vec![GroupNote::Recreated {
            objects: 3,
            owners: vec![
                owner("etl-loader-6b9c7d4f8"),
                owner("ingest-worker-eu-west-1-shard-07-5d8f7c9b6"),
                owner("payments-webhook-84f5c9"),
            ],
            more: 0,
        }],
        skipped: vec![GroupReason {
            code: Code::ProtectedUidUnknown,
            params: Params::new(),
            objects: vec![ObjectKey::namespaced(
                Kind::Pod,
                "monitoring",
                "prometheus-k8s-1",
            )],
            causes: Vec::new(),
        }],
        ..confirmation(GroupAction::Delete, "Pod", TableId::Pods, &checked_pods())
    }
}

/// Where the group is after `accepted` and `refused` answers, `in_flight` awaited.
pub fn progress(total: u32, accepted: u32, refused: u32, in_flight: u32) -> GroupProgress {
    GroupProgress {
        request: REQUEST,
        total,
        accepted,
        refused,
        in_flight,
        stopping: false,
    }
}

/// The refusal of `objects` by the cluster (a 403), with its command.
pub fn forbidden(objects: Vec<ObjectKey>) -> GroupReason {
    let namespace = objects
        .first()
        .and_then(|key| key.namespace.clone())
        .unwrap_or_default();
    GroupReason {
        code: Code::DeleteForbidden,
        params: Params::from([
            (param::USER.to_string(), IDENTITY.to_string()),
            (
                param::MESSAGE.to_string(),
                format!(
                    "pods is forbidden: User \"{IDENTITY}\" cannot delete resource \"pods\" in API group \"\" in the namespace \"{namespace}\""
                ),
            ),
            (
                param::COMMAND.to_string(),
                format!("kubectl auth can-i delete pods -n {namespace} --context {CONTEXT}"),
            ),
        ]),
        objects,
        causes: Vec::new(),
    }
}

/// What became of [`delete_pods`]: `refused` and `not_sent` out of its objects.
pub fn report(refused: Vec<GroupReason>, not_sent: Vec<ObjectKey>, end: GroupEnd) -> GroupReport {
    let total = checked_pods().len();
    let rejected: usize = refused.iter().map(|reason| reason.objects.len()).sum();
    GroupReport {
        request: REQUEST,
        table: TableId::Pods,
        action: GroupAction::Delete,
        kind_name: "Pod".to_string(),
        total: u32::try_from(total).unwrap_or_default(),
        accepted: u32::try_from(total - rejected - not_sent.len()).unwrap_or_default(),
        refused,
        not_sent,
        end,
    }
}

/// `ui` with the popup of the group of `fixture` on screen, its guard over: as the window
/// has it once the events are read.
pub fn popup_open(fixture: &Fixture, mut ui: UiState) -> UiState {
    let opened = Instant::now();
    let data = &fixture.data.protected;
    reconcile_popup(&mut ui.protected, data, opened);
    if ui.protected.popup.step != Some(GroupStep::Asking) {
        ui.protected.popup.sent = true;
    }
    ui.clock = Clock::Fixed(opened + CLICK_GUARD);
    ui
}
