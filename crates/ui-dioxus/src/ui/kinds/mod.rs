//! The generic browser in the Dioxus UI: the kinds of the sidebar, the
//! generic table page ([`table`]) and the generic parts of the detail view (Overview
//! and Why of any kind).
//!
//! - Sidebar ([`super::sidebar`] draws it): the pinned kinds (Deployments) come
//!   under "Pinned"; then one folded section per [`KindCategory`] under "Resources",
//!   and "Custom resources" (the kinds of the CRDs, the ESO kinds too, grouped by API
//!   group, each group folded until opened). A folded section or group never hides the
//!   kind on screen.
//! - Detail: conditions, the fields of the group hooks of kd-core, then the summary
//!   part of the group file of this folder (`workloads.rs`, `network.rs`, `config.rs`,
//!   `storage.rs`, `cluster.rs`, `access.rs`), which draws nothing by default.

mod access;
mod cluster;
mod config;
mod network;
mod storage;
pub mod table;
mod workloads;

use dioxus::prelude::*;
use kd_api::catalog::condition_state_key;
use kd_api::detail::{ConditionState, ConditionView, DetailTab};
use kd_api::resources::{
    KindCategory, KindList, RelatedObject, RelationKind, ResourceId, ResourceKind, ResourceSummary,
};
use kd_api::{Kind, ObjectKey};
use kd_catalog::keys;
use kd_catalog::kinds::keys as kind_keys;

use super::View;
use crate::keys::open_detail;
use crate::state::{KindsUi, Screen, SidebarStop};
use crate::table::StatusTone;
use crate::text::display_safe;

/// The kinds pinned at the top of the sidebar, under Pods (Triage: Deployments).
pub fn pinned_kinds() -> [ResourceId; 1] {
    [crate::overview::kinds::deployments()]
}

/// The pinned kinds the cluster serves (and lets list), in order.
pub fn served_pinned_kinds(kinds: &KindList) -> Vec<&ResourceKind> {
    pinned_kinds()
        .into_iter()
        .filter_map(|id| kinds.get(id))
        .filter(|kind| kind.can_list)
        .collect()
}

/// The kinds of one sidebar section that get an entry: every kind but Pods (its own
/// page, pinned) and the pinned kinds (they have their entry under "Pinned").
pub fn section_kinds(kinds: &KindList, category: KindCategory) -> Vec<&ResourceKind> {
    let pinned = pinned_kinds();
    kinds
        .in_category(category)
        .filter(|kind| !kind.dedicated_page && kind.can_list && !pinned.contains(&kind.id))
        .collect()
}

/// Whether the kinds of the custom resource group `group` show: the group was opened,
/// or the kind on screen is one of them (a folded group never hides the page shown).
pub fn group_open(kinds: &KindList, kinds_ui: &KindsUi, group: &str, screen: Screen) -> bool {
    kinds_ui.open_groups.contains(group)
        || matches!(screen, Screen::Kind(id) if kinds.get(id).is_some_and(|kind| kind.group == group))
}

/// Whether `kind` has an entry in its section: in an open section every kind (of an
/// open group, for the custom resources); in a folded one, only the kind on screen.
pub fn kind_shown(
    kinds: &KindList,
    kinds_ui: &KindsUi,
    category: KindCategory,
    kind: &ResourceKind,
    screen: Screen,
) -> bool {
    if kinds_ui.folded.contains(&category) {
        return screen == Screen::Kind(kind.id);
    }
    category != KindCategory::Custom || group_open(kinds, kinds_ui, &kind.group, screen)
}

/// The stops of the sidebar cursor in order (the keyboard walks through them): the
/// dashboard, Pods and the pinned kinds, the External Secrets view, the Argo CD and
/// cert-manager views when served, then the title of each section that has kinds,
/// followed by its kinds shown ([`kind_shown`]).
pub fn sidebar_entries(kinds: &KindList, kinds_ui: &KindsUi, screen: Screen) -> Vec<SidebarStop> {
    let mut entries = vec![Screen::Issues, Screen::Overview, Screen::Pods];
    entries.extend(
        served_pinned_kinds(kinds)
            .into_iter()
            .map(|kind| Screen::Kind(kind.id)),
    );
    entries.push(Screen::ExternalSecrets);
    if crate::argo::served(kinds) {
        entries.push(Screen::Argo);
    }
    if crate::cert_manager::served(kinds) {
        entries.push(Screen::CertManager);
    }
    let mut stops: Vec<SidebarStop> = entries.into_iter().map(SidebarStop::Screen).collect();
    for category in KindCategory::ALL {
        let section = section_kinds(kinds, category);
        if section.is_empty() {
            continue;
        }
        stops.push(SidebarStop::Section(category));
        stops.extend(
            section
                .into_iter()
                .filter(|kind| kind_shown(kinds, kinds_ui, category, kind, screen))
                .map(|kind| SidebarStop::Screen(Screen::Kind(kind.id))),
        );
    }
    stops
}

/// The generic table page of `kind`.
pub fn kind_screen(view: &View, kind: ResourceId) -> Element {
    table::list_page(view, kind)
}

/// The Kubernetes name of a kind for the detail header (`Deployment`).
pub fn kind_name(view: &View, kind: Kind) -> String {
    match kind {
        Kind::Resource(id) => view
            .frame
            .kinds
            .get(id)
            .map_or_else(|| kind.as_str().to_string(), |known| known.name.clone()),
        other => other.as_str().to_string(),
    }
}

/// The summary fields whose value is prose (a message, a sentence of the cluster): set
/// in the UI font; every other value is a name, an id, a version, a date or a number,
/// set in mono.
const PROSE_FIELDS: [&str; 7] = [
    kd_api::resources::argo::fields::HEALTH_MESSAGE,
    kd_api::resources::argo::fields::OPERATION_MESSAGE,
    kd_api::resources::argo::fields::CONDITION,
    kd_api::resources::argo::fields::RESOURCE,
    kd_api::resources::cert_manager::fields::READY_MESSAGE,
    kd_api::resources::cert_manager::fields::ISSUING,
    "kinds.field.event_message",
];

/// The kinds whose objects have no `status.conditions`: their detail draws no
/// Conditions section.
const KINDS_WITHOUT_CONDITIONS: [&str; 20] = [
    "ConfigMap",
    "Secret",
    "ServiceAccount",
    "Role",
    "RoleBinding",
    "ClusterRole",
    "ClusterRoleBinding",
    "Endpoints",
    "EndpointSlice",
    "Event",
    "PriorityClass",
    "StorageClass",
    "IngressClass",
    "LimitRange",
    "ResourceQuota",
    "NetworkPolicy",
    "ControllerRevision",
    "Lease",
    "RuntimeClass",
    "CronJob",
];

/// Whether a summary field repeats what another part of the page already shows: the
/// sync and the health of an Application in the header badges (when the list holds its
/// row), its conditions in the Conditions section, the `Ready` of a Certificate or an
/// issuer (the header badge and the Conditions section) and its message when it is the
/// message of that condition.
fn shown_elsewhere(label: &str, value: &str, summary: &ResourceSummary, badges: bool) -> bool {
    use kd_api::resources::{argo::fields as argo, cert_manager::fields as cert};
    let ready = summary
        .conditions
        .iter()
        .find(|condition| condition.condition_type == "Ready");
    match label {
        argo::SYNC | argo::HEALTH => badges,
        argo::CONDITION => !summary.conditions.is_empty(),
        cert::READY => ready.is_some() || badges,
        cert::READY_MESSAGE => ready
            .and_then(|ready| ready.message.as_deref())
            .is_some_and(|message| crate::text::display_safe(message) == value),
        _ => false,
    }
}

/// The Overview part of an object of the generic browser: its API version and the key
/// fields of its kind (those the page shows nowhere else; prose in the UI font), the
/// part of its group file, then its conditions (for a kind that has some). The kind
/// itself is in the breadcrumb and the meta line.
pub fn summary(view: &View, summary: &ResourceSummary) -> Element {
    let catalog = view.catalog();
    let key = view.ui.detail.as_ref().map(|detail| detail.key.clone());
    // The header draws the statuses of the row of the list under the detail.
    let badges = key
        .as_ref()
        .is_some_and(|key| super::peek::find_row(&view.frame.kind_view.table, key, 0.0).is_some());
    let mut fields = vec![(
        catalog.text(kind_keys::SUMMARY_API_VERSION),
        summary.api_version.clone(),
        true,
    )];
    fields.extend(
        summary
            .fields
            .iter()
            // The rules and subjects of the access kinds are drawn as tables by
            // `access.rs`.
            .filter(|field| !access::draws_field(&field.label))
            .filter(|field| !shown_elsewhere(&field.label, &field.value, summary, badges))
            .map(|field| {
                (
                    catalog.text(&field.label),
                    field.value.clone(),
                    !PROSE_FIELDS.contains(&field.label.as_str()),
                )
            }),
    );
    let kind = key
        .as_ref()
        .and_then(|key| match key.kind {
            Kind::Resource(id) => view.frame.kinds.get(id),
            other => view.frame.kinds.by_kind(other),
        })
        .cloned();
    let group_part = kind
        .as_ref()
        .and_then(|kind| group_summary(view, kind, summary));
    let metadata_only = summary
        .metadata_only
        .then(|| catalog.text(kind_keys::SUMMARY_METADATA_ONLY));
    let conditions_title = catalog.text(kind_keys::SUMMARY_CONDITIONS);
    let show_conditions = !summary.metadata_only
        && !(summary.conditions.is_empty()
            && KINDS_WITHOUT_CONDITIONS.contains(&summary.kind_name.as_str()));
    rsx! {
        dl { class: "kv",
            for (index , (label , value , mono)) in fields.into_iter().enumerate() {
                div { key: "{index}", class: "kv-row",
                    dt { "{label}" }
                    dd { class: if mono { "mono" } else { "" }, "{value}" }
                }
            }
        }
        if let Some(note) = metadata_only {
            p { class: "muted", "{note}" }
        }
        if let Some(part) = group_part {
            {part}
        }
        if show_conditions {
            section { class: "dsec",
                h3 { "{conditions_title}" }
                {conditions(view, &summary.conditions)}
            }
        }
    }
}

/// The summary part of the group file of a kind.
fn group_summary(view: &View, kind: &ResourceKind, summary: &ResourceSummary) -> Option<Element> {
    match kind.category {
        KindCategory::Workloads => workloads::summary(view, kind, summary),
        KindCategory::Network => network::summary(view, kind, summary),
        KindCategory::Config => config::summary(view, kind, summary),
        KindCategory::Storage => storage::summary(view, kind, summary),
        KindCategory::Cluster => cluster::summary(view, kind, summary),
        KindCategory::Access => access::summary(view, kind, summary),
        KindCategory::Custom => None,
    }
}

/// Whether `True` is the bad state of a condition type: the pressure conditions of a
/// Node (`MemoryPressure`, `DiskPressure`, `PIDPressure`), `NetworkUnavailable`,
/// `ReplicaFailure` of a Deployment, `Failed` and `FailureTarget` of a Job.
fn true_is_bad(condition_type: &str) -> bool {
    condition_type.ends_with("Pressure")
        || matches!(
            condition_type,
            "NetworkUnavailable" | "ReplicaFailure" | "Failed" | "FailureTarget"
        )
}

/// The tone of a condition: `True` is good, `False` is critical, except for the
/// conditions where `True` is the bad state ([`true_is_bad`]).
fn condition_tone(condition_type: &str, status: &ConditionState) -> StatusTone {
    match (status, true_is_bad(condition_type)) {
        (ConditionState::True, false) | (ConditionState::False, true) => StatusTone::Good,
        (ConditionState::True, true) | (ConditionState::False, false) => StatusTone::Critical,
        (ConditionState::Unknown, _) => StatusTone::Done,
    }
}

/// The conditions of an object (same look as the conditions of a Pod).
fn conditions(view: &View, list: &[ConditionView]) -> Element {
    let catalog = view.catalog();
    if list.is_empty() {
        let text = catalog.text(keys::DETAIL_NO_CONDITIONS);
        return rsx! {
            p { class: "muted", "{text}" }
        };
    }
    let rows: Vec<Element> = list
        .iter()
        .enumerate()
        .map(|(index, condition)| {
            let kind = display_safe(&condition.condition_type).into_owned();
            let tone = condition_tone(&condition.condition_type, &condition.status).css_class();
            let status = catalog.text(condition_state_key(&condition.status));
            let reason = condition
                .reason
                .as_deref()
                .map(|reason| display_safe(reason).into_owned());
            let message = condition
                .message
                .as_deref()
                .map(|message| display_safe(message).into_owned());
            // The message of a condition in its bad state shows under it; any other in
            // the tooltip of its row.
            let shown_message = message.clone().filter(|_| {
                condition_tone(&condition.condition_type, &condition.status) != StatusTone::Good
            });
            let reason = reason.unwrap_or_default();
            let at = condition
                .last_transition_at
                .map_or_else(String::new, |at| catalog.date_time(at, view.frame.now));
            rsx! {
                li {
                    key: "{index}",
                    class: "cond",
                    title: message.clone().unwrap_or_default(),
                    span { class: "mono ct", "{kind}" }
                    span { class: tone, i {} span { "{status}" } }
                    span { class: "rs", "{reason}" }
                    span { class: "at", "{at}" }
                    if let Some(message) = shown_message {
                        span { class: "cmsg", "{message}" }
                    }
                }
            }
        })
        .collect();
    rsx! {
        ul { class: "conds", {rows.into_iter()} }
    }
}

/// The Why tab of an object of the generic browser: owners, children and the
/// relations of its group; a click on a known object opens its detail.
pub fn relations(view: &View, summary: &ResourceSummary) -> Element {
    let catalog = view.catalog();
    if summary.relations.is_empty() {
        let text = catalog.text(kind_keys::RELATIONS_EMPTY);
        return rsx! {
            div { class: "detail-state", role: "status", "{text}" }
        };
    }
    let rows: Vec<Element> = summary
        .relations
        .iter()
        .enumerate()
        .map(|(index, related)| relation_row(view, index, related))
        .collect();
    rsx! {
        ul { class: "relations", {rows.into_iter()} }
    }
}

fn relation_row(view: &View, index: usize, related: &RelatedObject) -> Element {
    let catalog = view.catalog();
    let relation = match &related.label {
        Some(label) => catalog.text(label),
        None => catalog.text(match related.relation {
            RelationKind::Owner => kind_keys::RELATION_OWNER,
            RelationKind::Child => kind_keys::RELATION_CHILD,
            RelationKind::Related => kind_keys::RELATION_RELATED,
        }),
    };
    let kind_name = display_safe(&related.kind_name).into_owned();
    let name = match &related.namespace {
        Some(namespace) => format!(
            "{}/{}",
            display_safe(namespace),
            display_safe(&related.name)
        ),
        None => display_safe(&related.name).into_owned(),
    };
    let target: Option<ObjectKey> = related.key.clone();
    let class = if target.is_some() {
        "relation link"
    } else {
        "relation"
    };
    let click_view = view.clone();
    rsx! {
        li {
            key: "{index}",
            class: class,
            onclick: move |_| {
                if let Some(key) = target.clone() {
                    click_view
                        .update(move |ui| {
                            let table = ui.active_table();
                            open_detail(ui, table, key, DetailTab::Overview)
                        })
                }
            },
            span { class: "rel-kind", title: "{relation}", "{relation}" }
            span { class: "kind-name", "{kind_name}" }
            code { "{name}" }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pressure_conditions_are_good_when_false() {
        let tone = |kind: &str, status: ConditionState| condition_tone(kind, &status);
        assert_eq!(
            tone("MemoryPressure", ConditionState::False),
            StatusTone::Good
        );
        assert_eq!(
            tone("DiskPressure", ConditionState::True),
            StatusTone::Critical
        );
        assert_eq!(tone("Failed", ConditionState::True), StatusTone::Critical);
        assert_eq!(tone("Ready", ConditionState::True), StatusTone::Good);
        assert_eq!(
            tone("Available", ConditionState::False),
            StatusTone::Critical
        );
        assert_eq!(tone("Ready", ConditionState::Unknown), StatusTone::Done);
    }

    fn custom(group: &str, plural: &str, name: &str) -> ResourceKind {
        let id = ResourceId::of(group, plural);
        ResourceKind {
            id,
            kind: Kind::Resource(id),
            name: name.to_string(),
            group: group.to_string(),
            version: "v1".to_string(),
            plural: plural.to_string(),
            namespaced: true,
            can_list: true,
            can_watch: true,
            category: KindCategory::Custom,
            dedicated_page: false,
        }
    }

    #[test]
    fn custom_resource_groups_start_folded_and_the_kind_shown_opens_its_group() {
        let externalsecrets = custom("external-secrets.io", "externalsecrets", "ExternalSecret");
        let certificates = custom("cert-manager.io", "certificates", "Certificate");
        let kinds = KindList {
            kinds: vec![certificates.clone(), externalsecrets.clone()],
            ..KindList::default()
        };
        let mut kinds_ui = KindsUi::default();

        // Every section starts folded: the fixed pages (Pods pinned, the External
        // Secrets view, the cert-manager view since Certificates are served), then the
        // title of "Custom resources", a stop of the cursor that Enter opens.
        let entries = sidebar_entries(&kinds, &kinds_ui, Screen::Pods);
        assert_eq!(
            entries,
            vec![
                Screen::Issues.into(),
                Screen::Overview.into(),
                Screen::Pods.into(),
                Screen::ExternalSecrets.into(),
                Screen::CertManager.into(),
                SidebarStop::Section(KindCategory::Custom),
            ]
        );

        // A folded section never hides the kind on screen.
        let entries = sidebar_entries(&kinds, &kinds_ui, Screen::Kind(externalsecrets.id));
        assert!(entries.contains(&Screen::Kind(externalsecrets.id).into()));
        assert!(!entries.contains(&Screen::Kind(certificates.id).into()));

        // Opened, the section shows its groups, folded: the kind on screen keeps its
        // group open; an opened group shows its kinds.
        kinds_ui.folded.remove(&KindCategory::Custom);
        let entries = sidebar_entries(&kinds, &kinds_ui, Screen::Pods);
        assert!(!entries.contains(&Screen::Kind(certificates.id).into()));
        let entries = sidebar_entries(&kinds, &kinds_ui, Screen::Kind(externalsecrets.id));
        assert!(entries.contains(&Screen::Kind(externalsecrets.id).into()));
        assert!(!entries.contains(&Screen::Kind(certificates.id).into()));
        kinds_ui.open_groups.insert("cert-manager.io".to_string());
        let entries = sidebar_entries(&kinds, &kinds_ui, Screen::Pods);
        assert!(entries.contains(&Screen::Kind(certificates.id).into()));

        // Folded again, the section hides every kind of it.
        kinds_ui.folded.insert(KindCategory::Custom);
        let entries = sidebar_entries(&kinds, &kinds_ui, Screen::Pods);
        assert!(!entries.contains(&Screen::Kind(certificates.id).into()));
    }

    #[test]
    fn deployments_are_pinned_under_pods_and_left_out_of_their_section() {
        let deployments = ResourceKind {
            category: KindCategory::Workloads,
            ..custom("apps", "deployments", "Deployment")
        };
        let jobs = ResourceKind {
            category: KindCategory::Workloads,
            ..custom("batch", "jobs", "Job")
        };
        let kinds = KindList {
            kinds: vec![deployments.clone(), jobs.clone()],
            ..KindList::default()
        };
        let mut kinds_ui = KindsUi::default();
        kinds_ui.folded.remove(&KindCategory::Workloads);
        assert_eq!(
            sidebar_entries(&kinds, &kinds_ui, Screen::Pods),
            vec![
                Screen::Issues.into(),
                Screen::Overview.into(),
                Screen::Pods.into(),
                Screen::Kind(deployments.id).into(),
                Screen::ExternalSecrets.into(),
                SidebarStop::Section(KindCategory::Workloads),
                Screen::Kind(jobs.id).into(),
            ]
        );
        assert_eq!(
            section_kinds(&kinds, KindCategory::Workloads)
                .iter()
                .map(|kind| kind.id)
                .collect::<Vec<_>>(),
            vec![jobs.id]
        );
    }
}
