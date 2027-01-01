//! The generic browser in the Dioxus UI: the kinds of the sidebar, the
//! generic table page ([`table`]) and the generic parts of the Overview of the detail
//! view of any kind (its relations are in "Related", [`super::detail`]).
//!
//! - Sidebar ([`super::sidebar`] draws it): the Lens tree ([`tree`]), one section per
//!   [`KindCategory`] in [`SECTIONS`] order, open until folded, "Custom resources"
//!   last (the CRDs, then the kinds of the CRDs grouped by API group, each group folded
//!   until opened). A folded section or group never hides the entry of the screen
//!   shown.
//! - Detail: conditions, the fields of the group hooks of kd-core, then the summary
//!   part of the group file of this folder (`workloads.rs`, `network.rs`, `config.rs`,
//!   `storage.rs`, `cluster.rs`, `access.rs`), which draws nothing by default, then the
//!   "Ports" section of a kind that declares ports (a Service, a Deployment, a
//!   StatefulSet: [`super::ports`]); the versions of a Deployment after its conditions
//!   ([`super::rollout`]).

mod access;
mod cluster;
mod config;
mod network;
mod storage;
pub mod table;
mod workloads;

use dioxus::prelude::*;
use kd_api::Kind;
use kd_api::catalog::condition_state_key;
use kd_api::compliance::ComplianceTools;
use kd_api::detail::{ConditionState, ConditionView, true_is_bad};
use kd_api::helm::is_release;
use kd_api::resources::argo::fields::AUTO_SYNC;
use kd_api::resources::{KindCategory, KindList, ResourceId, ResourceKind, ResourceSummary};
use kd_api::scans::ScanTools;
use kd_api::usage::Resource;
use kd_catalog::kinds::keys as kind_keys;
use kd_catalog::{Catalog, keys};

use super::View;
use crate::state::{KindsUi, Screen, SidebarStop};
use crate::table::StatusTone;
use crate::text::display_safe;

/// The sections of the sidebar, in order (as Lens): "Cluster" first, "Custom
/// resources" last.
pub const SECTIONS: [KindCategory; 8] = [
    KindCategory::Cluster,
    KindCategory::Workloads,
    KindCategory::Config,
    KindCategory::Network,
    KindCategory::Storage,
    KindCategory::Helm,
    KindCategory::Access,
    KindCategory::Custom,
];

/// The CustomResourceDefinitions: their entry is the first of "Custom resources" (as
/// the "Definitions" of Lens), not one of "Cluster".
pub fn crds() -> ResourceId {
    ResourceId::of("apiextensions.k8s.io", "customresourcedefinitions")
}

/// The section of the sidebar where `kind` has its entry: its category, but the CRDs,
/// which go to "Custom resources".
pub fn sidebar_category(kind: &ResourceKind) -> KindCategory {
    if kind.id == crds() {
        KindCategory::Custom
    } else {
        kind.category
    }
}

/// The screen the entry of `kind` opens: the Pods table, the External Secrets view
/// (its enriched table) for ExternalSecrets, the generic table of any other kind.
pub fn entry_screen(kind: &ResourceKind) -> Screen {
    match kind.kind {
        Kind::Pod => Screen::Pods,
        Kind::ExternalSecret => Screen::ExternalSecrets,
        _ => Screen::Kind(kind.id),
    }
}

/// One entry of the sidebar: the screen it opens, and its kind (none for the
/// dashboard, Issues, Pods before the discovery, and the port-forwards).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry<'a> {
    /// The screen it opens.
    pub screen: Screen,
    /// Its kind.
    pub kind: Option<&'a ResourceKind>,
}

/// One section of the sidebar and its entries, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section<'a> {
    /// Its category.
    pub category: KindCategory,
    /// Its entries.
    pub entries: Vec<Entry<'a>>,
}

/// The tree of the sidebar (Lens): every section with its entries, each screen once.
///
/// - "Cluster": the dashboard (the landing view), Issues, what changed, then Nodes,
///   Namespaces, Events, APIServices, FlowSchemas and PriorityLevelConfigurations;
/// - "Workloads": the page "Right-sizing", then Pods (both are there before the discovery),
///   then the workload kinds; between the two, the page of the scans when the cluster has the
///   reports of a scanner, and the page "Compliance" when it has the rules of Kyverno or of
///   Gatekeeper, or the results of another tool;
/// - "Config", "Storage": their kinds;
/// - "Access control": the page of the access rights, then its kinds;
/// - "Network": who can talk to whom, its kinds, then the port-forwards;
/// - "Helm": the releases, when the user can list the Secrets they are read from;
/// - "Custom resources": the CRDs, then the kinds of the CRDs by API group (the
///   ExternalSecrets entry opens the External Secrets view, the Applications and
///   Certificates entries their tables).
///
/// A kind the cluster does not serve, or that the user cannot list, has no entry. A
/// section without entry is left out.
pub fn tree(kinds: &KindList) -> Vec<Section<'_>> {
    let fixed = |screen: Screen| Entry { screen, kind: None };
    let scanned = ScanTools::of(kinds).images;
    let ruled = ComplianceTools::of(kinds).any();
    SECTIONS
        .into_iter()
        .filter_map(|category| {
            let mut entries = match category {
                KindCategory::Cluster => vec![
                    fixed(Screen::Overview),
                    fixed(Screen::Issues),
                    fixed(Screen::Changes),
                ],
                KindCategory::Workloads => {
                    let pods = Entry {
                        screen: Screen::Pods,
                        kind: kinds.by_kind(Kind::Pod).filter(|kind| kind.can_list),
                    };
                    let scans = scanned.then(|| fixed(Screen::Scans));
                    let rules = ruled.then(|| fixed(Screen::Compliance));
                    std::iter::once(fixed(Screen::Sizing))
                        .chain(scans)
                        .chain(rules)
                        .chain([pods])
                        .collect()
                }
                KindCategory::Access => vec![fixed(Screen::Access)],
                KindCategory::Network => vec![fixed(Screen::Talk)],
                _ => Vec::new(),
            };
            let listed = |kind: &&ResourceKind| {
                kind.can_list && kind.kind != Kind::Pod && sidebar_category(kind) == category
            };
            if category == KindCategory::Custom {
                // The CRDs first, then the kinds of the CRDs (grouped by API group by
                // the discovery).
                entries.extend(
                    kinds
                        .get(crds())
                        .filter(|kind| kind.can_list)
                        .map(|kind| Entry {
                            screen: entry_screen(kind),
                            kind: Some(kind),
                        }),
                );
            }
            entries.extend(
                kinds
                    .kinds
                    .iter()
                    .filter(listed)
                    .filter(|kind| kind.id != crds())
                    .map(|kind| Entry {
                        screen: entry_screen(kind),
                        kind: Some(kind),
                    }),
            );
            if category == KindCategory::Network {
                entries.push(fixed(Screen::PortForwards));
            }
            (!entries.is_empty()).then_some(Section { category, entries })
        })
        .collect()
}

/// Whether the entry of `kind` sits under the caption of its API group: a kind of
/// "Custom resources" but the CRDs.
pub fn in_group(kind: &ResourceKind) -> bool {
    sidebar_category(kind) == KindCategory::Custom && kind.id != crds()
}

/// Whether the kinds of the custom resource group `group` show: the group was opened,
/// or the screen shown is the entry of one of them (a folded group never hides the page
/// shown).
pub fn group_open(kinds: &KindList, kinds_ui: &KindsUi, group: &str, screen: Screen) -> bool {
    kinds_ui.open_groups.contains(group)
        || kinds
            .kinds
            .iter()
            .any(|kind| kind.group == group && in_group(kind) && entry_screen(kind) == screen)
}

/// Whether `entry` shows in its section: in an open section every entry (of an open
/// group, for the custom resources); in a folded one, only the entry of the screen
/// shown.
pub fn entry_shown(
    kinds: &KindList,
    kinds_ui: &KindsUi,
    category: KindCategory,
    entry: &Entry<'_>,
    screen: Screen,
) -> bool {
    if kinds_ui.folded.contains(&category) {
        return entry.screen == screen;
    }
    match entry.kind {
        Some(kind) if in_group(kind) => group_open(kinds, kinds_ui, &kind.group, screen),
        _ => true,
    }
}

/// The stops of the sidebar cursor in order (the keyboard walks through them): the
/// title of each section, followed by its entries shown ([`entry_shown`]); in an open
/// "Custom resources", the caption of each API group comes before its kinds (shown
/// once the group is open), so that Enter on it reaches them.
pub fn sidebar_entries(kinds: &KindList, kinds_ui: &KindsUi, screen: Screen) -> Vec<SidebarStop> {
    let mut stops = Vec::new();
    for section in tree(kinds) {
        let category = section.category;
        stops.push(SidebarStop::Section(category));
        let folded = kinds_ui.folded.contains(&category);
        let mut last_group: Option<&str> = None;
        for entry in &section.entries {
            // The captions are drawn only in an open section ([`super::sidebar`]).
            if let Some(kind) = entry.kind.filter(|kind| in_group(kind))
                && !folded
                && last_group != Some(kind.group.as_str())
            {
                last_group = Some(kind.group.as_str());
                stops.push(SidebarStop::Group(kind.group.clone()));
            }
            if entry_shown(kinds, kinds_ui, category, entry, screen) {
                stops.push(SidebarStop::Screen(entry.screen));
            }
        }
    }
    stops
}

/// The generic table page of `kind`.
pub fn kind_screen(view: &View, kind: ResourceId) -> Element {
    table::list_page(view, kind)
}

/// The Kubernetes name of a kind for the detail header (`Deployment`). A release is no
/// kind of Kubernetes: its name follows the language.
pub fn kind_name(view: &View, kind: Kind) -> String {
    match kind {
        _ if is_release(kind) => view.catalog().text(kd_catalog::compare::keys::RELEASE),
        Kind::Resource(id) => view
            .frame
            .kinds
            .get(id)
            .map_or_else(|| kind.as_str().to_string(), |known| known.name.clone()),
        other => other.as_str().to_string(),
    }
}

/// The catalog key of the text line of one Service port (kd-core
/// `kinds::network::keys::SERVICE_PORT`): the "Ports" section draws the ports instead.
const SERVICE_PORT: &str = "kinds.field.service_port";

/// The summary fields whose value is prose (a message, a sentence of the cluster): set
/// in the UI font; every other value is a name, an id, a version, a date or a number,
/// set in mono.
const PROSE_FIELDS: [&str; 8] = [
    AUTO_SYNC,
    kd_api::resources::argo::fields::HEALTH_MESSAGE,
    kd_api::resources::argo::fields::OPERATION_MESSAGE,
    kd_api::resources::argo::fields::CONDITION,
    kd_api::resources::argo::fields::RESOURCE,
    kd_api::resources::cert_manager::fields::READY_MESSAGE,
    kd_api::resources::cert_manager::fields::ISSUING,
    "kinds.field.event_message",
];

/// The value of a field and whether it is set in mono: a flag is a word, the one of the state
/// of a condition ("oui"); a time is written as every other time of the app; any other value
/// stays as it is in the object.
fn fact(view: &View, value: &str) -> (String, bool) {
    let catalog = view.catalog();
    let flag = |state| (catalog.text(condition_state_key(&state)), false);
    match value {
        "true" => return flag(ConditionState::True),
        "false" => return flag(ConditionState::False),
        _ => {}
    }
    let is_time = value.ends_with(" UTC") || value.ends_with('Z');
    let at = is_time
        .then(|| crate::why_chain::parse_utc(value))
        .flatten();
    let text = at.map_or_else(
        || value.to_string(),
        |at| catalog.date_time(at, view.frame.now),
    );
    (text, true)
}

/// What a Node offers and what it has ("940m / 4000m", "15360Mi / 15983Mi"), as the charts write
/// it: "15 Gi / 15,6 Gi", or the only one of the two that it says.
fn node_amounts(catalog: &Catalog, label: &str, value: &str) -> Option<String> {
    let (resource, unit) = match label {
        "kinds.field.node_cpu" => (Resource::Cpu, "m"),
        "kinds.field.node_memory" => (Resource::Memory, "Mi"),
        _ => return None,
    };
    let write = |text: &str| {
        let amount = text.strip_suffix(unit)?.parse().ok()?;
        Some(crate::ui::usage::short(catalog, resource, amount))
    };
    let amounts: Option<Vec<String>> = value.split(" / ").map(write).collect();
    Some(amounts?.join(" / "))
}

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
/// row), its conditions in the Conditions section, its resources that drift in the section
/// of their own, the `Ready` of a Certificate or an
/// issuer (the header badge and the Conditions section) and its message when that section
/// draws it.
fn shown_elsewhere(label: &str, value: &str, summary: &ResourceSummary, badges: bool) -> bool {
    use kd_api::resources::{argo::fields as argo, cert_manager::fields as cert};
    let ready = summary
        .conditions
        .iter()
        .find(|condition| condition.condition_type == "Ready");
    match label {
        argo::SYNC | argo::HEALTH => badges,
        argo::CONDITION => !summary.conditions.is_empty(),
        // "Ressources à regarder", under these lines.
        argo::RESOURCE | argo::MORE_RESOURCES => summary.application.is_some(),
        cert::READY => ready.is_some() || badges,
        cert::READY_MESSAGE => ready
            .filter(|ready| ready.status != ConditionState::True)
            .and_then(|ready| ready.message.as_deref())
            .is_some_and(|message| crate::text::display_safe(message) == value),
        _ => false,
    }
}

/// Whether the sections of its own lead the Overview of an object: its API version is then with
/// its properties, since it has no other key field.
pub(super) fn has_own_page(summary: &ResourceSummary) -> bool {
    summary.rollout.is_some() || summary.application_set.is_some()
}

/// The Overview part of an object of the generic browser: its API version and the key
/// fields of its kind (those the page shows nowhere else; prose and flags in the UI
/// font), the part of its group file, its declared ports (each with its forward), then its
/// conditions (for a kind that has some). The kind itself is in the line of facts of the
/// detail.
pub fn summary(view: &View, summary: &ResourceSummary) -> Element {
    let catalog = view.catalog();
    let key = view.ui.detail.as_ref().map(|detail| detail.key.clone());
    // The header draws the statuses of the row of the list beside the drawer.
    let scroll_top = view.ui.table(kd_api::view::TableId::Resources).scroll_top;
    let badges = key.as_ref().is_some_and(|key| {
        super::badges::find_row(&view.frame.kind_view.table, key, scroll_top).is_some()
    });
    let kind = key
        .as_ref()
        .and_then(|key| match key.kind {
            Kind::Resource(id) => view.frame.kinds.get(id),
            other => view.frame.kinds.by_kind(other),
        })
        .cloned();
    let mut fields = Vec::new();
    if !has_own_page(summary) {
        fields.push((
            catalog.text(kind_keys::SUMMARY_API_VERSION),
            summary.api_version.clone(),
            true,
        ));
    }
    if let (Some(kind), Some(key)) = (&kind, &key) {
        let facts = config::secret_facts(view, kind, key).into_iter();
        fields.extend(facts.map(|(label, value)| (label, value, true)));
    }
    fields.extend(
        summary
            .fields
            .iter()
            // The rules and subjects of the access kinds are drawn as tables by
            // `access.rs`.
            .filter(|field| !access::draws_field(&field.label))
            .filter(|field| !shown_elsewhere(&field.label, &field.value, summary, badges))
            // The "Ports" section draws the ports of a Service, one row each.
            .filter(|field| summary.ports.is_empty() || field.label != SERVICE_PORT)
            .map(|field| {
                let label = catalog.text(&field.label);
                if field.label == AUTO_SYNC {
                    return (label, crate::argo::auto_sync(catalog, &field.value), false);
                }
                if PROSE_FIELDS.contains(&field.label.as_str()) {
                    return (label, field.value.clone(), false);
                }
                if let Some(value) = node_amounts(catalog, &field.label, &field.value) {
                    return (label, value, true);
                }
                let (value, mono) = fact(view, &field.value);
                (label, value, mono)
            }),
    );
    let group_part = match &key {
        // What somebody asked of its values shows, whatever is known of the kinds.
        Some(key) if key.kind == Kind::Secret => config::secret_part(view),
        _ => kind
            .as_ref()
            .and_then(|kind| group_summary(view, kind, summary)),
    };
    let ports = key
        .as_ref()
        .filter(|_| !summary.ports.is_empty())
        .map(|key| super::ports::section(view, key, &summary.ports));
    // The first resources to look at of an Application.
    let watched = summary
        .application
        .as_deref()
        .and_then(|depth| super::argo_tabs::watch_section(view, depth));
    // The versions of a Deployment, each with the way back to it.
    let versions = key
        .as_ref()
        .filter(|key| kd_api::protected::is_deployment(key.kind))
        .map(|key| super::rollout::section(view, key));
    let conditions_title = catalog.text(kind_keys::SUMMARY_CONDITIONS);
    let show_conditions = !summary.metadata_only
        && !(summary.conditions.is_empty()
            && KINDS_WITHOUT_CONDITIONS.contains(&summary.kind_name.as_str()));
    rsx! {
        if !fields.is_empty() {
            dl { class: "kv",
                for (index , (label , value , mono)) in fields.into_iter().enumerate() {
                    div { key: "{index}", class: "kv-row",
                        dt { "{label}" }
                        dd { class: if mono { "mono" } else { "" }, "{value}" }
                    }
                }
            }
        }
        if let Some(part) = group_part {
            {part}
        }
        if let Some(ports) = ports {
            {ports}
        }
        if let Some(watched) = watched {
            {watched}
        }
        if show_conditions {
            section { class: "dsec",
                h3 { "{conditions_title}" }
                {conditions(view, &summary.conditions, calm(summary))}
            }
        }
        if let Some(versions) = versions {
            {versions}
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
        // A release has a page of its own ([`super::helm`]).
        KindCategory::Helm | KindCategory::Custom => None,
    }
}

/// The tone of a condition: `True` is good, `False` is critical, except for the
/// conditions where `True` is the bad state ([`true_is_bad`]).
pub(super) fn condition_tone(condition_type: &str, status: &ConditionState) -> StatusTone {
    match (status, true_is_bad(condition_type)) {
        (ConditionState::True, false) | (ConditionState::False, true) => StatusTone::Good,
        (ConditionState::True, true) | (ConditionState::False, false) => StatusTone::Critical,
        (ConditionState::Unknown, _) => StatusTone::Done,
    }
}

/// The tone of a condition with its reason: a Node that puts off the new size of a Pod tries again
/// by itself, and the Pod runs well until then.
pub(super) fn tone_of(condition: &ConditionView) -> StatusTone {
    let tone = condition_tone(&condition.condition_type, &condition.status);
    let is_put_off = condition.condition_type == "PodResizePending"
        && condition.reason.as_deref() == Some("Deferred");
    if is_put_off && tone == StatusTone::Critical {
        return StatusTone::Warning;
    }
    tone
}

/// The conditions of `summary` that say where it is, not how it goes: a paused canary is not
/// "Completed", and nothing is wrong; a Certificate is `Issuing` when its issuance fails too; an
/// autoscaler that has nothing to do is `ScalingLimited` by its minimum.
fn calm(summary: &ResourceSummary) -> &'static [&'static str] {
    if summary.rollout.is_some() {
        &["Paused", "Completed", "Healthy"]
    } else if summary.application_set.is_some() {
        &["RolloutProgressing"]
    } else {
        match summary.kind_name.as_str() {
            "ScaledObject" | "ScaledJob" => &["Paused", "Active"],
            "PersistentVolumeClaim" => &["Unused"],
            "Job" => &["Suspended"],
            "Certificate" => &["Issuing"],
            // One that runs a Pod or more is not "ScaledToZero".
            "HorizontalPodAutoscaler" => &["ScalingLimited", "ScaledToZero"],
            _ => &[],
        }
    }
}

/// The conditions of an object (same look as the conditions of a Pod). The ones of the types
/// `calm` have no tone.
fn conditions(view: &View, list: &[ConditionView], calm: &[&str]) -> Element {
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
            let calm = calm.contains(&condition.condition_type.as_str());
            let tone = if calm {
                StatusTone::Done
            } else {
                tone_of(condition)
            };
            let status = catalog.text(condition_state_key(&condition.status));
            let reason = condition
                .reason
                .as_deref()
                .map(|reason| display_safe(reason).into_owned());
            let message = condition
                .message
                .as_deref()
                .map(|message| display_safe(message).into_owned());
            let whole = crate::ui::detail::condition_title(&kind, message.as_deref());
            // The message of a condition in its bad state shows under it; any other only in
            // the tooltip of its row.
            let shown_message = message
                .clone()
                .filter(|_| !calm && tone != StatusTone::Good);
            let tone = tone.code();
            let reason = reason.unwrap_or_default();
            let at = condition
                .last_transition_at
                .map_or_else(String::new, |at| catalog.date_time(at, view.frame.now));
            rsx! {
                li {
                    key: "{index}",
                    class: "cond",
                    title: "{whole}",
                    span { class: "ct", i { class: "d0 {tone}", "aria-hidden": "true" } "{kind}" }
                    span { class: "cs", "{status}" }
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

    /// The message of a condition in its good state is only in a tooltip: its own line stays.
    #[test]
    fn the_message_of_a_certificate_is_on_the_page_once() {
        use kd_api::resources::cert_manager::fields::READY_MESSAGE;
        let key = crate::fixture::certificate("web");
        let detail = crate::fixture::resource_detail(key, Vec::new(), None);
        let kd_api::detail::DetailSummary::Resource(mut summary) = detail.summary else {
            panic!("a summary");
        };
        for (status, elsewhere) in [(ConditionState::True, false), (ConditionState::False, true)] {
            summary.conditions = vec![ConditionView {
                condition_type: "Ready".to_string(),
                status,
                reason: None,
                message: Some("said".to_string()),
                last_transition_at: None,
            }];
            assert_eq!(
                shown_elsewhere(READY_MESSAGE, "said", &summary, false),
                elsewhere,
                "{:?}",
                summary.conditions
            );
        }
    }

    /// These are fine when they are false.
    #[test]
    fn a_condition_that_is_false_in_its_good_state_is_no_failure() {
        for kind in ["Fallback", "InvalidRolloutConfig"] {
            assert_eq!(
                condition_tone(kind, &ConditionState::False),
                StatusTone::Good,
                "{kind}"
            );
            assert_eq!(
                condition_tone(kind, &ConditionState::True),
                StatusTone::Critical,
                "{kind}"
            );
        }
    }

    /// A condition that only says where the object is has no tone, whatever it says.
    #[test]
    fn a_condition_that_is_only_a_fact_has_no_tone() {
        let key = crate::fixture::certificate("web");
        let detail = crate::fixture::resource_detail(key, Vec::new(), None);
        let kd_api::detail::DetailSummary::Resource(mut summary) = detail.summary else {
            panic!("a summary");
        };
        for (kind, facts) in [
            ("ScaledObject", &["Paused", "Active"][..]),
            ("ScaledJob", &["Paused", "Active"]),
            ("PersistentVolumeClaim", &["Unused"]),
            ("Job", &["Suspended"]),
            ("Certificate", &["Issuing"]),
            // At its minimum, at its maximum, at zero or not: all are where it was told to be.
            (
                "HorizontalPodAutoscaler",
                &["ScalingLimited", "ScaledToZero"],
            ),
        ] {
            summary.kind_name = kind.to_string();
            let calm = calm(&summary);
            for fact in facts {
                assert!(calm.contains(fact), "{kind} {fact}");
            }
            assert!(!calm.contains(&"Ready"), "{kind}");
        }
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

    fn builtin(group: &str, plural: &str, name: &str, category: KindCategory) -> ResourceKind {
        ResourceKind {
            category,
            ..custom(group, plural, name)
        }
    }

    /// The button of a CustomResourceDefinition opens the list its entry of the sidebar opens.
    #[test]
    fn the_table_of_a_definition_is_the_one_of_the_sidebar() {
        let secrets = ResourceKind {
            kind: Kind::ExternalSecret,
            ..custom("external-secrets.io", "externalsecrets", "ExternalSecret")
        };
        let stores = ResourceKind {
            kind: Kind::SecretStore,
            ..custom("external-secrets.io", "secretstores", "SecretStore")
        };
        for (kind, screen) in [
            (&secrets, Screen::ExternalSecrets),
            (&stores, Screen::Kind(stores.id)),
        ] {
            let mut ui = crate::state::UiState::default();
            let _ = cluster::open_table(&mut ui, kind);
            assert_eq!(ui.screen, screen, "{}", kind.name);
            assert_eq!(ui.sidebar_cursor, screen, "{}", kind.name);
        }
    }

    /// The tree of the sidebar is the Lens one: "Cluster" (the dashboard, Issues, then
    /// its kinds), "Workloads" (Pods first), "Config", "Network" (its kinds, then the
    /// port-forwards), "Custom resources" (the CRDs first, then the kinds by group). Each
    /// screen has one entry: ExternalSecrets opens the External Secrets view,
    /// Applications and Certificates their tables. A kind the user cannot list has none,
    /// and a section without entry is left out.
    #[test]
    fn the_tree_follows_lens_with_one_entry_per_screen() {
        let pods = ResourceKind {
            kind: Kind::Pod,
            dedicated_page: true,
            ..builtin("", "pods", "Pod", KindCategory::Workloads)
        };
        let deployments = builtin("apps", "deployments", "Deployment", KindCategory::Workloads);
        let jobs = builtin("batch", "jobs", "Job", KindCategory::Workloads);
        let services = builtin("", "services", "Service", KindCategory::Network);
        let configmaps = ResourceKind {
            can_list: false,
            ..builtin("", "configmaps", "ConfigMap", KindCategory::Config)
        };
        let nodes = builtin("", "nodes", "Node", KindCategory::Cluster);
        let events = builtin("", "events", "Event", KindCategory::Cluster);
        let crd = builtin(
            "apiextensions.k8s.io",
            "customresourcedefinitions",
            "CustomResourceDefinition",
            KindCategory::Cluster,
        );
        let applications = custom("argoproj.io", "applications", "Application");
        let certificates = custom("cert-manager.io", "certificates", "Certificate");
        let externalsecrets = ResourceKind {
            kind: Kind::ExternalSecret,
            ..custom("external-secrets.io", "externalsecrets", "ExternalSecret")
        };
        let kinds = KindList {
            kinds: vec![
                pods.clone(),
                deployments.clone(),
                jobs.clone(),
                services.clone(),
                configmaps,
                nodes.clone(),
                events.clone(),
                crd.clone(),
                applications.clone(),
                certificates.clone(),
                externalsecrets,
            ],
            ..KindList::default()
        };
        let tree: Vec<(KindCategory, Vec<Screen>)> = tree(&kinds)
            .into_iter()
            .map(|section| {
                let screens = section.entries.iter().map(|entry| entry.screen).collect();
                (section.category, screens)
            })
            .collect();
        assert_eq!(
            tree,
            vec![
                (
                    KindCategory::Cluster,
                    vec![
                        Screen::Overview,
                        Screen::Issues,
                        Screen::Changes,
                        Screen::Kind(nodes.id),
                        Screen::Kind(events.id),
                    ]
                ),
                (
                    KindCategory::Workloads,
                    vec![
                        Screen::Sizing,
                        Screen::Pods,
                        Screen::Kind(deployments.id),
                        Screen::Kind(jobs.id),
                    ]
                ),
                (
                    KindCategory::Network,
                    vec![
                        Screen::Talk,
                        Screen::Kind(services.id),
                        Screen::PortForwards
                    ]
                ),
                (KindCategory::Access, vec![Screen::Access]),
                (
                    KindCategory::Custom,
                    vec![
                        Screen::Kind(crd.id),
                        Screen::Kind(applications.id),
                        Screen::Kind(certificates.id),
                        Screen::ExternalSecrets,
                    ]
                ),
            ]
        );
        let screens: Vec<Screen> = tree
            .iter()
            .flat_map(|(_, screens)| screens.clone())
            .collect();
        let unique: std::collections::BTreeSet<String> =
            screens.iter().map(|screen| format!("{screen:?}")).collect();
        assert_eq!(unique.len(), screens.len(), "one entry per screen");

        // Before the discovery: the fixed entries only.
        let empty: Vec<(KindCategory, Vec<Screen>)> = super::tree(&KindList::default())
            .into_iter()
            .map(|section| {
                let screens = section.entries.iter().map(|entry| entry.screen).collect();
                (section.category, screens)
            })
            .collect();
        assert_eq!(
            empty,
            vec![
                (
                    KindCategory::Cluster,
                    vec![Screen::Overview, Screen::Issues, Screen::Changes]
                ),
                (KindCategory::Workloads, vec![Screen::Sizing, Screen::Pods]),
                (
                    KindCategory::Network,
                    vec![Screen::Talk, Screen::PortForwards]
                ),
                (KindCategory::Access, vec![Screen::Access]),
            ]
        );
    }

    /// The page "Scan results" has its entry once the cluster serves the reports of one of the
    /// tools (X4), whichever it is; the kinds of the reports alone stay in the custom resources.
    #[test]
    fn the_scan_results_have_an_entry_once_a_scanner_is_there() {
        let workloads = |kinds: Vec<ResourceKind>| {
            let kinds = KindList {
                kinds,
                ..KindList::default()
            };
            super::tree(&kinds)
                .into_iter()
                .find(|section| section.category == KindCategory::Workloads)
                .map(|section| {
                    let screens = section.entries.iter().map(|entry| entry.screen);
                    screens.collect::<Vec<_>>()
                })
                .expect("the workloads")
        };
        for (group, plural, name) in [
            (
                "aquasecurity.github.io",
                "vulnerabilityreports",
                "VulnerabilityReport",
            ),
            ("wgpolicyk8s.io", "policyreports", "PolicyReport"),
            ("openreports.io", "reports", "Report"),
            ("kyverno.io", "clusterpolicies", "ClusterPolicy"),
            (
                "templates.gatekeeper.sh",
                "constrainttemplates",
                "ConstraintTemplate",
            ),
        ] {
            // The images are on the page of the scans, the rules on their own.
            let page = if name == "VulnerabilityReport" {
                Screen::Scans
            } else {
                Screen::Compliance
            };
            assert_eq!(
                workloads(vec![custom(group, plural, name)]),
                [Screen::Sizing, page, Screen::Pods],
                "{plural}"
            );
        }
        assert_eq!(
            workloads(vec![custom(
                "cert-manager.io",
                "certificates",
                "Certificate"
            )]),
            [Screen::Sizing, Screen::Pods]
        );
    }

    /// Every section starts open; a custom resource group starts folded, its caption a
    /// stop of the cursor, and the screen shown opens its group (the External Secrets
    /// view opens `external-secrets.io`); a folded section keeps only the entry of the
    /// screen shown, and no caption.
    #[test]
    fn sections_start_open_and_the_screen_shown_opens_its_group() {
        let externalsecrets = ResourceKind {
            kind: Kind::ExternalSecret,
            ..custom("external-secrets.io", "externalsecrets", "ExternalSecret")
        };
        let certificates = custom("cert-manager.io", "certificates", "Certificate");
        let kinds = KindList {
            kinds: vec![certificates.clone(), externalsecrets],
            ..KindList::default()
        };
        let mut kinds_ui = KindsUi::default();
        assert!(kinds_ui.folded.is_empty(), "every section starts open");

        let entries = sidebar_entries(&kinds, &kinds_ui, Screen::Pods);
        assert_eq!(
            entries,
            vec![
                SidebarStop::Section(KindCategory::Cluster),
                Screen::Overview.into(),
                Screen::Issues.into(),
                Screen::Changes.into(),
                SidebarStop::Section(KindCategory::Workloads),
                Screen::Sizing.into(),
                Screen::Pods.into(),
                SidebarStop::Section(KindCategory::Network),
                Screen::Talk.into(),
                Screen::PortForwards.into(),
                SidebarStop::Section(KindCategory::Access),
                Screen::Access.into(),
                SidebarStop::Section(KindCategory::Custom),
                SidebarStop::Group("cert-manager.io".to_string()),
                SidebarStop::Group("external-secrets.io".to_string()),
            ],
            "the groups start folded, their captions stops"
        );

        let entries = sidebar_entries(&kinds, &kinds_ui, Screen::ExternalSecrets);
        assert!(entries.contains(&Screen::ExternalSecrets.into()));
        assert!(!entries.contains(&Screen::Kind(certificates.id).into()));
        kinds_ui.open_groups.insert("cert-manager.io".to_string());
        let entries = sidebar_entries(&kinds, &kinds_ui, Screen::Pods);
        let caption = entries
            .iter()
            .position(|stop| *stop == SidebarStop::Group("cert-manager.io".to_string()));
        let entry = entries
            .iter()
            .position(|stop| *stop == Screen::Kind(certificates.id));
        assert_eq!(
            entry,
            caption.map(|at| at + 1),
            "an open group lists its kinds under its caption"
        );

        // Folded, a section keeps only the entry of the screen shown.
        kinds_ui.folded.insert(KindCategory::Custom);
        kinds_ui.folded.insert(KindCategory::Cluster);
        let entries = sidebar_entries(&kinds, &kinds_ui, Screen::Issues);
        assert!(!entries.contains(&Screen::Kind(certificates.id).into()));
        assert!(entries.contains(&Screen::Issues.into()));
        assert!(!entries.contains(&Screen::Overview.into()));
        let custom_at = entries
            .iter()
            .position(|stop| *stop == SidebarStop::Section(KindCategory::Custom));
        assert_eq!(custom_at, Some(entries.len() - 1));
    }
}
