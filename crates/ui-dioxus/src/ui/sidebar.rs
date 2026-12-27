//! The sidebar: a sheet of air at the left of the window, full height. The
//! macOS traffic lights in its top 44 px (a window drag area), then
//!
//! - the context switcher: the context name and two chevrons; it opens the context picker,
//!   and stays usable over the dialogs (rule L4).
//!   Before the first pick (no context open) it reads "Aucun contexte", the Overview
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
//! An entry is an icon ([`super::icons::frame`]), a name and a count. The name gives way
//! first, with an ellipsis and the whole of it in a tooltip; the count is never cut.
//!
//! Folded, the sidebar is a rail of the same entries, in the same order (O9): the icon
//! alone, the name in a tooltip, the count as a dot. A title becomes a line, or the icon of
//! its section while that one is folded; "Custom resources" is one icon, which unfolds the
//! sidebar on that section.
//!
//! The keyboard cursor (j/k) walks the section titles, the group captions and the
//! entries shown, and scrolls to them; a click never scrolls the list, the entry stays under
//! the pointer. Enter on a title or a caption folds or opens its
//! section or group (← folds, → opens). In the rail the tooltip follows it: icons alone do
//! not say where one is.
//!
//! An entry shows its failing count in the color of an alarm, or else its watch count in
//! the one to watch, read from what the app already has: the dashboard summary (failing
//! Pods, degraded Deployments, NotReady nodes, pending claims), the ESO KPIs, the
//! periodic readings of Argo CD Applications and cert-manager Certificates, else the
//! rows of their table while it is open; the port-forwards their number running. A
//! folded section or group shows the counts of the entries it hides, added up. No
//! count otherwise. While the Overview shows a past moment, a count follows its history, and
//! goes away when it has none (O5).

use dioxus::prelude::*;
use kd_api::overview::OverviewBucket;
use kd_api::resources::{KindCategory, ResourceId, argo, cert_manager};
use kd_api::rows::EsoSyncState;
use kd_catalog::issues::keys as is_keys;
use kd_catalog::keys;
use kd_catalog::overview::keys as ov_keys;
use kd_catalog::room::keys as room_keys;

use super::icons::frame::FrameIcon;
use super::kinds::Entry;
use super::{View, icons, picker};
use crate::keys::{Effect, FocusTarget, close_picker, focus_region, open_picker};
use crate::picker::default_highlight;
use crate::shortcuts::Stroke;
use crate::state::{Region, Screen, SidebarStop};
use crate::text::display_safe;

/// The sidebar.
pub fn render(view: &View) -> Element {
    let inert = super::behind_inert(view);
    // Behind a dialog, the focus of the window is on a button of the dialog.
    let has_focus = view.ui.focus == Region::Sidebar && inert.is_none();
    let class = if has_focus {
        "side on-air has-focus"
    } else {
        "side on-air"
    };
    let focus_view = view.clone();
    let mut handle = view.handles.sidebar;
    let items = entries(view);
    // Before the first pick the picker is the main panel and its field keeps the focus:
    // a press on the list (its dimmed entries take no pointer event) does not take it.
    let keeps_field = view.ui.picker.open && view.ui.picker.pinned;
    rsx! {
        aside { class: class,
            // The traffic lights of macOS sit here; a press drags the window.
            if cfg!(target_os = "macos") {
                div {
                    class: "side-top",
                    onmousedown: move |_| dioxus::desktop::window().drag(),
                }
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

/// Whether the sidebar is a rail of icons now.
fn rail(view: &View) -> bool {
    crate::frame::folded(&view.ui)
}

/// The context switcher: the context name (the warning icon after it for a look-alike),
/// what it is, and two chevrons; in the rail, its first letter. A click opens the context
/// picker on the current context, or closes it. Before the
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
    let mut title = format!("{} · {host}", picker::name_text(&current.name, twin));
    let parts = picker::name_element(&current.name, twin);
    let marker = twin.then(|| {
        let word = catalog.text(keys::CONTEXT_LOOK_ALIKE);
        let tip = catalog.text(keys::CONTEXT_LOOK_ALIKE_TIP);
        if rail(view) {
            // One letter has no room for a mark: the tooltip of the whole says it.
            title.push('\n');
            title.push_str(&tip);
        }
        rsx! {
            span { class: "twin", role: "img", "aria-label": "{word}", title: "{tip}",
                {icons::alert_triangle(13)}
            }
        }
    });
    let class = if open { "ctx open" } else { "ctx" };
    let expanded = if open { "true" } else { "false" };
    let what = catalog.category_label(KindCategory::Cluster);
    let click_view = view.clone();
    rsx! {
        button {
            class: class,
            r#type: "button",
            title: "{title}",
            "aria-haspopup": "listbox",
            "aria-expanded": expanded,
            onclick: move |_| toggle_picker(&click_view),
            if rail(view) {
                span { class: "mark", "aria-hidden": "true", "{mark}" }
            }
            span { class: "who",
                span { class: "line",
                    span { class: "name", {parts} }
                    {marker}
                }
                span { class: "what", "{what}" }
            }
            span { class: "chev", {FrameIcon::Switch.draw(14)} }
        }
    }
}

/// The switcher before the first pick: "Aucun contexte" ("?" in the rail), in tertiary
/// text. A click gives the focus to the field of the picker.
fn no_context_switcher(view: &View) -> Element {
    let label = view.catalog().text(keys::SIDEBAR_NO_CONTEXT);
    let click_view = view.clone();
    rsx! {
        button {
            class: "ctx none",
            r#type: "button",
            title: "{label}",
            onclick: move |_| toggle_picker(&click_view),
            if rail(view) {
                span { class: "mark", "aria-hidden": "true", "?" }
            }
            span { class: "who",
                span { class: "name", "{label}" }
            }
        }
    }
}

/// "Search or run…" with its ⌘K keycap: opens the command palette, as ⌘K does (`/`
/// keeps focusing the filter of the list shown).
fn search_row(view: &View, inert: Option<&'static str>) -> Element {
    let label = view.catalog().text(keys::SIDEBAR_SEARCH);
    let keycap = view.cap(Stroke::Command("K"));
    let title = rail(view).then(|| format!("{label} ({keycap})"));
    let search_view = view.clone();
    rsx! {
        button {
            class: "search",
            r#type: "button",
            "inert": inert,
            title: title,
            onclick: move |_| open_palette(&search_view),
            {FrameIcon::Search.draw(14)}
            span { class: "ph", "{label}" }
            span { class: "kbd", "{keycap}" }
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
        if ui.picker.pinned && ui.picker.open {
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
    /// Its class: `bad` (an alarm), `warn` (to watch), or none (tertiary).
    pub(crate) tone: &'static str,
    /// What it counts, in its tooltip.
    pub(crate) title: Option<String>,
    /// What the rail and the palette say of it when the words of its colour ("failing", "to
    /// watch") are not what it counts.
    pub(crate) words: Option<String>,
    /// It counts port-forwards and some reconnect: the sync sign stands before it.
    pub(crate) reconnecting: bool,
}

/// The count of an entry: the failing objects in the color of an alarm, else the objects to
/// watch in theirs; `None` when both are 0 or unknown.
fn status_count(view: &View, failing: u64, watch: u64) -> Option<Count> {
    let catalog = view.catalog();
    if failing > 0 {
        let title = catalog.text_with(keys::SIDEBAR_FAILING, &[("count", &catalog.count(failing))]);
        return Some(Count {
            value: failing,
            tone: "bad",
            title: Some(title),
            words: None,
            reconnecting: false,
        });
    }
    (watch > 0).then(|| Count {
        value: watch,
        tone: "warn",
        title: Some(catalog.text_count(ov_keys::HEALTH_WATCH, watch, &[])),
        words: None,
        reconnecting: false,
    })
}

/// The period of the history the Overview shows, `None` when it shows now.
pub(super) fn past_bucket(view: &View) -> Option<&OverviewBucket> {
    let at = crate::frame::moment(&view.ui)?;
    let series = view.data.overview_series.as_deref()?;
    series
        .buckets
        .iter()
        .rfind(|bucket| bucket.start <= at)
        .filter(|bucket| at - bucket.start < series.bucket_ms)
}

/// The count of the entry of `screen` at the past moment the Overview shows: one that has no
/// history goes away, rather than say a number of now beside numbers of then (O5).
fn past_count(view: &View, screen: Screen) -> Option<Count> {
    let bucket = past_bucket(view)?;
    match screen {
        Screen::Pods => status_count(view, u64::from(bucket.pods.as_ref()?.failing()), 0),
        Screen::ExternalSecrets => {
            status_count(view, u64::from(bucket.external_secrets_failing?), 0)
        }
        Screen::Kind(id) if id == crate::overview::kinds::nodes() => {
            let away = bucket.nodes_total?.saturating_sub(bucket.nodes_ready?);
            status_count(view, 0, u64::from(away))
        }
        Screen::Kind(id) if id == crate::overview::kinds::persistent_volume_claims() => {
            status_count(view, 0, u64::from(bucket.pvc_pending?))
        }
        _ => None,
    }
}

/// The count of the entry of `screen`.
pub(crate) fn screen_count(view: &View, screen: Screen) -> Option<Count> {
    if crate::frame::moment(&view.ui).is_some() {
        return past_count(view, screen);
    }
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
            (open > 0).then(|| {
                let words = view.catalog().text_count(is_keys::OPEN_COUNT, open, &[]);
                Count {
                    value: open,
                    tone,
                    title: Some(words.clone()),
                    words: Some(words),
                    reconnecting: false,
                }
            })
        }
        Screen::PortForwards => {
            let forwards = &view.frame.status.forwards;
            let number = |count: usize| u64::try_from(count).unwrap_or(u64::MAX);
            let running = number(crate::port_forward::running(forwards));
            let lost = number(crate::port_forward::reconnecting(forwards));
            let catalog = view.catalog();
            let words = (lost > 0).then(|| {
                let count = catalog.count(lost);
                catalog.text_count(keys::PORT_FORWARD_RECONNECTING, lost, &[("count", &count)])
            });
            (running > 0).then(|| Count {
                value: running,
                tone: if lost > 0 { "warn" } else { "" },
                title: words.clone(),
                words,
                reconnecting: lost > 0,
            })
        }
        Screen::Kind(id) => kind_count(view, id),
        Screen::Overview
        | Screen::Changes
        | Screen::Access
        | Screen::Sizing
        | Screen::Scans
        | Screen::Compliance
        | Screen::Talk
        | Screen::Upgrade
        | Screen::Compare
        | Screen::Clusters => None,
    }
}

/// The count of the entry of a kind: the Deployments with no replica available, else those
/// that lack some (to watch), as their list tones them, the NotReady nodes and the pending
/// claims (to watch), from the dashboard summary; the Applications and Certificates from their
/// periodic readings, else from the rows of their table while it is open.
fn kind_count(view: &View, id: ResourceId) -> Option<Count> {
    let summary = view.data.overview_summary.as_deref();
    let kinds = summary.map(|summary| &summary.kinds);
    if id == crate::overview::kinds::deployments() {
        let deployments = kinds?.deployments.value()?;
        return status_count(
            view,
            u64::from(deployments.none_available),
            u64::from(deployments.degraded),
        );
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
/// up (failing first, else to watch). The Issues entry counts issues and Port-forwards the
/// forwards, not objects: they are left out.
fn hidden_count<'a>(view: &View, screens: impl Iterator<Item = &'a Screen>) -> Option<Count> {
    let (mut failing, mut watch) = (0u64, 0u64);
    let objects = |screen: &&Screen| !matches!(screen, Screen::Issues | Screen::PortForwards);
    for screen in screens.filter(objects) {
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

/// The count of an entry: its number at the right end, or a dot in the rail (the number is
/// in the name there, [`told`]).
fn count_element(view: &View, count: Option<Count>) -> Element {
    let Some(count) = count else {
        return rsx! {};
    };
    let base = if rail(view) { "rail-dot" } else { "n" };
    let class = if count.tone.is_empty() {
        base.to_string()
    } else {
        format!("{base} {}", count.tone)
    };
    if rail(view) {
        return rsx! {
            i { class: "{class}" }
        };
    }
    let value = view.catalog().count(count.value);
    rsx! {
        span { class: "{class}", title: count.title,
            if count.reconnecting {
                {super::icons::sync(11)}
            }
            "{value}"
        }
    }
}

/// The name of an entry as it is drawn: alone in the open sidebar, with its count in the
/// rail ("Pods: 280 failing"), where the dot does not say it.
fn told(view: &View, name: &str, count: Option<&Count>) -> String {
    let Some(count) = count.filter(|_| rail(view)) else {
        return name.to_string();
    };
    let catalog = view.catalog();
    if let Some(words) = &count.words {
        return catalog.text_with(room_keys::RAIL_COUNT, &[("name", name), ("count", words)]);
    }
    let key = match count.tone {
        "bad" => room_keys::RAIL_FAILING,
        "warn" => room_keys::RAIL_WATCH,
        _ => room_keys::RAIL_COUNT,
    };
    catalog.text_with(
        key,
        &[("name", name), ("count", &catalog.count(count.value))],
    )
}

/// The ring of the keyboard cursor, in the stop it is on. It is a new element each time the
/// cursor gets there, so it is where the list scrolls to ([`super::reveal_in_sidebar`]).
fn cursor_ring(view: &View, here: bool) -> Element {
    if !here {
        return rsx! {};
    }
    let handles = view.handles;
    let walking = view.ui.focus == Region::Sidebar;
    rsx! {
        span {
            class: "nav-ring",
            onmounted: move |event| super::reveal_in_sidebar(handles, event.data(), walking),
        }
    }
}

/// The CSS class of an entry: active when its screen is shown, the keyboard cursor
/// when the sidebar has the focus.
fn entry_class(view: &View, screen: Screen, base: &str) -> String {
    let mut class = String::from(base);
    if view.ui.screen.entry() == screen {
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
        (Screen::Changes, _) => catalog.text(kd_catalog::changes::keys::TITLE),
        (Screen::Access, _) => catalog.text(kd_catalog::rights::keys::TITLE),
        (Screen::Sizing, _) => catalog.text(kd_catalog::sizing::keys::TITLE),
        (Screen::Scans, _) => catalog.text(kd_catalog::scans::keys::TITLE),
        (Screen::Compliance, _) => catalog.text(kd_catalog::compliance::keys::TITLE),
        (Screen::Talk, _) => catalog.text(kd_catalog::talk::keys::TITLE),
        (Screen::Upgrade, _) => catalog.text(kd_catalog::upgrade::keys::TITLE),
        (Screen::Compare, _) => catalog.text(kd_catalog::compare::keys::TITLE),
        (Screen::Clusters, _) => catalog.text(kd_catalog::clusters::keys::TITLE),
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
        Screen::Changes => "changes".to_string(),
        Screen::Access => "access-rights".to_string(),
        Screen::Sizing => "sizing".to_string(),
        Screen::Scans => "scan-results".to_string(),
        Screen::Compliance => "compliance".to_string(),
        Screen::Talk => "who-can-talk".to_string(),
        Screen::Upgrade => "upgrade".to_string(),
        Screen::Compare => "compare".to_string(),
        Screen::Clusters => "clusters".to_string(),
        Screen::Pods => "pods".to_string(),
        Screen::ExternalSecrets => "eso".to_string(),
        Screen::PortForwards => "port-forwards".to_string(),
        Screen::Kind(id) => format!("kind-{}", id.0),
    }
}

/// An entry of a section: its icon, its name and its count.
fn entry_element(view: &View, category: KindCategory, entry: &Entry<'_>) -> Element {
    let screen = entry.screen;
    let label = entry_label(view, entry);
    let grouped = entry.kind.is_some_and(super::kinds::in_group);
    let class = entry_class(
        view,
        screen,
        if grouped {
            "nav kind grouped"
        } else {
            "nav kind"
        },
    );
    let count = screen_count(view, screen);
    let name = told(view, &label, count.as_ref());
    let icon = FrameIcon::of_entry(screen, entry.kind, category);
    let ring = cursor_ring(view, view.ui.sidebar_cursor == screen);
    let click_view = view.clone();
    let key = entry_key(screen);
    rsx! {
        div {
            key: "{key}",
            class: "{class}",
            role: "link",
            "aria-current": (view.ui.screen.entry() == screen).then_some("page"),
            // The rail draws its own tooltip.
            title: (!rail(view)).then_some(label),
            onclick: move |_| open_screen(&click_view, screen),
            {ring}
            {icon.draw(15)}
            span { class: "nl", "{name}" }
            {count_element(view, count)}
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
            FrameIcon::Issues,
        ),
        _ => ("overview", catalog.text(ov_keys::NAV), FrameIcon::Overview),
    };
    rsx! {
        div { key: "{key}", class: "nav idle", "aria-disabled": "true",
            {icon.draw(15)}
            span { class: "nl", "{label}" }
        }
    }
}

/// One section of the tree, keyed by its category. Its title folds or opens it; a
/// folded section still lists the entry of the screen shown, and its title shows the
/// counts of the entries it hides. The entries of "Custom resources" but the CRDs sit
/// under the caption of their API group.
fn section(view: &View, tree_section: &super::kinds::Section<'_>) -> Element {
    let kinds = &view.frame.kinds;
    let category = tree_section.category;
    let key = category.as_str();
    if rail(view) && category == KindCategory::Custom {
        return rsx! {
            div { key: "{key}", class: "nav-section", {custom_icon(view, tree_section)} }
        };
    }
    let folded = view.ui.kinds.folded.contains(&category);
    let shown = |entry: &Entry<'_>| {
        super::kinds::entry_shown(
            kinds,
            &view.ui.kinds,
            category,
            entry,
            view.ui.screen.entry(),
        )
    };
    let hidden = tree_section
        .entries
        .iter()
        .filter(|entry| !shown(entry))
        .map(|entry| &entry.screen);
    let count = if folded {
        hidden_count(view, hidden)
    } else {
        None
    };
    let mut entries: Vec<Element> = Vec::new();
    let mut last_group: Option<&str> = None;
    for entry in &tree_section.entries {
        let grouped = entry.kind.filter(|kind| super::kinds::in_group(kind));
        if let Some(kind) = grouped
            && !folded
            && last_group != Some(kind.group.as_str())
        {
            last_group = Some(kind.group.as_str());
            let open = super::kinds::group_open(
                kinds,
                &view.ui.kinds,
                &kind.group,
                view.ui.screen.entry(),
            );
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
            entries.push(entry_element(view, category, entry));
        }
    }
    let title = section_title(view, category, folded, count);
    // The custom resources are the ones that miss, or are not up to date.
    let unread = category == KindCategory::Custom && !folded && kinds.failure.is_some();
    let note = unread.then(|| view.catalog().text(keys::SIDEBAR_KINDS_UNREAD));
    rsx! {
        div { key: "{key}", class: "nav-section",
            {title}
            {entries.into_iter()}
            if let Some(note) = note {
                p { class: "nav-note", "{note}" }
            }
        }
    }
}

/// The title of a section: a click folds or opens it. In the rail, a line between two
/// sections, or the icon of a folded one: a click on it shows its entries again.
fn section_title(
    view: &View,
    category: KindCategory,
    folded: bool,
    count: Option<Count>,
) -> Element {
    let title = view.catalog().category_label(category);
    // The keyboard cursor rests on the title: Enter opens or folds the section.
    let here = view.ui.sidebar_cursor == SidebarStop::Section(category);
    let ring = cursor_ring(view, here);
    if rail(view) && !folded {
        return rsx! {
            div { class: if here { "rail-line cursor" } else { "rail-line" },
                {ring}
                span { class: "nl", "{title}" }
            }
        };
    }
    let mut class = String::from(match (rail(view), folded) {
        (true, _) => "nav folded",
        (false, true) => "nav-title folded",
        (false, false) => "nav-title",
    });
    if here {
        class.push_str(" cursor");
    }
    let name = told(view, &title, count.as_ref());
    let expanded = if folded { "false" } else { "true" };
    let toggle_view = view.clone();
    rsx! {
        button {
            class: "{class}",
            r#type: "button",
            title: (!rail(view)).then_some(title),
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
            {ring}
            if rail(view) {
                {FrameIcon::of_section(category).draw(15)}
            }
            span { class: "nl", "{name}" }
            {count_element(view, count)}
            if !rail(view) {
                span { class: "arrow",
                    {if folded { FrameIcon::Folded.draw(12) } else { FrameIcon::Open.draw(12) }}
                }
            }
        }
    }
}

/// "Custom resources" in the rail: one icon for its CRDs, its groups and their kinds, with
/// their counts added up. A click unfolds the sidebar on the section. The keyboard walks
/// through them all the same: the icon holds the cursor and its tooltip names the stop.
fn custom_icon(view: &View, tree_section: &super::kinds::Section<'_>) -> Element {
    let category = tree_section.category;
    let screens = || tree_section.entries.iter().map(|entry| &entry.screen);
    let count = hidden_count(view, screens());
    let title = view.catalog().category_label(category);
    let stop = match &view.ui.sidebar_cursor {
        SidebarStop::Section(at) => (*at == category).then(|| title.clone()),
        SidebarStop::Group(group) => Some(display_safe(group).into_owned()),
        SidebarStop::Screen(screen) => tree_section
            .entries
            .iter()
            .find(|entry| entry.screen == *screen)
            .map(|entry| entry_label(view, entry)),
    };
    let mut class = String::from("nav custom");
    if screens().any(|screen| *screen == view.ui.screen.entry()) {
        class.push_str(" active");
    }
    if stop.is_some() {
        class.push_str(" cursor");
    }
    let ring = cursor_ring(view, stop.is_some());
    let name = match stop.filter(|stop| *stop != title) {
        Some(stop) => stop,
        None => told(view, &title, count.as_ref()),
    };
    let click_view = view.clone();
    rsx! {
        button {
            class: "{class}",
            r#type: "button",
            "aria-expanded": "false",
            onclick: move |_| {
                click_view.update(move |ui| crate::frame::unfold_on(ui, category));
            },
            {ring}
            {FrameIcon::of_section(category).draw(15)}
            span { class: "nl", "{name}" }
            {count_element(view, count)}
        }
    }
}

/// The caption of a custom resource group ("external-secrets.io"): a click opens or
/// folds its kinds, and so does Enter (or → and ←) with the keyboard cursor on it.
/// Groups start folded; a folded one shows the icon of the group and the counts of its
/// kinds, an open one a chevron over its kinds.
fn group_entry(view: &View, group: &str, open: bool, count: Option<Count>) -> Element {
    let label = display_safe(group).into_owned();
    let mut class = String::from(if open {
        "nav nav-group"
    } else {
        "nav nav-group folded"
    });
    // The keyboard cursor rests on the caption.
    let here = matches!(&view.ui.sidebar_cursor, SidebarStop::Group(at) if at == group);
    if here {
        class.push_str(" cursor");
    }
    let ring = cursor_ring(view, here);
    let expanded = if open { "true" } else { "false" };
    let icon = if open {
        FrameIcon::Open
    } else {
        FrameIcon::of_group(group)
    };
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
            {ring}
            span { class: "own", {icon.draw(15)} }
            if !open {
                // Under the pointer: what a click does.
                span { class: "turn", {FrameIcon::Folded.draw(15)} }
            }
            span { class: "nl", "{label}" }
            {count}
        }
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
        // The history comes with the summary.
        data.overview_series = data.overview_summary.is_some().then(|| {
            Box::new(fixture::overview::fixture(fixture::NOW, kd_api::OverviewRange::Day).1)
        });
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

    /// The custom resources that are missing are not said to be none.
    #[test]
    fn the_custom_resources_say_that_the_kinds_could_not_be_read() {
        const NOTE: &str = "Le cluster n&#39;a pas dit quels types il sert. Nouvel essai bientôt.";
        let (mut dom, shown, change) = harness();
        let mut kinds = every_section();
        *shown.0.borrow_mut() = kinds.clone();
        assert!(!rerender(&mut dom).contains(NOTE));
        kinds.failure = Some(kd_api::Code::WatchUnreachable);
        *shown.0.borrow_mut() = kinds;
        let page = rerender(&mut dom);
        order(
            &page,
            &[
                ">Ressources personnalisées<",
                ">external-secrets.io<",
                NOTE,
                ">Assistant<",
            ],
        );
        *change.0.borrow_mut() = Some(Box::new(|ui: &mut UiState| {
            ui.kinds.folded.insert(KindCategory::Custom);
        }));
        assert!(!rerender(&mut dom).contains(NOTE));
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

    /// A summary with failing Pods, for the counts.
    fn with_counts(summary: &Summary) -> OverviewSummary {
        let base = fixture::overview::fixture(fixture::NOW, kd_api::OverviewRange::Day).0;
        *summary.0.borrow_mut() = Some(Box::new(base.clone()));
        base
    }

    /// A long name is cut by the style sheet, never its count: the whole of it is in the
    /// tooltip of the entry.
    #[test]
    fn a_long_name_is_whole_in_its_tooltip() {
        let long = "priorityandfairnessconfigurationsofthewholecluster";
        let (mut dom, shown, _) = harness();
        *shown.0.borrow_mut() = KindList {
            kinds: vec![kind("example.com", long, KindCategory::Cluster)],
            ..KindList::default()
        };
        let html = rerender(&mut dom);
        assert!(
            html.contains(&format!(
                "class=\"nav kind\" role=\"link\" title=\"{long}\"><svg"
            )),
            "{html}"
        );
        assert!(html.contains(&format!("<span class=\"nl\">{long}</span>")));
    }

    /// The rail draws icons only: the name of every entry is still in the page (its
    /// tooltip, and what a screen reader says) with the number of its dot, no entry has a
    /// second tooltip, and the custom resources are one icon with their counts added up.
    #[test]
    fn the_rail_names_every_entry_and_says_its_count() {
        let (mut dom, shown, change, summary) = harness_with_summary();
        *shown.0.borrow_mut() = every_section();
        let failing = with_counts(&summary).pods.counts.failing();
        *change.0.borrow_mut() = Some(Box::new(|ui: &mut UiState| {
            ui.fold = crate::frame::SidebarFold::Folded;
        }));
        let html = rerender(&mut dom);
        assert!(
            html.contains(&format!(
                "<span class=\"nl\">Pods\u{a0}: {failing} en échec</span><i class=\"rail-dot bad\"></i>"
            )),
            "{html}"
        );
        order(
            &html,
            &[">Vue d&#39;ensemble<", ">Problèmes<", ">Services<"],
        );
        assert!(!html.contains("class=\"n bad\"") && !html.contains("class=\"n warn\""));
        assert!(!html.contains("class=\"nav-title"), "a line, not a title");
        assert!(html.contains("class=\"rail-line\""));
        assert!(!html.contains("class=\"nav kind\" title="), "{html}");
        assert_eq!(html.matches("class=\"nav custom\"").count(), 1);
        assert!(html.contains("<span class=\"nl\">Ressources personnalisées\u{a0}: "));
        assert!(!html.contains(">argoproj.io<"), "{html}");

        // The keyboard still walks through the groups: the icon names the one it is on.
        *change.0.borrow_mut() = Some(Box::new(|ui: &mut UiState| {
            ui.sidebar_cursor = SidebarStop::Group("argoproj.io".to_string());
        }));
        let html = rerender(&mut dom);
        assert!(html.contains("class=\"nav custom cursor\""), "{html}");
        assert!(html.contains("<span class=\"nl\">argoproj.io</span>"));
    }

    /// As in its list and in the Issues: a Deployment with no replica available fails, one that
    /// lacks some is to watch.
    #[test]
    fn a_deployment_with_no_replica_available_counts_as_failing() {
        let (mut dom, shown, _, summary) = harness_with_summary();
        *shown.0.borrow_mut() = every_section();
        let base = with_counts(&summary);
        let entry = "<span class=\"nl\">Deployments</span>";
        for (degraded, none_available, count) in [
            (3, 2, "<span class=\"n bad\" title=\"En échec\u{a0}: 2\">2<"),
            (3, 0, "<span class=\"n warn\" title=\"3 à surveiller\">3<"),
        ] {
            let mut next = base.clone();
            next.kinds.deployments = kd_api::overview::Reading::Ready {
                value: kd_api::overview::DeploymentCounts {
                    total: 14,
                    degraded,
                    none_available,
                    ..Default::default()
                },
                at: fixture::NOW,
                truncated: false,
            };
            *summary.0.borrow_mut() = Some(Box::new(next));
            let html = rerender(&mut dom);
            assert!(html.contains(&format!("{entry}{count}")), "{html}");
        }
    }

    /// While the Overview shows a past moment the counts are those of that moment, and one
    /// that has no history goes away; back to now they come back.
    #[test]
    fn the_counts_follow_the_past_moment_of_the_overview() {
        let (mut dom, shown, change, summary) = harness_with_summary();
        *shown.0.borrow_mut() = every_section();
        let now = with_counts(&summary).pods.counts.failing();
        let at = fixture::NOW - 7_200_000;
        let series = fixture::overview::fixture(fixture::NOW, kd_api::OverviewRange::Day).1;
        let then = series
            .buckets
            .iter()
            .rfind(|bucket| bucket.start <= at)
            .and_then(|bucket| bucket.pods.as_ref())
            .expect("the history reaches back")
            .failing();
        assert_ne!(now, then, "two numbers to tell apart");
        let pods = |count: u32| {
            format!(
                "<span class=\"nl\">Pods</span><span class=\"n bad\" title=\"En échec\u{a0}: {count}\">"
            )
        };
        let deployments = "<span class=\"nl\">Deployments</span><span class=\"n warn\"";
        *change.0.borrow_mut() = Some(Box::new(move |ui: &mut UiState| {
            ui.screen = Screen::Overview;
            ui.marks.pin.moment = Some(at);
        }));
        let html = rerender(&mut dom);
        assert!(html.contains(&pods(then)), "{html}");
        assert!(!html.contains(deployments), "no history: {html}");
        *change.0.borrow_mut() = Some(Box::new(|ui: &mut UiState| {
            let _ = crate::frame::back_to_live(ui);
        }));
        let html = rerender(&mut dom);
        assert!(html.contains(&pods(now)), "{html}");
        assert!(html.contains(deployments), "{html}");
    }
}
