//! The sidebar (Triage, `docs/design/triage/`): full height on the window background,
//! the macOS traffic lights in its top 44 px (a window drag area), then
//!
//! - the context switcher: a mark, the context name, its environment tag and two
//!   chevrons; it opens the context picker, and stays usable over the dialogs (rule L4).
//!   Before the first pick (no context open) it reads "? Aucun contexte", the Issues and
//!   Overview entries are dimmed and inert, and no other entry shows;
//! - "Search or run…" (⌘K): it opens the command palette ([`super::palette`]);
//! - the entries: Issues, Overview, the assistant panel (⌘J); "Pinned" with Pods and
//!   Deployments; "Add-ons" with External Secrets, and Argo CD and cert-manager when
//!   the cluster serves them;
//!   "Resources" with one section per kind category, folded until opened; "Custom
//!   resources", folded, with the number of its kinds;
//! - "Redirections de port" ([`super::port_forward::section`]), while the host runs or
//!   holds a port-forward: one row each, newest first;
//! - the foot ([`super::foot`]): the connection, the language button, the "⋯" menu.
//!
//! The keyboard cursor (j/k) walks the entries, the section titles and then the rows of
//! the port-forwards; Enter on a title opens or folds its section (→ opens, ← folds),
//! Enter on a row opens its popover.
//!
//! An entry shows its failing count in critical text, or else its watch count in
//! warning text, read from what the app already has: the dashboard summary (failing
//! Pods, degraded Deployments, NotReady nodes, pending claims), the ESO KPIs, the
//! periodic readings of Argo CD Applications and cert-manager Certificates, else the
//! rows of their view while it is open. No count otherwise.

use dioxus::prelude::*;
use kd_api::resources::{KindCategory, ResourceKind};
use kd_api::rows::EsoSyncState;
use kd_catalog::keys;
use kd_catalog::overview::keys as ov_keys;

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
            {super::port_forward::section(view)}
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
/// warning icon after it for a look-alike), its environment tag and two chevrons. A
/// click opens the context picker on the current context, or closes it. Before the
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
    let tag = picker::env_tag(catalog, current.env);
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
            {tag}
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
    let catalog = view.catalog();
    if view.frame.no_context() {
        // Before the first pick: the two first entries, dimmed and inert.
        return vec![
            idle_entry(view, Screen::Issues),
            idle_entry(view, Screen::Overview),
        ];
    }
    let kinds = &view.frame.kinds;
    let mut items = vec![
        screen_entry(view, Screen::Issues),
        screen_entry(view, Screen::Overview),
        assistant_entry(view),
    ];
    items.push(caption("pinned", catalog.text(keys::SIDEBAR_PINNED)));
    items.push(screen_entry(view, Screen::Pods));
    for kind in super::kinds::served_pinned_kinds(kinds) {
        items.push(kind_entry(view, kind, false));
    }
    items.push(caption("addons", catalog.text(keys::SIDEBAR_ADDONS)));
    items.push(screen_entry(view, Screen::ExternalSecrets));
    if crate::argo::served(kinds) {
        items.push(screen_entry(view, Screen::Argo));
    }
    if crate::cert_manager::served(kinds) {
        items.push(screen_entry(view, Screen::CertManager));
    }
    let sections: Vec<Element> = KindCategory::ALL
        .into_iter()
        .filter(|category| *category != KindCategory::Custom)
        .filter_map(|category| section(view, category))
        .collect();
    if !sections.is_empty() {
        items.push(caption("resources", catalog.text(keys::SIDEBAR_RESOURCES)));
        items.extend(sections);
    }
    if let Some(custom) = section(view, KindCategory::Custom) {
        items.push(custom);
    }
    items
}

/// The entry of the assistant panel (⌘J): a click opens it, or closes it. It looks
/// selected while the panel is open. The keyboard reaches it with ⌘J (not a stop of
/// the cursor).
fn assistant_entry(view: &View) -> Element {
    let label = view.catalog().text(keys::ASSISTANT_TITLE);
    let class = if view.ui.assistant.open {
        "nav assistant active"
    } else {
        "nav assistant"
    };
    let click_view = view.clone();
    let key = "assistant";
    rsx! {
        div {
            key: "{key}",
            class: class,
            onclick: move |_| click_view.update(crate::assistant::toggle),
            {icons::chat(15)}
            span { class: "nl", "{label}" }
            span { class: "kbd", "⌘J" }
        }
    }
}

/// The caption of a group of entries ("Pinned", "Add-ons", "Resources").
fn caption(key: &str, text: String) -> Element {
    rsx! {
        div { key: "grp-{key}", class: "grp", "{text}" }
    }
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

/// The count of a fixed screen.
pub(crate) fn screen_count(view: &View, screen: Screen) -> Option<Count> {
    let summary = view.data.overview_summary.as_deref();
    match screen {
        Screen::Pods => {
            let failing = summary.map_or(0, |summary| summary.pods.counts.failing());
            status_count(view, u64::from(failing), 0)
        }
        Screen::ExternalSecrets => status_count(view, u64::from(failing_external_secrets(view)), 0),
        Screen::Argo => {
            // The periodic reading first, even while the view is open (one source, the
            // numbers of the Issues screen); the rows of the view before a reading.
            if let Some(apps) = summary.and_then(|summary| summary.kinds.applications.value()) {
                return status_count(
                    view,
                    u64::from(apps.degraded) + u64::from(apps.missing),
                    u64::from(apps.out_of_sync),
                );
            }
            let kind_view = &view.frame.kind_view;
            if kind_view.kind != Screen::Argo.kind() {
                return None;
            }
            let stats = crate::argo::stats(kind_view);
            status_count(
                view,
                u64::from(stats.degraded),
                u64::from(stats.out_of_sync),
            )
        }
        Screen::CertManager => {
            if let Some(certs) = summary.and_then(|summary| summary.kinds.certificates.value()) {
                return status_count(view, u64::from(certs.not_ready), u64::from(certs.expiring));
            }
            let kind_view = &view.frame.kind_view;
            if kind_view.kind != Screen::CertManager.kind() {
                return None;
            }
            let stats = crate::cert_manager::stats(kind_view, view.frame.now);
            status_count(view, u64::from(stats.not_ready), u64::from(stats.soon))
        }
        Screen::Issues => {
            // The list arrives only while its subscription runs (the screen is shown):
            // no count elsewhere.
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
        Screen::Overview | Screen::Kind(_) => None,
    }
}

/// The count of a kind entry: the degraded Deployments of the dashboard summary (some
/// replica unavailable), to watch in warning text, as the Deployments list tones them
/// ("Unavailable", a warning).
pub(crate) fn kind_count(view: &View, kind: &ResourceKind) -> Option<Count> {
    if kind.id != crate::overview::kinds::deployments() {
        return None;
    }
    let summary = view.data.overview_summary.as_deref()?;
    let deployments = summary.kinds.deployments.value()?;
    status_count(view, 0, u64::from(deployments.degraded))
}

/// The count of a section title: NotReady nodes for Cluster and pending claims for
/// Storage (both to watch), the number of kinds for the custom resources.
fn section_count(view: &View, category: KindCategory, kinds: usize) -> Option<Count> {
    let summary = view.data.overview_summary.as_deref();
    match category {
        KindCategory::Cluster => {
            let nodes = summary.and_then(|summary| summary.kinds.nodes.value())?;
            status_count(view, 0, u64::from(nodes.not_ready))
        }
        KindCategory::Storage => {
            let claims =
                summary.and_then(|summary| summary.kinds.persistent_volume_claims.value())?;
            status_count(view, 0, u64::from(claims.pending))
        }
        KindCategory::Custom => (kinds > 0).then(|| Count {
            value: u64::try_from(kinds).unwrap_or(u64::MAX),
            tone: "",
            title: None,
        }),
        KindCategory::Workloads
        | KindCategory::Network
        | KindCategory::Config
        | KindCategory::Access => None,
    }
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

/// The entry of a fixed screen: the dashboard, Pods, External Secrets, Argo CD,
/// cert-manager.
fn screen_entry(view: &View, screen: Screen) -> Element {
    let catalog = view.catalog();
    let (key, label, icon) = match screen {
        Screen::Issues => (
            "issues",
            catalog.text(kd_catalog::issues::keys::TITLE),
            icons::inbox(15),
        ),
        Screen::Overview => ("overview", catalog.text(ov_keys::NAV), icons::overview(15)),
        Screen::Pods | Screen::Kind(_) => {
            ("pods", catalog.text(keys::NAV_PODS), icons::workloads(15))
        }
        Screen::ExternalSecrets => (
            "eso",
            catalog.text(keys::NAV_EXTERNAL_SECRETS),
            icons::key(15),
        ),
        Screen::Argo => (
            "argo",
            catalog.text(kd_catalog::kinds::argo::keys::TITLE),
            icons::argo(15),
        ),
        Screen::CertManager => (
            "cert-manager",
            catalog.text(kd_catalog::kinds::cert_manager::keys::TITLE),
            icons::certificate(15),
        ),
    };
    let class = entry_class(view, screen, "nav");
    let count = count_element(view, screen_count(view, screen));
    let click_view = view.clone();
    rsx! {
        div {
            key: "{key}",
            class: "{class}",
            onclick: move |_| open_screen(&click_view, screen),
            {icon}
            span { class: "nl", "{label}" }
            {count}
        }
    }
}

/// An entry before the first pick (Issues, Overview): dimmed, inert, no count.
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

/// The entry of a kind of the generic browser: a pinned kind with its icon, or a kind
/// of a section, indented under its title.
fn kind_entry(view: &View, kind: &ResourceKind, in_section: bool) -> Element {
    let catalog = view.catalog();
    let label = catalog.kind_label(kind);
    let screen = Screen::Kind(kind.id);
    let class = entry_class(view, screen, if in_section { "nav kind" } else { "nav" });
    let count = count_element(view, kind_count(view, kind));
    let click_view = view.clone();
    let id = kind.id.0;
    rsx! {
        div {
            key: "kind-{id}",
            class: "{class}",
            onclick: move |_| open_screen(&click_view, screen),
            if !in_section {
                {icons::layers(15)}
            }
            span { class: "nl", "{label}" }
            {count}
        }
    }
}

/// One section of "Resources", or "Custom resources", keyed by its category; `None`
/// when it has no kind. Its title folds or opens it; a folded section still lists the
/// kind on screen.
fn section(view: &View, category: KindCategory) -> Option<Element> {
    let catalog = view.catalog();
    let kinds = super::kinds::section_kinds(&view.frame.kinds, category);
    if kinds.is_empty() {
        return None;
    }
    let title = catalog.category_label(category);
    let folded = view.ui.kinds.folded.contains(&category);
    let custom = category == KindCategory::Custom;
    let count = count_element(view, section_count(view, category, kinds.len()));
    let mut entries: Vec<Element> = Vec::new();
    let mut last_group: Option<String> = None;
    for kind in &kinds {
        let shown = super::kinds::kind_shown(
            &view.frame.kinds,
            &view.ui.kinds,
            category,
            kind,
            view.ui.screen,
        );
        if custom && !folded && last_group.as_deref() != Some(kind.group.as_str()) {
            last_group = Some(kind.group.clone());
            entries.push(group_entry(view, &kind.group, shown));
        }
        if shown {
            entries.push(kind_entry(view, kind, true));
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
    Some(rsx! {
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
    })
}

/// The caption of a custom resource group ("external-secrets.io"): a click opens or
/// folds its kinds. Groups start folded.
fn group_entry(view: &View, group: &str, open: bool) -> Element {
    let label = display_safe(group).into_owned();
    let class = if open {
        "nav-group"
    } else {
        "nav-group folded"
    };
    let expanded = if open { "true" } else { "false" };
    let group = group.to_string();
    let toggle_view = view.clone();
    rsx! {
        button {
            key: "group-{label}",
            class: class,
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
        }
    }
}

/// The icon of a section of "Resources".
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
    use kd_api::resources::{KindList, ResourceId};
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

    /// The kinds of a discovery: one kind in every section, Deployments (pinned), and
    /// the Applications of Argo CD (an add-on).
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
                kind(
                    "external-secrets.io",
                    "externalsecrets",
                    KindCategory::Custom,
                ),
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

    /// The groups of the sidebar: "Pinned" and "Add-ons" from the start; a served
    /// add-on (Argo CD) and Deployments appear after the discovery; "Resources" and its
    /// sections, folded, too; a section opens to its kinds and folds again, in place.
    #[test]
    fn the_groups_fold_unfold_and_take_a_served_add_on_in_place() {
        let (mut dom, shown, change) = harness();
        let before = rerender(&mut dom);
        assert!(before.contains(">Épinglés<") && before.contains(">Modules<"));
        assert!(!before.contains(">Ressources<"), "no section yet");
        assert!(!before.contains(">Argo CD<") && !before.contains(">Deployments<"));
        let order = |html: &str, parts: &[&str]| {
            let mut last = 0;
            for part in parts {
                let at = html[last..]
                    .find(part)
                    .unwrap_or_else(|| panic!("{part} missing or out of order in {html}"));
                last += at;
            }
        };
        order(
            &before,
            &[
                ">Vue d&#39;ensemble<",
                ">Épinglés<",
                ">Pods<",
                ">Modules<",
                ">External Secrets<",
            ],
        );

        // The discovery: Deployments pinned under Pods, Argo CD among the add-ons, the
        // sections folded (their kinds hidden), "Custom resources" with its count.
        *shown.0.borrow_mut() = every_section();
        let discovered = rerender(&mut dom);
        order(
            &discovered,
            &[
                ">Épinglés<",
                ">Pods<",
                ">Deployments<",
                ">Modules<",
                ">External Secrets<",
                ">Argo CD<",
                ">Ressources<",
                ">Workloads<",
                ">Ressources personnalisées<",
            ],
        );
        assert!(!discovered.contains(">widgets<"), "Workloads is folded");
        assert!(
            discovered.contains("<span class=\"n\">2</span>"),
            "2 custom kinds"
        );
        assert_eq!(
            discovered.matches(">Deployments<").count(),
            1,
            "pinned once"
        );

        // Workloads opens to its kinds (Deployments stays pinned only), then folds.
        *change.0.borrow_mut() = Some(Box::new(|ui: &mut UiState| {
            ui.kinds.folded.remove(&KindCategory::Workloads);
        }));
        let open = rerender(&mut dom);
        order(&open, &[">Workloads<", ">widgets<", ">Réseau<"]);
        assert!(open.contains("class=\"nav kind\""));
        assert_eq!(open.matches(">Deployments<").count(), 1);
        *change.0.borrow_mut() = Some(Box::new(|ui: &mut UiState| {
            ui.kinds.folded.insert(KindCategory::Workloads);
        }));
        let folded = rerender(&mut dom);
        assert!(!folded.contains(">widgets<"));

        // The custom resources open to their groups, folded.
        *change.0.borrow_mut() = Some(Box::new(|ui: &mut UiState| {
            ui.kinds.folded.remove(&KindCategory::Custom);
        }));
        let custom = rerender(&mut dom);
        assert!(custom.contains(">argoproj.io<") && custom.contains(">external-secrets.io<"));
        assert!(!custom.contains(">externalsecrets<"), "groups start folded");

        // Argo CD goes away (no more served): the add-ons diff in place.
        *shown.0.borrow_mut() = KindList::default();
        let gone = rerender(&mut dom);
        assert!(!gone.contains(">Argo CD<") && !gone.contains(">Ressources<"));
    }

    /// The Argo CD and cert-manager entries count from the periodic readings of the
    /// host, with their view closed: OutOfSync and ending soon to watch (amber), Degraded
    /// or Missing and not Ready failing (red); no count without a Ready reading
    /// (Pending, Forbidden, Failed), and no entry once the kind is no longer served.
    /// Every step is a diff in place.
    #[test]
    fn the_add_on_counts_follow_the_readings_in_place() {
        use kd_api::overview::{ApplicationCounts, CertificateCounts, Reading};
        fn ready<T>(value: T) -> Reading<T> {
            Reading::Ready {
                value,
                at: fixture::NOW,
                truncated: false,
            }
        }
        let (mut dom, shown, _, summary) = harness_with_summary();
        let mut kinds = every_section();
        kinds.kinds.push(kind(
            "cert-manager.io",
            "certificates",
            KindCategory::Custom,
        ));
        *shown.0.borrow_mut() = kinds.clone();
        let argo = "<span class=\"nl\">Argo CD</span>";
        let cert = "<span class=\"nl\">cert-manager</span>";
        let after = |html: &str, label: &str| -> String {
            let at = html
                .find(label)
                .unwrap_or_else(|| panic!("{label} in {html}"));
            html[at + label.len()..].chars().take(80).collect()
        };
        let no_count = |html: &str, label: &str| {
            assert!(!after(html, label).starts_with("<span class=\"n"), "{html}");
        };
        assert_ne!(
            UiState::default().screen,
            Screen::Argo,
            "the view is closed"
        );
        assert_ne!(UiState::default().screen, Screen::CertManager);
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

        // The kinds are no longer served while the readings are Ready: both entries go,
        // with their counts (the other entries keep theirs).
        set(ready(apps(1, 0, 2)), ready(certs(1, 2)));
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
            !html.contains(">Argo CD<") && !html.contains(">cert-manager<"),
            "{html}"
        );
        assert_eq!(toned(&html), served - 2, "{html}");
    }
}
