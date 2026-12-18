//! The sidebar (Triage, `docs/design/triage/`): full height on the window background,
//! the macOS traffic lights in its top 44 px (a window drag area), then
//!
//! - the context switcher: a mark, the context name and two chevrons; it opens the
//!   context picker, and stays usable over the dialogs (rule L4).
//!   Before the first pick (no context open) it reads "? Aucun contexte", the Overview
//!   and Issues entries are dimmed and inert, and no other entry shows;
//! - "Search or run…" (⌘K): it opens the command palette ([`super::palette`]);
//! - the tree of Lens ([`super::kinds::tree`]), one section per category, each open
//!   until its title folds it: "Cluster" (the dashboard, Issues, Nodes, Namespaces,
//!   Events, then APIServices, FlowSchemas and PriorityLevelConfigurations),
//!   "Workloads" (Pods first), "Config", "Network" (its kinds, then
//!   "Redirections de port", the page of the port-forwards), "Storage", "Access
//!   control", "Custom resources" (the CRDs, then one folded caption per API group; the
//!   ExternalSecrets entry opens the External Secrets view). Each screen has one entry;
//!   a kind the cluster does not serve, or that the user cannot list, has none;
//! - the foot ([`super::foot`]): the assistant entry (⌘J), the connection, the language
//!   button, the "⋯" menu.
//!
//! The keyboard cursor (j/k) walks the section titles, the group captions and the
//! entries shown; Enter on a title or a caption folds or opens its section or group (←
//! folds, → opens).
//!
//! An entry shows its failing count in critical text, or else its watch count in
//! warning text, read from what the app already has: the dashboard summary (failing
//! Pods, degraded Deployments, NotReady nodes, pending claims), the ESO KPIs, the
//! periodic readings of Argo CD Applications and cert-manager Certificates, else the
//! rows of their table while it is open; the port-forwards their number running. A
//! folded section or group shows the counts of the entries it hides, added up. No
//! count otherwise.

use dioxus::prelude::*;
use kd_api::resources::{KindCategory, ResourceId, argo, cert_manager};
use kd_api::rows::EsoSyncState;
use kd_catalog::keys;
use kd_catalog::overview::keys as ov_keys;

use super::kinds::Entry;
use super::{View, icons, picker};
use crate::keys::{Effect, FocusTarget, close_picker, focus_region, open_picker};
use crate::picker::default_highlight;
use crate::state::{Region, Screen, SidebarStop};
use crate::text::display_safe;

/// The sidebar.
pub fn render(view: &View) -> Element {
    let has_focus = view.ui.focus == Region::Sidebar;
    let class = if has_focus { "side has-focus" } else { "side" };
    let inert = super::behind_inert(view);
    let focus_view = view.clone();
    let mut handle = view.handles.sidebar;
    let items = entries(view);
    // Before the first pick the picker is the main panel and its field keeps the focus:
    // a press on the list (its dimmed entries take no pointer event) does not take it.
    let keeps_field = view.ui.picker.open && view.ui.picker.pinned;
    rsx! {
        aside { class: class,
            // The traffic lights sit here; a press drags the window.
            div {
                class: "side-top",
                onmousedown: move |_| dioxus::desktop::window().drag(),
            }
            {switcher(view)}
            // Before the first pick (frame A7) the picker is the main panel: no search
            // row (⌘K still opens the palette).
            if !view.frame.no_context() {
                {search_row(view, inert)}
            }
            nav {
                class: "side-nav",
                tabindex: "0",
                "inert": inert,
                onmounted: move |event| handle.set(Some(event.data())),
                onmousedown: move |event| {
                    if keeps_field {
                        event.prevent_default();
                    }
                },
                onfocus: move |_| focus_view.update(nav_focused),
                {items.into_iter()}
            }
            {super::foot::render(view)}
        }
    }
}

/// The list of the sidebar got the DOM focus (a click, Tab): the sidebar becomes the
/// focused region. Before the first pick the picker is the main panel and its keys work
/// from its field only: the field takes the focus back and the region stays (after the
/// pick, the focus goes to the list as usual).
fn nav_focused(ui: &mut crate::state::UiState) -> Vec<Effect> {
    if ui.picker.open && ui.picker.pinned {
        return vec![Effect::Focus(FocusTarget::PickerSearch)];
    }
    if ui.focus == Region::Sidebar {
        return Vec::new();
    }
    let mut effects = focus_region(ui, Region::Sidebar);
    effects.retain(|effect| *effect != Effect::Focus(FocusTarget::Sidebar));
    effects
}

/// The context switcher: the mark (the first letter of the context), its name (the
/// warning icon after it for a look-alike) and two chevrons. A click opens the context picker on the current context, or closes it. Before the
/// first pick: "?" and "Aucun contexte" (the picker is already the main panel).
fn switcher(view: &View) -> Element {
    let open = view.ui.picker.open;
    let Some(current) = view.frame.current_context() else {
        return no_context_switcher(view);
    };
    let catalog = view.catalog();
    let name = display_safe(&current.name).into_owned();
    let host = display_safe(&current.server).into_owned();
    let mark: String = name
        .chars()
        .find(|letter| letter.is_alphanumeric())
        .map(|letter| letter.to_uppercase().collect())
        .unwrap_or_default();
    // A look-alike: its name with its hidden characters as their code, the warning
    // icon (the word for a screen reader, the reason in its tooltip).
    let twin = crate::picker::has_look_alike(&view.frame.contexts, &current.name);
    let title = picker::name_text(&current.name, twin);
    let parts = picker::name_element(&current.name, twin);
    let marker = twin.then(|| {
        let word = catalog.text(keys::CONTEXT_LOOK_ALIKE);
        let tip = catalog.text(keys::CONTEXT_LOOK_ALIKE_TIP);
        rsx! {
            span { class: "twin", role: "img", "aria-label": "{word}", title: "{tip}",
                {icons::alert_triangle(13)}
            }
        }
    });
    let class = if open { "ctx open" } else { "ctx" };
    let expanded = if open { "true" } else { "false" };
    let click_view = view.clone();
    rsx! {
        button {
            class: class,
            r#type: "button",
            title: "{title} · {host}",
            "aria-haspopup": "listbox",
            "aria-expanded": expanded,
            onclick: move |_| toggle_picker(&click_view),
            span { class: "mark", "aria-hidden": "true", "{mark}" }
            span { class: "name", {parts} }
            {marker}
            {icons::chevrons_up_down(14)}
        }
    }
}

/// The switcher before the first pick: "?" and "Aucun contexte", in tertiary text. A
/// click gives the focus to the field of the picker.
fn no_context_switcher(view: &View) -> Element {
    let label = view.catalog().text(keys::SIDEBAR_NO_CONTEXT);
    let click_view = view.clone();
    rsx! {
        button {
            class: "ctx none",
            r#type: "button",
            title: "{label}",
            onclick: move |_| toggle_picker(&click_view),
            span { class: "mark", "aria-hidden": "true", "?" }
            span { class: "name", "{label}" }
        }
    }
}

/// "Search or run…" with its ⌘K keycap: opens the command palette, as ⌘K does (`/`
/// keeps focusing the filter of the list shown).
fn search_row(view: &View, inert: Option<&'static str>) -> Element {
    let label = view.catalog().text(keys::SIDEBAR_SEARCH);
    let search_view = view.clone();
    rsx! {
        button {
            class: "search",
            r#type: "button",
            "inert": inert,
            onclick: move |_| open_palette(&search_view),
            {icons::search(14)}
            span { class: "ph", "{label}" }
            span { class: "kbd", "⌘K" }
        }
    }
}

/// The search row: the palette opens (the context picker closes first).
fn open_palette(view: &View) {
    view.update(|ui| {
        if ui.palette.open {
            return Vec::new();
        }
        crate::palette::open_palette(ui, crate::palette::PaletteMode::Search)
    });
}

/// Opens the picker on the current context, or closes it (a pinned picker only takes
/// the focus back).
fn toggle_picker(view: &View) {
    let highlighted = default_highlight(&view.frame.contexts);
    view.update(move |ui| {
        if ui.picker.pinned {
            vec![Effect::Focus(FocusTarget::PickerSearch)]
        } else if ui.picker.open {
            close_picker(ui)
        } else {
            open_picker(ui, highlighted)
        }
    });
}

/// The entries of the sidebar, in order. Every item of this list is keyed: an absent
/// entry or section is left out, never drawn as an empty node (a list that mixes keyed
/// and unkeyed nodes breaks the diff of Dioxus when an entry appears, as when the kinds
/// of a discovery arrive).
fn entries(view: &View) -> Vec<Element> {
    if view.frame.no_context() {
        // Before the first pick: the two first entries, dimmed and inert.
        return vec![
            idle_entry(view, Screen::Overview),
            idle_entry(view, Screen::Issues),
        ];
    }
    super::kinds::tree(&view.frame.kinds)
        .iter()
        .map(|tree_section| section(view, tree_section))
        .collect()
}

/// The count of an entry (also shown by "Aller à" of the palette).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Count {
    /// The number shown.
    pub(crate) value: u64,
    /// Its class: `bad` (critical text), `warn` (warning text), or none (tertiary).
    pub(crate) tone: &'static str,
    /// What it counts, in its tooltip.
    pub(crate) title: Option<String>,
}

/// The count of an entry: the failing objects in critical text, else the objects to
/// watch in warning text; `None` when both are 0 or unknown.
fn status_count(view: &View, failing: u64, watch: u64) -> Option<Count> {
    let catalog = view.catalog();
    if failing > 0 {
        let title = catalog.text_with(keys::SIDEBAR_FAILING, &[("count", &catalog.count(failing))]);
        return Some(Count {
            value: failing,
            tone: "bad",
            title: Some(title),
        });
    }
    (watch > 0).then(|| Count {
        value: watch,
        tone: "warn",
        title: Some(catalog.text_count(ov_keys::HEALTH_WATCH, watch, &[])),
    })
}

/// The count of the entry of `screen`.
pub(crate) fn screen_count(view: &View, screen: Screen) -> Option<Count> {
    let summary = view.data.overview_summary.as_deref();
    match screen {
        Screen::Pods => {
            let failing = summary.map_or(0, |summary| summary.pods.counts.failing());
            status_count(view, u64::from(failing), 0)
        }
        Screen::ExternalSecrets => status_count(view, u64::from(failing_external_secrets(view)), 0),
        Screen::Issues => {
            // The list arrives once its subscription runs (from the first pick, for the
            // session): the count shows on every screen.
            let list = view
                .data
                .issues
                .as_deref()
                .filter(|_| view.data.issues_sent.is_some())?;
            if list.pods == kd_api::Freshness::Untracked {
                return None;
            }
            let open = u64::from(list.counts.open());
            let tone = if list.counts.critical > 0 {
                "bad"
            } else {
                "warn"
            };
            (open > 0).then_some(Count {
                value: open,
                tone,
                title: None,
            })
        }
        Screen::PortForwards => {
            let running = crate::port_forward::running(&view.frame.status.forwards);
            (running > 0).then(|| Count {
                value: u64::try_from(running).unwrap_or(u64::MAX),
                tone: "",
                title: None,
            })
        }
        Screen::Kind(id) => kind_count(view, id),
        Screen::Overview => None,
    }
}

/// The count of the entry of a kind: the degraded Deployments (some replica
/// unavailable, to watch, as the Deployments list tones them), the NotReady nodes and
/// the pending claims (to watch), from the dashboard summary; the Applications and
/// Certificates from their periodic readings, else from the rows of their table while
/// it is open.
fn kind_count(view: &View, id: ResourceId) -> Option<Count> {
    let summary = view.data.overview_summary.as_deref();
    let kinds = summary.map(|summary| &summary.kinds);
    if id == crate::overview::kinds::deployments() {
        let deployments = kinds?.deployments.value()?;
        return status_count(view, 0, u64::from(deployments.degraded));
    }
    if id == crate::overview::kinds::nodes() {
        let nodes = kinds?.nodes.value()?;
        return status_count(view, 0, u64::from(nodes.not_ready));
    }
    if id == crate::overview::kinds::persistent_volume_claims() {
        let claims = kinds?.persistent_volume_claims.value()?;
        return status_count(view, 0, u64::from(claims.pending));
    }
    let kind_view = &view.frame.kind_view;
    if id == argo::applications() {
        // The periodic reading first, even while the table is open (one source, the
        // numbers of the Issues screen); the rows of the table before a reading.
        if let Some(apps) = kinds.and_then(|kinds| kinds.applications.value()) {
            return status_count(
                view,
                u64::from(apps.degraded) + u64::from(apps.missing),
                u64::from(apps.out_of_sync),
            );
        }
        if kind_view.kind != Some(id) {
            return None;
        }
        let stats = crate::argo::stats(kind_view);
        return status_count(
            view,
            u64::from(stats.degraded),
            u64::from(stats.out_of_sync),
        );
    }
    if id == cert_manager::certificates() {
        if let Some(certs) = kinds.and_then(|kinds| kinds.certificates.value()) {
            return status_count(view, u64::from(certs.not_ready), u64::from(certs.expiring));
        }
        if kind_view.kind != Some(id) {
            return None;
        }
        let stats = crate::cert_manager::stats(kind_view, view.frame.now);
        return status_count(view, u64::from(stats.not_ready), u64::from(stats.soon));
    }
    None
}

/// The count of a folded section or group: the counts of the entries it hides, added
/// up (failing first, else to watch). The Issues entry counts issues, not objects: it
/// is left out.
fn hidden_count<'a>(view: &View, screens: impl Iterator<Item = &'a Screen>) -> Option<Count> {
    let (mut failing, mut watch) = (0u64, 0u64);
    for screen in screens.filter(|screen| **screen != Screen::Issues) {
        match screen_count(view, *screen) {
            Some(Count {
                value, tone: "bad", ..
            }) => failing += value,
            Some(Count {
                value,
                tone: "warn",
                ..
            }) => watch += value,
            _ => {}
        }
    }
    status_count(view, failing, watch)
}

/// The number of failing ExternalSecrets: from the ESO KPIs when the core sent them,
/// else counted in the published view.
fn failing_external_secrets(view: &View) -> u32 {
    if let Some(kpis) = &view.data.eso_kpis {
        return kpis.failing;
    }
    let failing = view
        .frame
        .external_secrets
        .rows
        .iter()
        .filter(|row| row.state == EsoSyncState::Failing)
        .count();
    u32::try_from(failing).unwrap_or(u32::MAX)
}

/// The count of an entry, drawn at its right end.
fn count_element(view: &View, count: Option<Count>) -> Element {
    let Some(count) = count else {
        return rsx! {};
    };
    let class = if count.tone.is_empty() {
        "n".to_string()
    } else {
        format!("n {}", count.tone)
    };
    let value = view.catalog().count(count.value);
    rsx! {
        span { class: "{class}", title: count.title, "{value}" }
    }
}

/// The CSS class of an entry: active when its screen is shown, the keyboard cursor
/// when the sidebar has the focus.
fn entry_class(view: &View, screen: Screen, base: &str) -> String {
    let mut class = String::from(base);
    if view.ui.screen == screen {
        class.push_str(" active");
    }
    if view.ui.sidebar_cursor == screen {
        class.push_str(" cursor");
    }
    class
}

/// Shows `screen` from a click on its entry: the cursor follows, the list takes the
/// focus. A context picker that can close (a context is open) closes first, so that
/// the screen clicked is shown; a pinned one (no context yet) stays, and nothing moves.
fn open_screen(view: &View, screen: Screen) {
    view.update(move |ui| entry_clicked(ui, screen));
}

/// The state change of a click on the entry of `screen` ([`open_screen`]).
fn entry_clicked(ui: &mut crate::state::UiState, screen: Screen) -> Vec<Effect> {
    if ui.picker.open {
        if ui.picker.pinned {
            return Vec::new();
        }
        ui.picker = crate::state::PickerState::default();
    }
    crate::keys::go_to(ui, screen)
}

/// The label of an entry: the name of its screen, or the label of its kind (a kind name
/// stays in English). "Aller à" of the palette shows the same.
pub(crate) fn entry_label(view: &View, entry: &Entry<'_>) -> String {
    let catalog = view.catalog();
    match (entry.screen, entry.kind) {
        (Screen::Overview, _) => catalog.text(ov_keys::NAV),
        (Screen::Issues, _) => catalog.text(kd_catalog::issues::keys::TITLE),
        (Screen::Pods, _) => catalog.text(keys::NAV_PODS),
        (Screen::PortForwards, _) => catalog.text(keys::PORT_FORWARD_SECTION),
        (Screen::ExternalSecrets, _) => catalog.text(keys::NAV_EXTERNAL_SECRETS),
        (Screen::Kind(_), Some(kind)) => catalog.kind_label(kind),
        (Screen::Kind(_), None) => String::new(),
    }
}

/// The DOM key of an entry (unique in the sidebar: each screen has one entry).
fn entry_key(screen: Screen) -> String {
    match screen {
        Screen::Overview => "overview".to_string(),
        Screen::Issues => "issues".to_string(),
        Screen::Pods => "pods".to_string(),
        Screen::ExternalSecrets => "eso".to_string(),
        Screen::PortForwards => "port-forwards".to_string(),
        Screen::Kind(id) => format!("kind-{}", id.0),
    }
}

/// An entry of a section, indented under its title: its label and its count.
fn entry_element(view: &View, entry: &Entry<'_>) -> Element {
    let screen = entry.screen;
    let label = entry_label(view, entry);
    let class = entry_class(view, screen, "nav kind");
    let count = count_element(view, screen_count(view, screen));
    let click_view = view.clone();
    let key = entry_key(screen);
    rsx! {
        div {
            key: "{key}",
            class: "{class}",
            onclick: move |_| open_screen(&click_view, screen),
            span { class: "nl", "{label}" }
            {count}
        }
    }
}

/// An entry before the first pick (Overview, Issues): dimmed, inert, no count.
fn idle_entry(view: &View, screen: Screen) -> Element {
    let catalog = view.catalog();
    let (key, label, icon) = match screen {
        Screen::Issues => (
            "issues",
            catalog.text(kd_catalog::issues::keys::TITLE),
            icons::inbox(15),
        ),
        _ => ("overview", catalog.text(ov_keys::NAV), icons::overview(15)),
    };
    rsx! {
        div { key: "{key}", class: "nav idle", "aria-disabled": "true",
            {icon}
            span { class: "nl", "{label}" }
        }
    }
}

/// One section of the tree, keyed by its category. Its title folds or opens it; a
/// folded section still lists the entry of the screen shown, and its title shows the
/// counts of the entries it hides. The entries of "Custom resources" but the CRDs sit
/// under the caption of their API group.
fn section(view: &View, tree_section: &super::kinds::Section<'_>) -> Element {
    let catalog = view.catalog();
    let kinds = &view.frame.kinds;
    let category = tree_section.category;
    let title = catalog.category_label(category);
    let folded = view.ui.kinds.folded.contains(&category);
    let custom = category == KindCategory::Custom;
    let shown = |entry: &Entry<'_>| {
        super::kinds::entry_shown(kinds, &view.ui.kinds, category, entry, view.ui.screen)
    };
    let hidden = tree_section
        .entries
        .iter()
        .filter(|entry| !shown(entry))
        .map(|entry| &entry.screen);
    let count = count_element(
        view,
        if folded {
            hidden_count(view, hidden)
        } else {
            None
        },
    );
    let mut entries: Vec<Element> = Vec::new();
    let mut last_group: Option<&str> = None;
    for entry in &tree_section.entries {
        let grouped = entry.kind.filter(|kind| super::kinds::in_group(kind));
        if let Some(kind) = grouped
            && !folded
            && last_group != Some(kind.group.as_str())
        {
            last_group = Some(kind.group.as_str());
            let open = super::kinds::group_open(kinds, &view.ui.kinds, &kind.group, view.ui.screen);
            let group_count = (!open).then(|| {
                let screens: Vec<Screen> = tree_section
                    .entries
                    .iter()
                    .filter(|other| other.kind.is_some_and(|other| other.group == kind.group))
                    .map(|other| other.screen)
                    .collect();
                hidden_count(view, screens.iter())
            });
            entries.push(group_entry(view, &kind.group, open, group_count.flatten()));
        }
        if shown(entry) {
            entries.push(entry_element(view, entry));
        }
    }
    let mut class = String::from(match (custom, folded) {
        (true, true) => "nav-title custom folded",
        (true, false) => "nav-title custom",
        (false, true) => "nav-title folded",
        (false, false) => "nav-title",
    });
    // The keyboard cursor rests on the title: Enter opens or folds the section.
    if view.ui.sidebar_cursor == SidebarStop::Section(category) {
        class.push_str(" cursor");
    }
    let expanded = if folded { "false" } else { "true" };
    let toggle_view = view.clone();
    let key = category.as_str();
    rsx! {
        div { key: "{key}", class: "nav-section",
            button {
                class: "{class}",
                r#type: "button",
                "aria-expanded": expanded,
                onclick: move |_| {
                    toggle_view
                        .update(move |ui| {
                            if !ui.kinds.folded.remove(&category) {
                                ui.kinds.folded.insert(category);
                            }
                            Vec::new()
                        })
                },
                if custom {
                    {icons::chevron_right(15)}
                } else {
                    {category_icon(category)}
                }
                span { class: "nl", "{title}" }
                {count}
                if !custom {
                    span { class: "arrow", {icons::chevron(12)} }
                }
            }
            {entries.into_iter()}
        }
    }
}

/// The caption of a custom resource group ("external-secrets.io"): a click opens or
/// folds its kinds, and so does Enter (or → and ←) with the keyboard cursor on it.
/// Groups start folded; a folded one shows the counts of its kinds.
fn group_entry(view: &View, group: &str, open: bool, count: Option<Count>) -> Element {
    let label = display_safe(group).into_owned();
    let mut class = String::from(if open {
        "nav-group"
    } else {
        "nav-group folded"
    });
    // The keyboard cursor rests on the caption.
    if matches!(&view.ui.sidebar_cursor, SidebarStop::Group(at) if at == group) {
        class.push_str(" cursor");
    }
    let expanded = if open { "true" } else { "false" };
    let count = count_element(view, count);
    let group = group.to_string();
    let toggle_view = view.clone();
    rsx! {
        button {
            key: "group-{label}",
            class: "{class}",
            r#type: "button",
            title: "{label}",
            "aria-expanded": expanded,
            onclick: move |_| {
                let group = group.clone();
                toggle_view
                    .update(move |ui| {
                        if !ui.kinds.open_groups.remove(&group) {
                            ui.kinds.open_groups.insert(group);
                        }
                        Vec::new()
                    })
            },
            span { class: "arrow", {icons::chevron(10)} }
            span { class: "nl", "{label}" }
            {count}
        }
    }
}

/// The icon of a section.
fn category_icon(category: KindCategory) -> Element {
    match category {
        KindCategory::Workloads => icons::workloads(15),
        KindCategory::Network => icons::network(15),
        KindCategory::Config => icons::config(15),
        KindCategory::Storage => icons::storage(15),
        KindCategory::Cluster => icons::cluster(15),
        KindCategory::Access => icons::access(15),
        KindCategory::Custom => icons::layers(15),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;

    use dioxus::dioxus_core::ScopeId;
    use kd_api::Kind;
    use kd_api::overview::OverviewSummary;
    use kd_api::resources::{KindList, ResourceId, ResourceKind};
    use kd_catalog::Catalog;

    use super::*;
    use crate::fixture;
    use crate::source::Source;
    use crate::state::UiState;
    use crate::ui::{AppContext, Handles, WashTracker};

    /// A click on an entry while the picker is open with a context closes it and shows
    /// the screen, its list taking the focus; with no context (pinned) nothing moves.
    #[test]
    fn an_entry_click_closes_a_picker_that_can_close() {
        let mut ui = UiState::default();
        let _ = crate::picker::open_picker(&mut ui, Some("prod-eu-west".to_string()));
        let effects = entry_clicked(&mut ui, Screen::Pods);
        assert!(!ui.picker.open);
        assert_eq!(ui.screen, Screen::Pods);
        assert!(
            effects.contains(&Effect::Focus(FocusTarget::Table)),
            "{effects:?}"
        );
        let mut ui = UiState::default();
        ui.picker.pinned = true;
        let _ = crate::picker::open_picker(&mut ui, None);
        let before = ui.screen;
        assert!(entry_clicked(&mut ui, Screen::Overview).is_empty());
        assert!(ui.picker.open);
        assert_eq!(ui.screen, before);
    }

    /// The list of the sidebar takes the focus (a click, even on a dimmed entry before
    /// the first pick, lands on it): over the pinned picker the field takes it back and
    /// the region stays, so that the first pick sends the focus to the list; with a
    /// context open the sidebar becomes the focused region.
    #[test]
    fn the_pinned_picker_keeps_the_focus_when_the_list_takes_it() {
        let mut ui = UiState::default();
        ui.picker.pinned = true;
        let _ = crate::picker::open_picker(&mut ui, None);
        let region = ui.focus;
        assert_ne!(region, Region::Sidebar);
        assert_eq!(
            nav_focused(&mut ui),
            vec![Effect::Focus(FocusTarget::PickerSearch)]
        );
        assert_eq!(ui.focus, region);
        assert!(ui.picker.open && ui.picker.pinned);

        let mut ui = UiState::default();
        let effects = nav_focused(&mut ui);
        assert_eq!(ui.focus, Region::Sidebar);
        assert!(
            !effects.contains(&Effect::Focus(FocusTarget::Sidebar)),
            "{effects:?}"
        );
        assert!(nav_focused(&mut ui).is_empty());
    }

    /// The kinds the harness draws; the test changes them between two renders.
    #[derive(Clone)]
    struct Shown(Rc<RefCell<KindList>>);

    /// A change of the UI state.
    type StateChange = Box<dyn Fn(&mut UiState)>;

    /// What the test changes in the UI state between two renders.
    #[derive(Clone)]
    struct Change(Rc<RefCell<Option<StateChange>>>);

    /// The dashboard summary the harness draws from (none by default); the test
    /// changes it between two renders.
    #[derive(Clone)]
    struct Summary(Rc<RefCell<Option<Box<OverviewSummary>>>>);

    /// Draws the sidebar alone on the kinds in [`Shown`] and the summary in
    /// [`Summary`], after the change in [`Change`].
    #[component]
    fn Harness() -> Element {
        let app = use_context::<AppContext>();
        let shown = use_context::<Shown>();
        let change = use_context::<Change>();
        let summary = use_context::<Summary>();
        let mut state = use_signal(|| app.initial.clone());
        if let Some(change) = change.0.borrow_mut().take() {
            state.with_mut(|ui| change(ui));
        }
        let handles = use_hook(Handles::new);
        let wash = use_hook(|| Rc::new(RefCell::new(WashTracker::default())));
        let mut data = app.source.initial_data();
        data.overview_summary = summary.0.borrow().clone();
        let host_data = use_signal(|| data.clone());
        let mut frame = app.source.frame();
        frame.kinds = Arc::new(shown.0.borrow().clone());
        render(&View {
            frame,
            ui: state(),
            data,
            host_data,
            app,
            state,
            handles,
            wash,
        })
    }

    fn kind(group: &str, plural: &str, category: KindCategory) -> ResourceKind {
        let id = ResourceId::of(group, plural);
        ResourceKind {
            id,
            kind: Kind::Resource(id),
            name: plural.to_string(),
            group: group.to_string(),
            version: "v1".to_string(),
            plural: plural.to_string(),
            namespaced: true,
            can_list: true,
            can_watch: true,
            category,
            dedicated_page: false,
        }
    }

    /// The kinds of a discovery: one kind in every section, Deployments, the
    /// Applications of Argo CD and the ExternalSecrets of ESO (custom resources).
    fn every_section() -> KindList {
        KindList {
            kinds: vec![
                kind("apps", "deployments", KindCategory::Workloads),
                kind("example.com", "widgets", KindCategory::Workloads),
                kind("", "services", KindCategory::Network),
                kind("", "configmaps", KindCategory::Config),
                kind("", "persistentvolumeclaims", KindCategory::Storage),
                kind("", "nodes", KindCategory::Cluster),
                kind("", "serviceaccounts", KindCategory::Access),
                kind("argoproj.io", "applications", KindCategory::Custom),
                ResourceKind {
                    kind: Kind::ExternalSecret,
                    ..kind(
                        "external-secrets.io",
                        "externalsecrets",
                        KindCategory::Custom,
                    )
                },
            ],
            ..KindList::default()
        }
    }

    /// A sidebar harness on the screen-two fixture, in French.
    fn harness() -> (VirtualDom, Shown, Change) {
        let (dom, shown, change, _) = harness_with_summary();
        (dom, shown, change)
    }

    /// [`harness`], with the summary it draws from.
    fn harness_with_summary() -> (VirtualDom, Shown, Change, Summary) {
        let context = AppContext {
            source: Source::fixture(fixture::screen_two()),
            catalog: Catalog::french_utc(),
            preferences: None,
            initial: UiState::default(),
            downloads: None,
        };
        let shown = Shown(Rc::new(RefCell::new(KindList::default())));
        let change = Change(Rc::new(RefCell::new(None)));
        let summary = Summary(Rc::new(RefCell::new(None)));
        let mut dom = VirtualDom::new(Harness)
            .with_root_context(context)
            .with_root_context(shown.clone())
            .with_root_context(change.clone())
            .with_root_context(summary.clone());
        let _ = dom.rebuild_to_vec();
        (dom, shown, change, summary)
    }

    /// Renders the harness again in place (a diff, as in the webview), and returns the
    /// page.
    fn rerender(dom: &mut VirtualDom) -> String {
        dom.mark_dirty(ScopeId::APP);
        let _ = dom.render_immediate_to_vec();
        dioxus_ssr::render(dom)
    }

    /// The sidebar is diffed in place (not drawn again from scratch) when the kinds of
    /// a discovery arrive: entries and sections that appear, or go away, must never
    /// break the keyed diff of Dioxus (every item keyed, absent ones left out).
    #[test]
    fn sections_that_appear_or_go_away_diff_in_place() {
        let (mut dom, shown, _) = harness();
        let custom_only = KindList {
            kinds: vec![kind(
                "cert-manager.io",
                "certificates",
                KindCategory::Custom,
            )],
            ..KindList::default()
        };
        for kinds in [
            every_section(),
            KindList::default(),
            custom_only,
            every_section(),
        ] {
            *shown.0.borrow_mut() = kinds;
            let _ = rerender(&mut dom);
        }
    }

    /// Fails unless every part shows in `html`, in that order.
    fn order(html: &str, parts: &[&str]) {
        let mut last = 0;
        for part in parts {
            let at = html[last..]
                .find(part)
                .unwrap_or_else(|| panic!("{part} missing or out of order in {html}"));
            last += at;
        }
    }

    /// The tree of Lens: before the discovery "Cluster" (the dashboard, Issues),
    /// "Workloads" (Pods) and "Network" (the port-forwards), then the assistant entry in
    /// the foot; the discovery adds every section and its kinds, open, each label once,
    /// the custom resource groups folded; a section folds and opens again, in place.
    #[test]
    fn the_tree_takes_the_discovery_and_folds_in_place() {
        let (mut dom, shown, change) = harness();
        let before = rerender(&mut dom);
        order(
            &before,
            &[
                ">Cluster<",
                ">Vue d&#39;ensemble<",
                ">Problèmes<",
                ">Workloads<",
                ">Pods<",
                ">Réseau<",
                ">Redirections de port<",
                ">Assistant<",
            ],
        );
        assert!(!before.contains(">Configuration<"), "no kind yet");
        for gone in [">Épinglés<", ">Modules<", ">Ressources<", ">Argo CD<"] {
            assert!(!before.contains(gone), "{gone} in {before}");
        }

        *shown.0.borrow_mut() = every_section();
        let discovered = rerender(&mut dom);
        order(
            &discovered,
            &[
                ">Cluster<",
                ">Vue d&#39;ensemble<",
                ">Problèmes<",
                ">Nodes<",
                ">Workloads<",
                ">Pods<",
                ">Deployments<",
                ">widgets<",
                ">Configuration<",
                ">ConfigMaps<",
                ">Réseau<",
                ">Services<",
                ">Redirections de port<",
                ">Stockage<",
                ">PersistentVolumeClaims<",
                ">Contrôle d&#39;accès<",
                ">ServiceAccounts<",
                ">Ressources personnalisées<",
                ">argoproj.io<",
                ">external-secrets.io<",
                ">Assistant<",
            ],
        );
        assert_eq!(discovered.matches(">Deployments<").count(), 1, "once");
        assert!(
            !discovered.contains(">Applications<") && !discovered.contains(">External Secrets<"),
            "the groups start folded"
        );

        // Workloads folds (the Pods entry, the screen shown, stays), then opens again.
        *change.0.borrow_mut() = Some(Box::new(|ui: &mut UiState| {
            ui.kinds.folded.insert(KindCategory::Workloads);
        }));
        let folded = rerender(&mut dom);
        assert!(!folded.contains(">widgets<") && !folded.contains(">Deployments<"));
        order(&folded, &[">Workloads<", ">Pods<", ">Configuration<"]);
        *change.0.borrow_mut() = Some(Box::new(|ui: &mut UiState| {
            ui.kinds.folded.remove(&KindCategory::Workloads);
        }));
        let open = rerender(&mut dom);
        order(
            &open,
            &[">Workloads<", ">Pods<", ">Deployments<", ">widgets<"],
        );

        // A group opens to its kinds: the ExternalSecrets entry opens the External
        // Secrets view.
        *change.0.borrow_mut() = Some(Box::new(|ui: &mut UiState| {
            ui.kinds
                .open_groups
                .insert("external-secrets.io".to_string());
        }));
        let group = rerender(&mut dom);
        order(&group, &[">external-secrets.io<", ">External Secrets<"]);

        // The kinds go away (another context): the sections diff in place.
        *shown.0.borrow_mut() = KindList::default();
        let gone = rerender(&mut dom);
        assert!(!gone.contains(">Nodes<") && !gone.contains(">Ressources personnalisées<"));
        assert!(gone.contains(">Redirections de port<"));
    }

    /// The Applications and Certificates entries count from the periodic readings of
    /// the host, with their table closed: OutOfSync and ending soon to watch (amber),
    /// Degraded or Missing and not Ready failing (red); no count without a Ready reading
    /// (Pending, Forbidden, Failed), and no entry once the kind is no longer served. A
    /// folded section adds up the counts it hides. Every step is a diff in place.
    #[test]
    fn the_application_and_certificate_counts_follow_the_readings_in_place() {
        use kd_api::overview::{ApplicationCounts, CertificateCounts, Reading};
        fn ready<T>(value: T) -> Reading<T> {
            Reading::Ready {
                value,
                at: fixture::NOW,
                truncated: false,
            }
        }
        let (mut dom, shown, change, summary) = harness_with_summary();
        let mut kinds = every_section();
        kinds.kinds.push(kind(
            "cert-manager.io",
            "certificates",
            KindCategory::Custom,
        ));
        *shown.0.borrow_mut() = kinds.clone();
        *change.0.borrow_mut() = Some(Box::new(|ui: &mut UiState| {
            ui.kinds.open_groups.insert("argoproj.io".to_string());
            ui.kinds.open_groups.insert("cert-manager.io".to_string());
        }));
        let argo = "<span class=\"nl\">Applications</span>";
        let cert = "<span class=\"nl\">Certificates</span>";
        let after = |html: &str, label: &str| -> String {
            let at = html
                .find(label)
                .unwrap_or_else(|| panic!("{label} in {html}"));
            html[at + label.len()..].chars().take(80).collect()
        };
        let no_count = |html: &str, label: &str| {
            assert!(!after(html, label).starts_with("<span class=\"n"), "{html}");
        };
        let html = rerender(&mut dom);
        no_count(&html, argo);
        no_count(&html, cert);

        let base = fixture::overview::fixture(fixture::NOW, kd_api::OverviewRange::Day).0;
        let set = |applications: Reading<ApplicationCounts>,
                   certificates: Reading<CertificateCounts>| {
            let mut next = base.clone();
            next.kinds.applications = applications;
            next.kinds.certificates = certificates;
            *summary.0.borrow_mut() = Some(Box::new(next));
        };
        let apps = |degraded, missing, out_of_sync| ApplicationCounts {
            total: 14,
            degraded,
            missing,
            out_of_sync,
            ..ApplicationCounts::default()
        };
        let certs = |not_ready, expiring| CertificateCounts {
            total: 9,
            not_ready,
            expiring,
            ..CertificateCounts::default()
        };

        set(ready(apps(0, 0, 2)), Reading::Pending);
        let html = rerender(&mut dom);
        assert!(
            html.contains(&format!(
                "{argo}<span class=\"n warn\" title=\"2 à surveiller\">2</span>"
            )),
            "{html}"
        );
        no_count(&html, cert);

        set(ready(apps(1, 1, 3)), Reading::Pending);
        let html = rerender(&mut dom);
        assert!(
            html.contains(&format!(
                "{argo}<span class=\"n bad\" title=\"En échec\u{a0}: 2\">2<"
            )),
            "{html}"
        );

        let (at, code) = (fixture::NOW, kd_api::Code::WatchUnreachable);
        for (applications, certificates) in [
            (Reading::Forbidden { at }, Reading::Forbidden { at }),
            (Reading::Failed { code, at }, Reading::Failed { code, at }),
            (Reading::Pending, Reading::Pending),
        ] {
            set(applications, certificates);
            let html = rerender(&mut dom);
            no_count(&html, argo);
            no_count(&html, cert);
        }

        set(Reading::Pending, ready(certs(0, 2)));
        let html = rerender(&mut dom);
        assert!(
            html.contains(&format!(
                "{cert}<span class=\"n warn\" title=\"2 à surveiller\">2</span>"
            )),
            "{html}"
        );
        no_count(&html, argo);
        set(Reading::Pending, ready(certs(1, 2)));
        let html = rerender(&mut dom);
        assert!(
            html.contains(&format!(
                "{cert}<span class=\"n bad\" title=\"En échec\u{a0}: 1\">1</span>"
            )),
            "{html}"
        );

        // Folded, "Custom resources" adds up the failing counts of the entries it hides
        // (1 Application, 1 Certificate, the failing ExternalSecrets of the fixture).
        set(ready(apps(1, 0, 2)), ready(certs(1, 2)));
        *change.0.borrow_mut() = Some(Box::new(|ui: &mut UiState| {
            ui.kinds.folded.insert(KindCategory::Custom);
        }));
        let html = rerender(&mut dom);
        let custom = "<span class=\"nl\">Ressources personnalisées</span>";
        assert!(
            after(&html, custom).starts_with("<span class=\"n bad\""),
            "{html}"
        );
        *change.0.borrow_mut() = Some(Box::new(|ui: &mut UiState| {
            ui.kinds.folded.remove(&KindCategory::Custom);
        }));

        // The kinds are no longer served while the readings are Ready: both entries go,
        // with their counts (the other entries keep theirs).
        let html = rerender(&mut dom);
        assert!(html.contains(argo) && html.contains(cert));
        let toned = |html: &str| {
            html.matches("class=\"n bad\"").count() + html.matches("class=\"n warn\"").count()
        };
        let served = toned(&html);
        *shown.0.borrow_mut() = KindList {
            kinds: kinds
                .kinds
                .into_iter()
                .filter(|kind| !matches!(kind.group.as_str(), "argoproj.io" | "cert-manager.io"))
                .collect(),
            ..KindList::default()
        };
        let html = rerender(&mut dom);
        assert!(
            !html.contains(">Applications<") && !html.contains(">Certificates<"),
            "{html}"
        );
        assert_eq!(toned(&html), served - 2, "{html}");
    }
}
