//! The Issues screen (Triage, frame A1): the rules and the words are
//! in [`crate::issues`].
//!
//! - The main bar: "Issues", the tabs Open n, Watching n, Resolved today n ([`tabs`]).
//! - The list: the group headers "Critical n" and "Needs attention n" (34 px, foldable),
//!   rows of 44 px (severity icon, title sentence, mono `ns/name`, "N affected", area,
//!   age); the highlighted row has the ground and the ring of a current row. Below:
//!   "Everything else is healthy" with four stats and their sparklines, then the recent
//!   Warning Events. Empty states: one sentence with an icon, skeleton rows before the
//!   first data, a quiet line per refused source.
//! - The pane (452 px, docked from 1 280 px, over the list below; hidden while the
//!   detail drawer is open): the eyebrow, the title,
//!   "Root cause" and "Affected", the shared "Why?" ([`super::why::issue_pane`]), "See
//!   the full why `w`" for an Application or a Certificate, "Check the permission", and
//!   the actions row.
//!
//! Every list here is keyed by an element (never an `rsx!{}` item). Drawing sends
//! nothing.

use std::sync::Arc;

use dioxus::html::geometry::PixelsVector2D;
use dioxus::prelude::*;
use kd_api::Freshness;
use kd_api::detail::DetailTab;
use kd_api::issues::{Issue, IssueList, IssueSeverity, ResolvedIssue};
use kd_api::overview::OverviewWarning;
use kd_api::resources::ResourceId;
use kd_catalog::Catalog;
use kd_catalog::issues::keys;
use kd_catalog::keys as ui_keys;
use kd_catalog::overview::keys as ov_keys;
use kd_catalog::why::keys as why_keys;

use super::charts::{self, Tone};
use super::why::FullWhy;
use super::{View, icons};
use crate::issues::{
    IssueGroup, IssueTab, Stat, Unread, group_count, group_issues, group_more, groups,
    resolved_more, shown, tab_issues,
};
use crate::keys::{Effect, FocusTarget, chain_click, focus_region};
use crate::overview::Target;
use crate::state::Region;
use crate::text::{
    Face, display_safe, face_width, middle_truncate, mono_chars_in, mono_text_width,
};

/// The id of the `kubectl auth can-i` command of the pane (the webview copies it).
pub const PERMISSION_ID: &str = "issue-can-i";

/// How many skeleton rows stand for the list before its first data.
const SKELETON_ROWS: usize = 4;

/// The Events kind of the generic browser ("All events").
fn events_kind() -> ResourceId {
    ResourceId::of("", "events")
}

/// The problems of the namespaces picked, once the Pods have answered.
fn read_list(view: &View) -> Option<&IssueList> {
    let list = view.data.shown_issues()?;
    (!list.awaits_pods()).then_some(list)
}

// ---------------------------------------------------------------- main bar

/// The tabs of the main bar: Open, Watching, Resolved today, each with its count once the
/// list is read (keys `1` to `3`). A click sends nothing.
pub fn tabs(view: &View) -> Element {
    let catalog = view.catalog();
    let read = read_list(view);
    let active = view.ui.issues.tab;
    let label = catalog.text(keys::TABS);
    let items: Vec<Element> = IssueTab::ALL
        .into_iter()
        .enumerate()
        .map(|(index, tab)| {
            let name = catalog.text(tab.label_key());
            let digit = (index + 1).to_string();
            let title = catalog.text_with(
                kd_catalog::lists::keys::VIEW_TITLE,
                &[("view", &name), ("key", &digit)],
            );
            let count = read.map(|list| catalog.count(u64::from(tab.count(list))));
            let on = tab == active;
            let click_view = view.clone();
            rsx! {
                button {
                    key: "{index}",
                    class: if on { "vtab on" } else { "vtab" },
                    r#type: "button",
                    role: "tab",
                    title: "{title}",
                    "aria-selected": if on { "true" } else { "false" },
                    onclick: move |_| {
                        let list = click_view.data.shown_issues().cloned();
                        click_view.update(move |ui| {
                            crate::issues::set_tab(ui, tab, list.as_ref());
                            Vec::new()
                        })
                    },
                    span { class: "n", "{name}" }
                    if let Some(count) = count {
                        span { class: "c", "{count}" }
                    }
                }
            }
        })
        .collect();
    rsx! {
        div {
            class: "vtabs",
            role: "tablist",
            "aria-label": "{label}",
            // A press on a tab must not start a window drag.
            onmousedown: move |event| event.stop_propagation(),
            {items.into_iter()}
        }
    }
}

// ---------------------------------------------------------------- the list

/// The Issues screen: the filter row (the namespace token of every list and the search
/// field), the list, the healthy strip, the recent events. The namespaces picked narrow
/// the list and the recent events; the search narrows the list.
pub fn issues_screen(view: &View) -> Element {
    let mut handle = view.handles.table;
    // A screen change asked for the focus before the screen was mounted (not for its
    // search field).
    let focus_on_mount = view.ui.focus == Region::Table
        && !view.ui.table(view.ui.active_table()).filter_focused
        && !view.ui.picker.open;
    // Back from a detail (⌘[, Escape) or another screen: a new element starts at the
    // top; it scrolls back to where the list was, so the highlighted row shows again.
    let mut scroll = view.handles.issues_scroll;
    let restore_top = *scroll.peek();
    let focus_view = view.clone();
    let class = if view.ui.focus == Region::Table {
        "center issues on-slab has-focus"
    } else {
        "center issues on-slab"
    };
    let content = match read_list(view) {
        Some(list) => rsx! {
            {list_rows(view, list)}
            {quiet_lines(view)}
        },
        None => skeleton(view),
    };
    rsx! {
        main {
            class: class,
            tabindex: "-1",
            onmounted: move |event| {
                let element = event.data();
                handle.set(Some(element.clone()));
                spawn(async move {
                    if restore_top > 0.0 {
                        let _ = element
                            .scroll(
                                PixelsVector2D::new(0.0, restore_top),
                                ScrollBehavior::Instant,
                            )
                            .await;
                    }
                    if focus_on_mount {
                        let _ = element.set_focus(true).await;
                    }
                });
            },
            // Not reactive: only the next mount reads it.
            onscroll: move |event| scroll.set(event.scroll_top()),
            onfocus: move |_| {
                focus_view
                    .update(|ui| {
                        if ui.focus != Region::Table {
                            ui.focus = Region::Table;
                            // The "⋯" of the pane closes when the list takes the focus.
                            ui.pane.menu = false;
                        }
                        Vec::new()
                    })
            },
            {super::lists::issues_bar(view)}
            {content}
            {healthy(view)}
            {events(view)}
        }
    }
}

/// The rows before the first data: grey bars where the rows will be.
fn skeleton(view: &View) -> Element {
    let label = view.catalog().text(keys::LOADING);
    rsx! {
        div { class: "ilist skeleton", "aria-busy": "true", "aria-label": "{label}",
            for index in 0..SKELETON_ROWS {
                div { key: "{index}", class: "irow wait",
                    span { class: "sk-dot" }
                    span { class: "sk-bar w{index}" }
                    span { class: "sk-bar meta" }
                }
            }
        }
    }
}

/// The rows of the tab shown: on Open, each group header then its rows; on the other
/// tabs, the rows. An empty tab says so; "and n more" ends a cut list.
fn list_rows(view: &View, list: &IssueList) -> Element {
    let catalog = view.catalog();
    let tab = view.ui.issues.tab;
    let mut items: Vec<Element> = Vec::new();
    match tab {
        IssueTab::Open => {
            for group in groups(list) {
                items.push(group_header(view, list, group));
                if !view.ui.issues.folded.contains(&group) {
                    for issue in group_issues(list, group) {
                        items.push(issue_row(view, issue, None));
                    }
                    let more = group_more(list, group);
                    if more > 0 {
                        let text = catalog.text_count(keys::MORE, u64::from(more), &[]);
                        let key = group.as_str();
                        items.push(rsx! {
                            p { key: "more-{key}", class: "imore", role: "listitem", "{text}" }
                        });
                    }
                }
            }
        }
        IssueTab::Watching => {
            for issue in tab_issues(list, tab) {
                items.push(issue_row(view, issue, None));
            }
        }
        IssueTab::Resolved => {
            for resolved in &list.resolved {
                items.push(issue_row(view, &resolved.issue, Some(resolved)));
            }
        }
    }
    // On Open, each group says its own (above).
    let more = match tab {
        IssueTab::Open => 0,
        IssueTab::Watching => list.more_watching,
        IssueTab::Resolved => resolved_more(list),
    };
    let more = (more > 0).then(|| catalog.text_count(keys::MORE, u64::from(more), &[]));
    // A namespace or a search narrowing a tab the host cut looks among the issues it
    // sent only: the tab says so (computed once per list, [`crate::issues::HostCut`]).
    let cut = view.data.issues_cut.tab(tab);
    let cut_note = cut.map(|sent| catalog.text_count(keys::FILTERED_CUT, u64::from(sent), &[]));
    // A search that leaves nothing says so, not that all is well; nor does a narrowed
    // tab the host cut (its issues beyond the cut are not known).
    let search = view.ui.issues.search.trim();
    let searching = !search.is_empty();
    // Nor does a page whose sources did not all answer.
    let summary = view.data.overview_summary.as_deref();
    let partly = read_in_part(view)
        || crate::issues::unanswered(view.data.issues.as_deref(), summary, &view.frame.kinds);
    // Nor does a tab whose issues are all in the other namespaces.
    let whole = view.data.issues.as_deref();
    let elsewhere = whole
        .is_some_and(|whole| !tab_issues(whole, tab).is_empty())
        .then(|| super::lists::empty_namespace_text(catalog, &view.ui.namespace))
        .flatten();
    let checked = !partly && elsewhere.is_none();
    let empty = items.is_empty().then(|| {
        if searching {
            return Some(catalog.filter_no_result(search));
        }
        if cut.is_some() {
            return None;
        }
        if elsewhere.is_some() {
            return elsewhere;
        }
        Some(catalog.text(match tab {
            IssueTab::Open if partly => keys::NOTHING_OPEN_PARTLY,
            IssueTab::Open => keys::NOTHING_OPEN,
            IssueTab::Watching => keys::NOTHING_WATCHING,
            IssueTab::Resolved => keys::NOTHING_RESOLVED,
        }))
    });
    rsx! {
        div { class: "ilist", role: "list", {items.into_iter()} }
        if let Some(Some(empty)) = empty {
            p { class: "iempty", role: "status",
                if searching {
                    {icons::search(16)}
                } else if checked {
                    {icons::check_circle(16)}
                }
                span { "{empty}" }
            }
        }
        if let Some(more) = more {
            p { class: "imore", "{more}" }
        }
        if let Some(note) = cut_note {
            p { class: "imore", role: "status", "{note}" }
        }
    }
}

/// The header of a group: a click (or Enter, ←, → with the cursor on it) folds or
/// unfolds it. Sends nothing.
fn group_header(view: &View, list: &IssueList, group: IssueGroup) -> Element {
    let catalog = view.catalog();
    let label = catalog.text(match group {
        IssueGroup::Critical => why_keys::CRITICAL,
        IssueGroup::NeedsAttention => why_keys::ATTENTION,
    });
    let count = catalog.count(u64::from(group_count(list, group)));
    let folded = view.ui.issues.folded.contains(&group);
    let cursor = view.ui.issues.header == Some(group);
    let mut class = String::from(if folded { "igh folded" } else { "igh" });
    if cursor {
        class.push_str(" cursor");
    }
    let key = group.as_str();
    let click_view = view.clone();
    let rows = view.handles.issue_rows;
    let dom_key = crate::issues::stop_key(&crate::issues::Stop::Header(group));
    rsx! {
        button {
            key: "g-{key}",
            class: "{class}",
            r#type: "button",
            role: "listitem",
            onmounted: move |event| {
                let mut rows = rows;
                rows.write().insert(dom_key.clone(), event.data());
            },
            "aria-expanded": if folded { "false" } else { "true" },
            onclick: move |_| {
                click_view.update(move |ui| {
                    let folded = ui.issues.folded.contains(&group);
                    crate::issues::set_folded(ui, group, !folded);
                    let mut effects = Vec::new();
                    if ui.focus != Region::Table {
                        effects = focus_region(ui, Region::Table);
                    }
                    effects
                })
            },
            {icons::chevron(13)}
            span { class: "gl", "{label}" }
            span { class: "c", "{count}" }
        }
    }
}

/// The severity of a row: a hexagon, filled when it is critical, hollow when it needs
/// attention; an eye (watched), a check (resolved).
fn severity_icon(severity: IssueSeverity, resolved: bool) -> Element {
    if resolved {
        return rsx! {
            span { class: "sev done", "aria-hidden": "true", {icons::check_circle(15)} }
        };
    }
    match severity {
        IssueSeverity::Critical => rsx! {
            span { class: "sev crit", "aria-hidden": "true" }
        },
        IssueSeverity::NeedsAttention => rsx! {
            span { class: "sev warn", "aria-hidden": "true" }
        },
        IssueSeverity::Watching => rsx! {
            span { class: "sev watch", "aria-hidden": "true", {icons::eye(15)} }
        },
    }
}

/// What a row of an issue needs beside the name of its cause (issues.css): its margins and
/// its padding, the hexagon, "N affected", the times and the "⋮", with their gaps.
const ROW_BESIDE_NAME: f64 = 366.0;

/// One issue row, on two lines: severity, title over `ns/name` and the area, "N affected",
/// how long over since when ("cleared at …" over "lasted …" for a resolved one). A click
/// highlights it (the pane shows it), a double click opens the detail of its cause. A
/// click sends nothing.
fn issue_row(view: &View, issue: &Issue, resolved: Option<&ResolvedIssue>) -> Element {
    let catalog = view.catalog();
    let now = view.frame.now;
    // Cut in their middle: the end of a name tells two objects apart, and the end of the
    // title says what is wrong.
    let room = view.ui.page_width() - ROW_BESIDE_NAME;
    let title = crate::issues::cut_title(catalog, issue, now, room, 14.0);
    let object = crate::issues::qualified(&issue.cause.key);
    // In letters: they all have the same width.
    let object = crate::issues::cut_object(
        &object,
        mono_chars_in(room, 12.0) as f64,
        |text| text.chars().count() as f64,
        |text, room| middle_truncate(text, room as usize).into_owned(),
    );
    let chip = crate::issues::affected_chip(catalog, &issue.affected);
    // The area is there when it fits whole beside the name.
    let area = crate::issues::area(catalog, issue.area);
    let beside = room - mono_text_width(object.chars().count(), 12.0) - 10.0;
    let area = (face_width(&area, 12.5, Face::Strong) <= beside).then_some(area);
    let (age, when) = match resolved {
        Some(resolved) => crate::issues::resolved_times(catalog, resolved, now),
        None => (
            crate::issues::age(issue, now),
            crate::issues::since(catalog, issue, now),
        ),
    };
    let on = view.ui.issues.header.is_none() && view.ui.issues.selected.as_ref() == Some(&issue.id);
    let mut class = String::from("irow");
    if on {
        class.push_str(" on");
    }
    if resolved.is_some() {
        class.push_str(" resolved");
    }
    let id = issue.id.clone();
    let key = issue.id.as_str().to_string();
    let mount_key = key.clone();
    let rows = view.handles.issue_rows;
    let handles = view.handles;
    let reveal = on && view.ui.issues.reveal;
    let state = view.state;
    let click_view = view.clone();
    let double_view = view.clone();
    let double_issue = issue.clone();
    let kinds = Arc::clone(&view.frame.kinds);
    let click_issue = issue.clone();
    // The menu of the row: the actions of its cause (none for an owner the app cannot
    // open).
    let menu = crate::issues::row_menu(issue);
    let more = menu.clone().map(|menu| super::row_menu::button(view, menu));
    let context_view = view.clone();
    rsx! {
        div {
            key: "{key}",
            class: "{class}",
            role: "listitem",
            "aria-current": if on { "true" } else { "false" },
            onmounted: move |event| {
                let mut rows = rows;
                rows.write().insert(mount_key.clone(), event.data());
                if reveal {
                    super::reveal_issue(handles, &mount_key);
                    let mut state = state;
                    state.write().issues.reveal = false;
                }
            },
            oncontextmenu: move |event: MouseEvent| {
                if let Some(menu) = menu.clone() {
                    super::row_menu::open_on_right_click(&context_view, &event, menu);
                }
            },
            onclick: move |_| {
                let id = id.clone();
                let issue = click_issue.clone();
                click_view.update(move |ui| {
                    // A click on another row closes the menu of a row.
                    ui.row_menu = None;
                    crate::issues::select(ui, id);
                    // Under 1 280 px the drawer opens over the row: its click guard.
                    crate::issues::note_row_click(ui, &issue);
                    let mut effects = Vec::new();
                    if ui.focus != Region::Table {
                        effects = focus_region(ui, Region::Table);
                    }
                    effects
                })
            },
            ondoubleclick: move |_| {
                let issue = double_issue.clone();
                let kinds = Arc::clone(&kinds);
                double_view.update(move |ui| crate::issues::open_cause(ui, &issue, &kinds))
            },
            {severity_icon(issue.severity, resolved.is_some())}
            span { class: "what",
                span { class: "title", "{title}" }
                span { class: "from",
                    span { class: "obj", "{object}" }
                    if let Some(area) = area {
                        span { class: "area", "{area}" }
                    }
                }
            }
            span { class: "chip", "{chip}" }
            // A resolved row says when it cleared, then how long it lasted.
            span { class: "meta",
                span { class: "age", "{age}" }
                if let Some(when) = when {
                    span { class: "when", "{when}" }
                }
            }
            {more}
        }
    }
}

/// The quiet lines of the sources the list could not read ("Can't read Argo CD
/// Applications: forbidden").
fn quiet_lines(view: &View) -> Element {
    let catalog = view.catalog();
    let summary = view.data.overview_summary.as_deref();
    let mut unread = crate::issues::unread(view.data.issues.as_deref(), summary);
    // The recent events say it in their own place.
    unread.retain(|unread| unread.source.is_some());
    quiet_sources(catalog, &unread)
}

/// One quiet line per source of `unread`, with a lock when it was refused.
pub(super) fn quiet_sources(catalog: &Catalog, unread: &[Unread]) -> Element {
    if unread.is_empty() {
        return rsx! {};
    }
    let lines = unread.iter().enumerate().map(|(index, unread)| {
        let icon = if unread.refused {
            icons::lock(12)
        } else {
            icons::alert_circle(12)
        };
        let line = crate::issues::not_read(catalog, std::slice::from_ref(unread));
        rsx! {
            p { key: "{index}", {icon} span { "{line}" } }
        }
    });
    rsx! {
        div { class: "iquiet", role: "status", {lines} }
    }
}

// ---------------------------------------------------------------- healthy strip

/// Whether a source of the page was refused, or could not be read.
fn read_in_part(view: &View) -> bool {
    let summary = view.data.overview_summary.as_deref();
    crate::issues::read_in_part(view.data.issues.as_deref(), summary)
}

/// What the strip says over its four figures, which are those of the cluster: "Everything else
/// is healthy" only when every source was read and no open problem is hidden.
fn heading(view: &View) -> &'static str {
    let summary = view.data.overview_summary.as_deref();
    if crate::issues::unanswered(view.data.issues.as_deref(), summary, &view.frame.kinds) {
        return keys::WHOLE_CLUSTER;
    }
    let open = |list: Option<&IssueList>| list.map(|list| list.counts.open());
    if read_in_part(view) {
        keys::HEALTHY_PARTLY
    } else if open(view.data.issues.as_deref()) != open(view.data.shown_issues()) {
        keys::WHOLE_CLUSTER
    } else {
        keys::HEALTHY
    }
}

/// The strip under the list: its heading, ticked when all is well, and the four stats with their
/// sparklines; a click on a stat opens its list.
fn healthy(view: &View) -> Element {
    let catalog = view.catalog();
    let summary = view.data.overview_summary.as_deref();
    let series = view.data.overview_series.as_deref();
    let heading = heading(view);
    let well = heading == keys::HEALTHY;
    let heading = catalog.text(heading);
    let stats: Vec<Element> =
        crate::issues::stats(catalog, summary, series, view.data.issues.as_deref())
            .into_iter()
            .map(|stat| stat_element(view, stat))
            .collect();
    rsx! {
        section { class: "healthy",
            div { class: "hh",
                if well {
                    {icons::check_circle(15)}
                }
                span { "{heading}" }
            }
            div { class: "stats", {stats.into_iter()} }
        }
    }
}

/// One stat: its label, its value ("—" with the reason in its tooltip when a reading
/// cannot give it), its sparkline (critical when worse than 24 h ago). A click opens
/// its list.
fn stat_element(view: &View, stat: Stat) -> Element {
    let catalog = view.catalog();
    let empty = catalog.text(ui_keys::TABLE_CELL_EMPTY);
    let tone = if stat.worse {
        Tone::Critical
    } else {
        Tone::Neutral
    };
    let spark = (stat.spark.len() > 1).then(|| charts::sparkline(&stat.spark, 150.0, 22.0, tone));
    let kind = stat.kind;
    let key = format!("{kind:?}");
    let click_view = view.clone();
    let target = kind.target();
    let available = target_available(view, &target);
    let class = if available { "stat pick" } else { "stat" };
    let value = match &stat.value {
        Some(value) => rsx! { "{value}" },
        None => rsx! {
            span { class: "none", "{empty}" }
        },
    };
    rsx! {
        button {
            key: "{key}",
            class: class,
            r#type: "button",
            disabled: !available,
            onclick: move |_| {
                let target = kind.target();
                click_view.update(move |ui| crate::overview::open(ui, target))
            },
            span { class: "l", "{stat.label}" }
            span { class: "v",
                {value}
                if let Some(of) = &stat.of {
                    small { "{of}" }
                }
            }
            if let Some(spark) = spark {
                {spark}
            } else {
                span { class: "sp-empty" }
            }
            if let Some(reason) = &stat.reason {
                span { class: "tip stat-tip", role: "tooltip", "{reason}" }
            }
        }
    }
}

/// Whether the list a stat opens is there (Nodes need their kind served).
fn target_available(view: &View, target: &Target) -> bool {
    match target {
        Target::Kind { kind, .. } => view
            .frame
            .kinds
            .get(*kind)
            .is_some_and(|kind| kind.can_list),
        _ => true,
    }
}

// ---------------------------------------------------------------- recent events

/// "Recent events": the latest Warning Events (at most six); a click opens the object
/// of an event (its Events tab, as the dashboard does); "All events" opens the Events
/// list. When they are refused, or could not be read, it says so, never that there is none; nor
/// is there none before they were read.
fn events(view: &View) -> Element {
    let catalog = view.catalog();
    let title = catalog.text(ov_keys::EVENTS_TITLE);
    let all = catalog.text(keys::ALL_EVENTS);
    let warnings = view
        .data
        .overview_summary
        .as_deref()
        .map(|summary| &summary.warnings);
    let latest: &[OverviewWarning] = warnings.map_or(&[], |warnings| &warnings.latest);
    let freshness = warnings.map_or(&Freshness::Untracked, |warnings| &warnings.freshness);
    // The events of the namespaces picked for every list (a Node event has none).
    let namespace = &view.ui.namespace;
    let rows: Vec<Element> = latest
        .iter()
        .filter(|warning| namespace.allows(warning.namespace.as_deref()))
        .take(crate::issues::EVENTS_SHOWN)
        .enumerate()
        .map(|(index, warning)| event_row(view, index, warning))
        .collect();
    let failed = warnings.is_some_and(|warnings| warnings.failed);
    let empty = rows.is_empty().then(|| match freshness {
        Freshness::Forbidden { .. } => crate::issues::events_unread(catalog, true),
        _ if failed => crate::issues::events_unread(catalog, false),
        Freshness::Untracked => catalog.text(ov_keys::READING_PENDING),
        _ => catalog.text(ov_keys::EVENTS_EMPTY),
    });
    let events_served = view
        .frame
        .kinds
        .get(events_kind())
        .is_some_and(|kind| kind.can_list);
    let all_view = view.clone();
    rsx! {
        section { class: "ievs",
            div { class: "why-sec",
                span { "{title}" }
                i { class: "ln" }
                if events_served {
                    button {
                        class: "lnk",
                        r#type: "button",
                        onclick: move |_| {
                            all_view.update(|ui| crate::keys::go_to(ui, crate::state::Screen::Kind(events_kind())))
                        },
                        "{all}"
                    }
                }
            }
            if let Some(empty) = empty {
                p { class: "pmuted", "{empty}" }
            }
            div { class: "ievlist", role: "list", {rows.into_iter()} }
        }
    }
}

/// One event: the warning icon, the reason, `ns/name` · message (its full text in a
/// styled tooltip), ×count, age.
fn event_row(view: &View, index: usize, warning: &OverviewWarning) -> Element {
    let catalog = view.catalog();
    let reason = display_safe(&warning.reason).into_owned();
    let object = match &warning.namespace {
        Some(namespace) => format!(
            "{}/{}",
            display_safe(namespace),
            display_safe(&warning.name)
        ),
        None => display_safe(&warning.name).into_owned(),
    };
    let message = display_safe(&warning.message).into_owned();
    let times = catalog.text_with(
        ov_keys::EVENT_COUNT,
        &[("count", &catalog.count(u64::from(warning.count)))],
    );
    let age = crate::issues::duration(view.frame.now - warning.at);
    let target = super::overview::warning_object(view, warning).map(|key| {
        let list = crate::palette::list_screen(&key, &view.frame.kinds);
        Target::Detail(key, DetailTab::Events, list)
    });
    let class = if target.is_some() { "iev pick" } else { "iev" };
    let click_view = view.clone();
    rsx! {
        div {
            key: "{index}",
            class: class,
            role: "listitem",
            onclick: move |_| {
                if let Some(target) = target.clone() {
                    click_view.update(move |ui| crate::overview::open(ui, target));
                }
            },
            {super::overview::warning_icon(14)}
            span { class: "er", "{reason}" }
            span { class: "em",
                span { class: "eo", "{object}" }
                span { class: "e3", " · {message}" }
                span { class: "tip iev-tip", role: "tooltip",
                    b { "{object}" }
                    span { "{message}" }
                }
            }
            span { class: "ex", "{times}" }
            span { class: "et", "{age}" }
        }
    }
}

// ---------------------------------------------------------------- the pane

/// The issue pane; `drawer` draws it over the list instead of docked in its column.
pub fn pane(view: &View, drawer: bool) -> Element {
    let list = view.data.issues.as_deref();
    let Some(issue) = shown(list, &view.ui.issues) else {
        return rsx! {};
    };
    let resolved = list
        .filter(|_| view.ui.issues.tab == IssueTab::Resolved)
        .and_then(|list| crate::issues::find_resolved(list, &issue.id));
    let label = view.catalog().text(keys::PANE);
    let class = if drawer {
        "pane over ipane on-slab"
    } else {
        "pane docked ipane on-slab"
    };
    let mut handle = view.handles.chain;
    let focus_view = view.clone();
    let double_view = view.clone();
    let kinds = Arc::clone(&view.frame.kinds);
    let head = pane_head(view, issue, resolved);
    let tail = pane_tail(view, issue);
    rsx! {
        aside {
            class: class,
            tabindex: "0",
            role: "region",
            "aria-label": "{label}",
            onmounted: move |event| handle.set(Some(event.data())),
            // The second half of a double click on the row that just opened the drawer
            // opens the cause of that row (nothing once the guard has passed).
            ondoubleclick: move |_| {
                double_view.update(|ui| crate::issues::drawer_double_click(ui, &kinds))
            },
            onfocus: move |_| {
                focus_view
                    .update(|ui| {
                        if ui.focus == Region::Chain {
                            return Vec::new();
                        }
                        let mut effects = focus_region(ui, Region::Chain);
                        effects.retain(|effect| *effect != Effect::Focus(FocusTarget::Chain));
                        effects
                    })
            },
            div { class: "pchain",
                div { class: "chain inpane", {super::why::issue_pane(view, head, tail)} }
            }
        }
    }
}

/// The header of the pane: the eyebrow (severity, since, how long), the title, "Root
/// cause" (or "Probable cause") and "Affected".
fn pane_head(view: &View, issue: &Issue, resolved: Option<&ResolvedIssue>) -> Element {
    let catalog = view.catalog();
    let now = view.frame.now;
    let eyebrow = crate::issues::eyebrow(catalog, issue, resolved, now);
    let title = crate::issues::title(catalog, issue, now);
    let root = crate::issues::root_cause(issue);
    let root_label = catalog.text(root.label());
    let cause = format!(
        "{} {}",
        display_safe(&root.kind),
        crate::issues::qualified(&root.key)
    );
    let affected_label = catalog.text(why_keys::AFFECTED);
    let affected = crate::issues::affected_text(catalog, &issue.affected);
    rsx! {
        div { class: "why-head",
            div { class: "why-eyebrow",
                {severity_icon(issue.severity, resolved.is_some())}
                span { "{eyebrow}" }
            }
            h2 { class: "why-title", "{title}" }
            dl { class: "why-kv",
                div { class: "why-kv-row",
                    dt { "{root_label}" }
                    dd { class: "mono", "{cause}" }
                }
                div { class: "why-kv-row",
                    dt { "{affected_label}" }
                    dd { "{affected}" }
                }
            }
        }
    }
}

/// What follows the "Why?" of the pane: "See the full why `w`" (or the line of the
/// detail being read) for an Application or a Certificate, "What changed just before"
/// (J5), then "Check the permission"
/// when the cause message is an RBAC denial.
fn pane_tail(view: &View, issue: &Issue) -> Element {
    let catalog = view.catalog();
    let full = super::why::issue_full_why(view);
    let offer = catalog.text(keys::FULL_WHY);
    let ask_view = view.clone();
    let shown = issue.clone();
    let kinds = view.frame.kinds.clone();
    let command = crate::issues::permission_command(issue, view.frame.context_name());
    let full = match full {
        FullWhy::Offer => rsx! {
            button {
                class: "full-why",
                r#type: "button",
                onclick: move |_| {
                    let (shown, kinds) = (shown.clone(), kinds.clone());
                    ask_view
                        .update(move |ui| match crate::issues::opened_on(&shown) {
                            DetailTab::Why => {
                                chain_click(ui, |ui| crate::issues::open_cause(ui, &shown, &kinds))
                            }
                            _ => crate::issues::full_why_click(ui, shown.cause.key.clone()),
                        })
                },
                {icons::chevron_right(13)}
                span { "{offer}" }
                span { class: "kbd", "w" }
            }
        },
        FullWhy::Reading(line) => rsx! {
            p { class: "full-why reading", role: "status", "{line}" }
        },
        FullWhy::None => rsx! {},
    };
    let failure = crate::changes::failure_of_issue(issue, view.frame.now);
    rsx! {
        {full}
        {super::incident::links(view, super::changes::before_link(view, failure), None)}
        if let Some(command) = command {
            {permission_box(view, &command)}
        }
    }
}

/// "Check the permission": the `kubectl auth can-i` command (mono, ellipsized, the
/// whole command in its styled tooltip) and its copy button. Copied, never run.
fn permission_box(view: &View, command: &str) -> Element {
    let catalog = view.catalog();
    let title = catalog.text(keys::PERMISSION);
    let copy_label = catalog.text(ui_keys::ACTION_COPY_COMMAND);
    let copied = view
        .ui
        .issues
        .permission_copied
        .then(|| catalog.text(ui_keys::TOAST_COPIED));
    let text = command.to_string();
    let copy_view = view.clone();
    rsx! {
        div { class: "why-sec perm",
            span { "{title}" }
            i { class: "ln" }
        }
        div { class: "cmdbox",
            {icons::terminal(14)}
            span { id: PERMISSION_ID, class: "cmd selectable", "{command}" }
            span { class: "tip cmd-tip", role: "tooltip", "{command}" }
            button {
                class: "icon-btn",
                r#type: "button",
                "aria-label": "{copy_label}",
                onclick: move |_| copy_permission(&copy_view, &text),
                {icons::copy(14)}
            }
            if let Some(copied) = copied {
                span { class: "copied", role: "status", "{copied}" }
            }
        }
    }
}

/// Copies the command of "Check the permission" as the app copies text (macOS: the
/// general pasteboard from Rust; elsewhere the webview copies its element by its fixed
/// id, the text never goes into a script), then says so. Nothing while the click guard
/// of the drawer runs (the second click of a double click on a row).
fn copy_permission(view: &View, command: &str) {
    if !crate::issues::pane_click_acts(&view.state.peek()) {
        return;
    }
    super::banner::copy_text(view, PERMISSION_ID, command, |view| {
        view.update(|ui| {
            ui.issues.permission_copied = true;
            Vec::new()
        });
    });
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::pin::Pin;
    use std::rc::Rc;

    use dioxus::dioxus_core::ScopeId;
    use dioxus::html::geometry::euclid::{Point2D, Size2D};
    use dioxus::html::geometry::{PixelsRect, PixelsVector2D};
    use dioxus::html::{MountedResult, RenderedElementBacking};
    use kd_api::issues::{IssueArea, IssueId, IssueReason, IssueSeverity, ResolvedIssue};
    use kd_api::view::NamespaceFilter;
    use kd_api::{Kind, ObjectKey};

    use super::*;
    use crate::fixture;
    use crate::source::{HostData, Source};
    use crate::state::UiState;
    use crate::ui::{App, AppContext};

    /// The app on the Issues screen of the fixture, rendered once.
    fn app() -> VirtualDom {
        window(fixture::issues_view())
    }

    /// The Issues screen once every source answered.
    fn read_view() -> crate::source::Fixture {
        let mut fixture = fixture::issues_view();
        let now = fixture.now;
        fixture::overview_data(&mut fixture.data, now, kd_api::OverviewRange::Day);
        fixture
    }

    /// The app on the Issues screen of `fixture`, rendered once.
    fn window(fixture: crate::source::Fixture) -> VirtualDom {
        let context = AppContext {
            source: Source::fixture(fixture),
            catalog: Catalog::french_utc(),
            preferences: None,
            initial: fixture::issues_ui(),
            downloads: None,
        };
        let mut dom = VirtualDom::new(App).with_root_context(context);
        let _ = dom.rebuild_to_vec();
        dom
    }

    /// Changes the issue list (and the UI state follows it, as the wake loop does),
    /// then renders the window again in place (a diff, as in the webview).
    fn change(
        dom: &mut VirtualDom,
        list: impl FnOnce(&mut IssueList),
        ui: impl FnOnce(&mut UiState),
    ) -> String {
        let mut host: Signal<HostData> = dom.in_scope(ScopeId::APP, consume_context);
        let mut state: Signal<UiState> = dom.in_scope(ScopeId::APP, consume_context);
        dom.in_runtime(|| {
            host.with_mut(|data| {
                if let Some(issues) = data.issues.as_mut() {
                    list(issues);
                }
                data.narrow_issues_again();
            });
            state.with_mut(ui);
            crate::ui::narrow_issues(&mut state, &mut host, &Catalog::french_utc());
            let issues = host.peek().shown_issues().cloned();
            state.with_mut(|state| {
                crate::issues::reconcile(state, issues.as_ref());
            });
        });
        dom.mark_dirty(ScopeId::APP);
        let _ = dom.render_immediate_to_vec();
        dioxus_ssr::render(dom)
    }

    /// The Issues screen of `fixture`, in `ui`.
    fn page(fixture: crate::source::Fixture, ui: UiState) -> String {
        let context = AppContext {
            source: Source::fixture(fixture),
            catalog: Catalog::french_utc(),
            preferences: None,
            initial: ui,
            downloads: None,
        };
        let mut dom = VirtualDom::new(App).with_root_context(context);
        let _ = dom.rebuild_to_vec();
        dioxus_ssr::render(&dom)
    }

    /// "Can't read" is not "there is none".
    #[test]
    fn refused_events_are_not_called_none() {
        let with = |freshness: kd_api::Freshness| {
            let mut fixture = fixture::issues_view();
            let now = fixture.now;
            fixture::overview_data(&mut fixture.data, now, kd_api::OverviewRange::Day);
            let summary = fixture.data.overview_summary.as_mut().expect("a summary");
            summary.warnings.freshness = freshness;
            summary.warnings.latest.clear();
            page(fixture, fixture::issues_ui())
        };
        let none = ">Aucun avertissement récent<";
        assert!(with(kd_api::Freshness::Live).contains(none));
        let refused = with(kd_api::Freshness::Forbidden { at: 0 });
        assert!(!refused.contains(none));
        assert!(refused.contains(">Impossible de lire les Events\u{a0}: accès refusé<"));
        let mut failed = read_view();
        let summary = failed.data.overview_summary.as_mut().expect("a summary");
        summary.warnings.freshness = kd_api::Freshness::Untracked;
        summary.warnings.failed = true;
        summary.warnings.latest.clear();
        let failed = page(failed, fixture::issues_ui());
        assert!(failed.contains("<p class=\"pmuted\">Impossible de lire les Events</p>"));
    }

    /// Pods that could not be read are not Pods that are being read: the page says so, with
    /// what the other sources tell.
    #[test]
    fn pods_that_failed_are_not_awaited() {
        let mut fixture = read_view();
        let list = fixture.data.issues.as_mut().expect("the issues");
        list.pods = kd_api::Freshness::Untracked;
        list.failed = vec![kd_api::issues::IssueSource::Pods];
        let html = page(fixture, fixture::issues_ui());
        assert!(!html.contains("ilist skeleton"));
        assert!(
            html.contains("<span>Impossible de lire les Pods</span>"),
            "{html}"
        );
    }

    /// Nor is what was not read yet, before the first answer of the host and after it.
    #[test]
    fn unread_events_are_not_called_none() {
        let mut waits = read_view();
        let summary = waits.data.overview_summary.as_mut().expect("a summary");
        summary.warnings.freshness = kd_api::Freshness::Untracked;
        summary.warnings.latest.clear();
        let mut silent = read_view();
        silent.data.overview_summary = None;
        for fixture in [waits, silent] {
            let html = page(fixture, fixture::issues_ui());
            assert!(!html.contains(">Aucun avertissement récent<"));
            assert!(html.contains("<p class=\"pmuted\">Lecture en cours…</p>"));
        }
    }

    /// The host sends the latest of each namespace: those of the one picked show, behind six
    /// newer ones of another.
    #[test]
    fn the_events_of_the_namespace_picked_are_shown() {
        let shown = |namespace: &str| {
            let mut fixture = read_view();
            let summary = fixture.data.overview_summary.as_mut().expect("a summary");
            let mut own = summary.warnings.latest[0].clone();
            let mut of = |namespace: &str, count: usize| {
                own.namespace = Some(namespace.to_string());
                vec![own.clone(); count]
            };
            summary.warnings.latest = [of("noisy", 6), of("calm", 3)].concat();
            let mut ui = fixture::issues_ui();
            ui.namespace = NamespaceFilter::one(namespace);
            let html = page(fixture, ui);
            let rows = html.matches("class=\"iev\"").count();
            let none = html.contains(">Aucun avertissement récent<");
            (rows + html.matches("class=\"iev pick\"").count(), none)
        };
        assert_eq!(shown("calm"), (3, false));
        assert_eq!(shown("noisy"), (6, false));
        assert_eq!(shown("other"), (0, true));
    }

    /// The end of a title says what is wrong. The table of the Pods has the whole panel; the
    /// issues share it with their pane.
    #[test]
    fn a_long_title_keeps_its_end_after_another_list_was_drawn() {
        let mut fixture = fixture::issues_view();
        let list = fixture.data.issues.as_mut().expect("the issues");
        let issue = &mut list.open[0];
        issue.reason = IssueReason::CannotStart;
        issue.cause.key.name = "create-container-config-error-in-the-payments-api".to_string();
        issue.cause.state = Some("CreateContainerConfigError".to_string());
        let mut ui = fixture::issues_ui();
        ui.pods.resized = true;
        ui.pods.viewport_width = 1_223.0;
        let html = page(fixture, ui);
        let row = html.split("class=\"irow").nth(1);
        let title = row.and_then(|row| row.split("<span class=\"title\">").nth(1));
        let title = title.and_then(|title| title.split("</span>").next());
        let title = title.expect("the title of the first row");
        assert!(title.ends_with("CreateContainerConfigError"), "{title}");
        assert!(title.contains('…'), "cut in its middle: {title}");
    }

    /// `ns/name` keeps its `/` and both sides of it: the end of the name tells two Pods apart,
    /// and a long namespace does not take its place.
    #[test]
    fn a_long_object_keeps_its_name_and_its_namespace() {
        let object = |namespace: &str, name: &str| {
            let mut fixture = fixture::issues_view();
            let list = fixture.data.issues.as_mut().expect("the issues");
            let key = &mut list.open[0].cause.key;
            key.namespace = Some(namespace.to_string());
            key.name = name.to_string();
            let mut ui = fixture::issues_ui();
            ui.window.width = 1_100.0;
            let html = page(fixture, ui);
            let (_, object) = html.split_once("<span class=\"obj\">").expect("a row");
            object.split_once("</span>").expect("its end").0.to_string()
        };
        let name = "d783ec0c-d27c-45f4-803a-47d5fd158acf.answers.1";
        let short = object("kd-win-rollouts", &format!("{name}-{name}"));
        assert!(short.starts_with("kd-win-rollouts/d783ec0c-"), "{short}");
        assert!(
            short.contains('…') && short.ends_with("answers.1"),
            "{short}"
        );
        let long = object(&"a-long-namespace-".repeat(3), name);
        let (namespace, cut) = long.split_once('/').expect("ns/name");
        assert!(
            namespace.starts_with("a-long-") && namespace.ends_with("space-"),
            "{long}"
        );
        assert!(
            cut.starts_with("d783ec0c-") && cut.ends_with("answers.1"),
            "{long}"
        );
        assert_eq!(object("payments", "api-0"), "payments/api-0");
    }

    /// How many rows the list draws.
    fn rows(html: &str) -> usize {
        html.matches("class=\"irow").count()
    }

    #[test]
    fn the_screen_follows_frame_a1() {
        let html = dioxus_ssr::render(&app());
        // The main bar: the title and the tabs with their counts.
        assert!(html.contains("<h1>Problèmes</h1>"));
        assert!(html.contains(">Ouverts</span><span class=\"c\">5</span>"));
        assert!(html.contains(">En observation</span><span class=\"c\">2</span>"));
        assert!(html.contains(">Résolus aujourd&#39;hui</span><span class=\"c\">1</span>"));
        // The groups and the rows.
        assert!(html.contains("<span class=\"gl\">Critique</span><span class=\"c\">2</span>"));
        assert!(html.contains("<span class=\"gl\">À surveiller</span><span class=\"c\">3</span>"));
        assert_eq!(rows(&html), 5);
        assert!(
            html.contains("class=\"irow on\""),
            "the first issue is highlighted"
        );
        assert!(html.contains(">AWS refuse le SecretStore aws-sm-checkout<"));
        assert!(html.contains("<span class=\"chip\">6 concernés</span>"));
        assert!(html.contains("<span class=\"area\">External Secrets</span>"));
        assert!(
            html.contains(
                "<span class=\"age\">2h 41m</span><span class=\"when\">depuis 19:06</span>"
            )
        );
        // The healthy strip and the recent events (no summary in this fixture: "—").
        assert!(html.contains("<div class=\"hh\"><span>Dans tout le cluster</span></div>"));
        assert_eq!(
            html.matches("class=\"stat pick\"").count() + html.matches("class=\"stat\"").count(),
            4
        );
        // The pane: eyebrow, title, root cause, affected, the chain, the permission.
        assert!(html.contains("class=\"pane docked ipane on-slab\""));
        assert!(html.contains("Critique · depuis 19:06 · 2h 41m"));
        assert!(
            html.contains("<h2 class=\"why-title\">AWS refuse le SecretStore aws-sm-checkout</h2>")
        );
        assert!(html.contains("SecretStore checkout/aws-sm-checkout"));
        assert!(html.contains("6 objets · 3 Pods ne peuvent pas démarrer"));
        assert!(
            html.contains("class=\"node reveal"),
            "the chain of the core"
        );
        assert!(html.contains(">Vérifier le droit<"));
        let command = "kubectl auth can-i get secrets -n vault --as \
system:serviceaccount:checkout:eso-reader --context";
        assert!(html.contains(command), "{html}");
        // The whole command in a styled tooltip, never a title.
        let start = html.find("class=\"cmdbox\"").expect("the box");
        let cmdbox = &html[start..start + html[start..].find("</button>").unwrap_or(0)];
        assert!(cmdbox.contains("role=\"tooltip\""));
        assert!(!cmdbox.contains("title="));
        // The actions: Open <cause kind>, Copy chain.
        assert!(html.contains(">Ouvrir le SecretStore<"));
        assert!(html.contains(">Copier la chaîne"));
        // The sidebar: Issues under the dashboard ("Cluster"), with the open count in
        // critical text.
        let issues = html.find(">Problèmes</span>").expect("the entry");
        let overview = html
            .find(">Vue d&#39;ensemble</span>")
            .expect("the dashboard");
        assert!(overview < issues);
        assert!(html.contains("<span class=\"n bad\" title=\"5 ouverts\">5</span>"));
    }

    /// The head, the tag of the chain and the button name one object (I5). The title keeps the
    /// object of the problem.
    #[test]
    fn the_pane_names_the_cause_that_its_chain_tags() {
        let shown = |issue: Issue| {
            let mut ui = fixture::issues_ui();
            crate::issues::select(&mut ui, issue.id.clone());
            let mut fixture = fixture::issues_view();
            fixture.data.issues.as_mut().expect("the issues").open[0] = issue;
            page(fixture, ui)
        };
        let store = "<dd class=\"mono\">SecretStore checkout/aws-sm-checkout</dd>";
        for (issue, label) in [
            (fixture::lone_issue(), "Cause racine"),
            (fixture::unsure_issue(), "Cause probable"),
        ] {
            let html = shown(issue);
            assert!(html.contains(&format!("<dt>{label}</dt>{store}")), "{html}");
            assert!(html.contains(&format!(">{label}</span>")), "the tag");
            assert!(html.contains(">Ouvrir le SecretStore<"));
            assert!(!html.contains(">Ouvrir le Pod<"));
            assert!(html.contains(&format!("{} ne peut pas démarrer", fixture::S1_START_POD)));
        }
        // The Pod of the chain stands for those of its workload.
        let html = shown(fixture::workload_issue());
        let own = "<dt>Cause racine</dt><dd class=\"mono\">Deployment checkout/checkout-api</dd>";
        assert!(html.contains(own), "{html}");
        assert!(html.contains(">Ouvrir le Deployment<"));
        let tags = |html: &str| {
            let tag = |class: &str| html.contains(&format!("class=\"tag {class}\">"));
            (tag("root"), tag("start"))
        };
        assert_eq!(tags(&html), (false, true), "one cause is named");
        // Alone, the Pod is the cause.
        let mut alone = fixture::lone_issue();
        let own = fixture::workload_issue();
        (alone.chain, alone.chain_cause) = (own.chain, own.chain_cause);
        let html = shown(alone);
        assert_eq!(tags(&html), (true, true), "{html}");
        assert!(html.contains(">Ouvrir le Pod<"));
    }

    /// The pane names the Secret, and opens what there is to open.
    #[test]
    fn a_cause_that_does_not_exist_is_named_and_not_opened() {
        let issue = fixture::absent_secret_issue();
        let mut ui = fixture::issues_ui();
        crate::issues::select(&mut ui, issue.id.clone());
        let mut fixture = fixture::issues_view();
        fixture.data.issues.as_mut().expect("the issues").open[0] = issue;
        let html = page(fixture, ui);
        assert!(html.contains("<dt>Cause racine</dt><dd class=\"mono\">Secret checkout/"));
        assert!(html.contains(">Ouvrir le Pod<"), "{html}");
        assert!(!html.contains(">Ouvrir le Secret<"));
    }

    /// The filter row has the search field next to the namespace token; a search
    /// narrows the rows and the counts of the tabs, and one that leaves nothing says
    /// so (not that all is well).
    #[test]
    fn the_search_field_narrows_the_list() {
        let mut dom = app();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("placeholder=\"Filtrer par nom, namespace, cause…\""));
        assert!(html.contains("<span class=\"kbd\">/</span>"));
        let html = change(
            &mut dom,
            |_| {},
            |ui| ui.issues.search = "spark".to_string(),
        );
        assert_eq!(rows(&html), 1);
        assert!(html.contains(">Ouverts</span><span class=\"c\">1</span>"));
        assert!(html.contains("value=\"spark\""));
        let html = change(&mut dom, |_| {}, |ui| ui.issues.search = "zzz".to_string());
        assert_eq!(rows(&html), 0);
        assert!(html.contains("Aucun résultat pour"), "{html}");
        assert!(html.contains("zzz"));
        assert!(!html.contains("Rien ne requiert votre attention"));
    }

    /// A namespace or a search narrowing a tab the host cut looks among the issues it
    /// sent only: the tab says so, and never shows its all-clear and its check.
    #[test]
    fn a_narrowed_tab_the_host_cut_says_so_and_never_shows_its_all_clear() {
        let mut dom = window(read_view());
        let note = "Seuls les 5 problèmes reçus ont été filtrés";
        // More open issues than the list holds, nothing narrows: no note.
        let html = change(&mut dom, |list| list.more_open = 120, |_| {});
        assert!(!html.contains(note));
        // A namespace none of the issues received is in.
        let html = change(
            &mut dom,
            |_| {},
            |ui| ui.namespace = kd_api::view::NamespaceFilter::one("nowhere"),
        );
        assert_eq!(rows(&html), 0);
        assert!(html.contains(note), "{html}");
        assert!(!html.contains("Rien ne requiert votre attention"));
        assert!(!html.contains("class=\"iempty\""), "no all-clear check");
        // The whole list received (no issue beyond it, every affected object named): the
        // problems are in the other namespaces, and the tab says no more than that.
        let html = change(
            &mut dom,
            |list| {
                list.more_open = 0;
                for issue in &mut list.open {
                    issue.affected.count =
                        u32::try_from(issue.affected.sample.len()).expect("a short sample");
                }
            },
            |_| {},
        );
        assert!(!html.contains(note));
        assert!(html.contains("class=\"iempty\""), "{html}");
        assert!(html.contains(ELSEWHERE) && !html.contains("Rien ne requiert votre attention"));
        assert!(!has_check(&html), "no all-clear check");
        // Nothing is open anywhere: the all-clear is true in every namespace.
        let html = change(
            &mut dom,
            |list| {
                list.open.clear();
                list.counts.critical = 0;
                list.counts.needs_attention = 0;
            },
            |_| {},
        );
        assert!(html.contains("Rien ne requiert votre attention pour l&#39;instant"));
        assert!(has_check(&html) && !html.contains(ELSEWHERE));
    }

    /// What the page says of a namespace without a problem while others have some.
    const ELSEWHERE: &str = "Rien dans le namespace nowhere";

    /// Whether the line of an empty tab has an icon, the check of the all-clear.
    fn has_check(html: &str) -> bool {
        let line = html.split("class=\"iempty\"").nth(1).expect("the line");
        line[..line.find("</p>").expect("its end")].contains("<svg")
    }

    /// The tabs of what is watched and of what ended say the same of a namespace that has none
    /// of theirs.
    #[test]
    fn an_empty_tab_does_not_speak_for_the_namespaces_it_hides() {
        for (tab, nothing) in [
            (IssueTab::Watching, "Rien en observation"),
            (IssueTab::Resolved, "Rien de résolu"),
        ] {
            let mut dom = app();
            let html = change(
                &mut dom,
                |list| {
                    for issue in &mut list.watching {
                        issue.affected.count =
                            u32::try_from(issue.affected.sample.len()).expect("a short sample");
                    }
                    for resolved in &mut list.resolved {
                        let affected = &mut resolved.issue.affected;
                        affected.count =
                            u32::try_from(affected.sample.len()).expect("a short sample");
                    }
                },
                |ui| {
                    ui.issues.tab = tab;
                    ui.namespace = kd_api::view::NamespaceFilter::one("nowhere");
                },
            );
            assert_eq!(rows(&html), 0);
            assert!(html.contains(ELSEWHERE), "{tab:?}: {html}");
            assert!(!html.contains(nothing) && !has_check(&html), "{tab:?}");
        }
    }

    /// The list is diffed in place (never drawn again from scratch) when an issue
    /// appears, two merge, one resolves and a group empties: every item is keyed.
    #[test]
    fn the_list_changes_in_place() {
        let mut dom = window(read_view());
        // An issue appears.
        let html = change(
            &mut dom,
            |list| {
                let mut node = fixture::issue(
                    "Node",
                    ObjectKey::cluster(Kind::Pod, "node-7"),
                    IssueReason::NodeNotReady,
                    IssueSeverity::Critical,
                    IssueArea::Cluster,
                    1,
                    4,
                );
                node.cause.state = Some("NotReady".to_string());
                list.open.insert(2, node);
                list.counts.critical += 1;
            },
            |_| {},
        );
        assert_eq!(rows(&html), 6);
        assert!(html.contains(">Le Node node-7 est NotReady<"));
        // Two merge: the crash loop and the new Node fold into the store issue.
        let html = change(
            &mut dom,
            |list| {
                list.open.remove(2);
                list.open.remove(1);
                list.open[0].affected.count = 11;
                list.counts.critical = 1;
            },
            |_| {},
        );
        assert_eq!(rows(&html), 4);
        assert!(html.contains("<span class=\"chip\">11 concernés</span>"));
        assert!(html.contains("<span class=\"gl\">Critique</span><span class=\"c\">1</span>"));
        // The highlighted one resolves: the next one takes the highlight.
        let html = change(
            &mut dom,
            |list| {
                let store = list.open.remove(0);
                list.resolved.insert(
                    0,
                    ResolvedIssue {
                        issue: store,
                        cleared_at: list.at,
                        lasted: Some(60_000),
                    },
                );
                list.counts.critical = 0;
                list.counts.resolved += 1;
            },
            |_| {},
        );
        assert_eq!(rows(&html), 3);
        assert!(
            !html.contains(">Critique</span>"),
            "an empty group has no header"
        );
        assert!(html.contains("class=\"irow on\""));
        assert!(html.contains(">payments-admin-tls ne peut pas être renouvelé<"));
        // A group empties: "Nothing needs you right now".
        let html = change(
            &mut dom,
            |list| {
                list.open.clear();
                list.counts.needs_attention = 0;
            },
            |_| {},
        );
        assert_eq!(rows(&html), 0);
        assert!(html.contains(">Rien ne requiert votre attention pour l&#39;instant<"));
        assert!(!html.contains("ipane"), "no issue, no pane");
        // The other tabs, in place.
        let html = change(
            &mut dom,
            |_| {},
            |ui| crate::issues::set_tab(ui, IssueTab::Resolved, None),
        );
        assert_eq!(rows(&html), 2);
        assert!(html.contains("class=\"irow on resolved\""));
        assert!(html.contains("Résolu · résolu à"));
        // When it cleared over how long it lasted, in words at every width.
        let row = &html[html.find("class=\"irow on resolved\"").expect("the row")..];
        assert!(row.contains("<span class=\"age\">résolu à"), "{row}");
        assert!(row.contains("<span class=\"when\">a duré"), "{row}");
        let html = change(
            &mut dom,
            |_| {},
            |ui| crate::issues::set_tab(ui, IssueTab::Watching, None),
        );
        assert_eq!(rows(&html), 2);
        assert!(html.contains(">Voir le pourquoi complet<"));
    }

    /// The highlighted row of a page (its markup up to the end of the row) and the
    /// title of the pane; panics unless exactly one row is highlighted.
    fn highlighted(html: &str) -> (&str, &str) {
        assert_eq!(html.matches("class=\"irow on").count(), 1, "{html}");
        let start = html.find("class=\"irow on").expect("a highlighted row");
        let row = &html[start..start + html[start..].find("</div>").expect("its end")];
        let title = html.find("class=\"why-title\">").expect("the pane title");
        let title = &html[title..title + html[title..].find("</h2>").expect("its end")];
        (row, title)
    }

    /// Resolves the open issue `id` of the list, as the host sends it (moved to
    /// Resolved today, the counts follow).
    fn resolve(list: &mut IssueList, id: &IssueId) {
        let at = list
            .open
            .iter()
            .position(|issue| &issue.id == id)
            .expect("an open issue");
        let issue = list.open.remove(at);
        match issue.severity {
            IssueSeverity::Critical => list.counts.critical -= 1,
            _ => list.counts.needs_attention -= 1,
        }
        list.resolved.insert(
            0,
            ResolvedIssue {
                issue,
                cleared_at: list.at,
                lasted: Some(60_000),
            },
        );
        list.counts.resolved += 1;
    }

    /// A highlighted issue that resolves hands the highlight over to the row that takes
    /// its place, in place: the next row, the previous one for the last row, across
    /// the group border for the last Critical. (The list keeps its scroll: `reconcile`
    /// returns no row to reveal then, see `crate::issues` tests.)
    #[test]
    fn a_resolved_highlight_hands_over_to_the_row_in_its_place() {
        let mut dom = app();
        let list = fixture::issue_list();
        let [_, crash, renew, _, sync] = std::array::from_fn(|index| list.open[index].id.clone());
        let html = change(
            &mut dom,
            |_| {},
            |ui| crate::issues::select(ui, renew.clone()),
        );
        let (row, _) = highlighted(&html);
        assert!(row.contains("payments-admin-tls"), "{row}");
        // renew resolves: spark, the next row.
        let html = change(&mut dom, |list| resolve(list, &renew), |_| {});
        assert_eq!(rows(&html), 4);
        let (row, title) = highlighted(&html);
        assert!(row.contains("analytics/spark-worker"), "{row}");
        assert!(
            title.contains("spark-worker ne peut pas être planifié"),
            "{title}"
        );
        // sync, the last row, resolves: spark, the previous row.
        let _ = change(
            &mut dom,
            |_| {},
            |ui| crate::issues::select(ui, sync.clone()),
        );
        let html = change(&mut dom, |list| resolve(list, &sync), |_| {});
        assert_eq!(rows(&html), 3);
        let (row, title) = highlighted(&html);
        assert!(row.contains("analytics/spark-worker"), "{row}");
        assert!(title.contains("spark-worker"), "{title}");
        // crash, the last Critical, resolves: the first Needs attention row, and the
        // "Critique" header counts one.
        let _ = change(
            &mut dom,
            |_| {},
            |ui| crate::issues::select(ui, crash.clone()),
        );
        let html = change(&mut dom, |list| resolve(list, &crash), |_| {});
        assert_eq!(rows(&html), 2);
        let (row, title) = highlighted(&html);
        assert!(row.contains("analytics/spark-worker"), "{row}");
        assert!(title.contains("spark-worker"), "{title}");
        assert!(html.contains("<span class=\"gl\">Critique</span><span class=\"c\">1</span>"));
        assert!(html.contains("<span class=\"gl\">À surveiller</span><span class=\"c\">1</span>"));
    }

    /// A group whose issues the host cut from the list keeps its header and says how
    /// many more, in place; its rows coming back replace that line; Resolved today says
    /// how many it does not hold.
    #[test]
    fn a_cut_group_keeps_its_header_in_place() {
        let mut dom = app();
        let html = change(
            &mut dom,
            |list| {
                list.open
                    .retain(|issue| issue.severity == IssueSeverity::Critical);
                list.counts.needs_attention = 413;
            },
            |_| {},
        );
        assert_eq!(rows(&html), 2);
        assert!(
            html.contains("<span class=\"gl\">À surveiller</span><span class=\"c\">413</span>")
        );
        assert!(html.contains(">et 413 de plus<"));
        let html = change(
            &mut dom,
            |list| {
                *list = fixture::issue_list();
            },
            |_| {},
        );
        assert_eq!(rows(&html), 5);
        assert!(!html.contains("class=\"imore\""));
        let html = change(
            &mut dom,
            |list| list.counts.resolved = 120,
            |ui| crate::issues::set_tab(ui, IssueTab::Resolved, None),
        );
        assert!(html.contains(">et 119 de plus<"), "{html}");
    }

    /// What the wake loop runs after each wake, at launch on the Issues screen: only
    /// the subscriptions go out (no `OpenDetail`, no chain request); a highlight and a
    /// tab change send nothing more; leaving the screen sends nothing either (the
    /// subscription lasts the session, for the count of the sidebar).
    #[test]
    fn the_launch_sends_only_the_subscriptions_and_leaving_keeps_them() {
        use std::sync::Arc;
        let fixture = Arc::new({
            let mut fixture = fixture::issues_view();
            fixture.data.issues_sent = None;
            fixture
        });
        let source = Source::Fixture(Arc::clone(&fixture));
        let context = AppContext {
            source: source.clone(),
            catalog: Catalog::french_utc(),
            preferences: None,
            initial: fixture::issues_ui(),
            downloads: None,
        };
        let mut dom = VirtualDom::new(App).with_root_context(context);
        let _ = dom.rebuild_to_vec();
        let mut host: Signal<HostData> = dom.in_scope(ScopeId::APP, consume_context);
        let mut state: Signal<UiState> = dom.in_scope(ScopeId::APP, consume_context);
        let wake = |state: &mut Signal<UiState>, host: &mut Signal<HostData>| {
            let frame = source.frame();
            let handles = crate::ui::Handles::new();
            let _ = crate::ui::reconcile_issues(state, host);
            crate::ui::request_pending_chain(&source, state, &frame);
            crate::ui::after_drawer(&source, state, &frame, handles);
            crate::ui::subscribe_overview(&source, state, host, &frame);
            crate::ui::subscribe_issues(&source, host, &frame);
        };
        let commands = |fixture: &crate::source::Fixture| -> Vec<kd_api::Command> {
            fixture
                .sent_commands()
                .into_iter()
                .map(|(_, command)| command)
                .collect()
        };
        dom.in_scope(ScopeId::APP, || {
            wake(&mut state, &mut host);
            wake(&mut state, &mut host);
        });
        assert_eq!(
            commands(&fixture),
            vec![
                kd_api::Command::SubscribeOverview {
                    range: kd_api::OverviewRange::Day
                },
                kd_api::Command::SubscribeIssues,
            ]
        );
        // A highlight, a tab, a fold: nothing more.
        let list = fixture::issue_list();
        dom.in_scope(ScopeId::APP, || {
            state.with_mut(|ui| {
                crate::issues::select(ui, list.open[3].id.clone());
                crate::issues::set_tab(ui, IssueTab::Watching, Some(&list));
                crate::issues::set_folded(ui, IssueGroup::Critical, true);
            });
            wake(&mut state, &mut host);
        });
        assert_eq!(commands(&fixture).len(), 2);
        // Leaving: nothing, the subscription stays.
        dom.in_scope(ScopeId::APP, || {
            state.with_mut(|ui| {
                let _ = crate::keys::go_to(ui, crate::state::Screen::Pods);
            });
            wake(&mut state, &mut host);
            wake(&mut state, &mut host);
        });
        assert_eq!(commands(&fixture).len(), 2);
    }

    /// The sidebar counts of the Applications and the Certificates come from readings
    /// the host already sends: with them, the launch on the Issues screen and leaving it
    /// send exactly what they send without them (the two subscriptions, nothing more),
    /// and the window on Pods shows both counts (on the captions of their folded
    /// groups), and the count of open issues on the entry of the Issues screen.
    #[test]
    fn the_add_on_counts_send_nothing() {
        use std::sync::Arc;
        let run = |readings: bool| -> (Vec<kd_api::Command>, Vec<kd_api::Command>, String) {
            let fixture = Arc::new({
                let mut fixture = fixture::issues_view();
                fixture.data.issues_sent = None;
                fixture::serve_add_ons(&mut fixture);
                let now = fixture.now;
                fixture::overview_data(&mut fixture.data, now, kd_api::OverviewRange::Day);
                if readings {
                    let summary = fixture
                        .data
                        .overview_summary
                        .as_deref_mut()
                        .expect("a summary");
                    fixture::add_on_readings(summary, now);
                }
                fixture
            });
            let source = Source::Fixture(Arc::clone(&fixture));
            let context = AppContext {
                source: source.clone(),
                catalog: Catalog::french_utc(),
                preferences: None,
                initial: fixture::issues_ui(),
                downloads: None,
            };
            let mut dom = VirtualDom::new(App).with_root_context(context);
            let _ = dom.rebuild_to_vec();
            let mut host: Signal<HostData> = dom.in_scope(ScopeId::APP, consume_context);
            let mut state: Signal<UiState> = dom.in_scope(ScopeId::APP, consume_context);
            let wake = |state: &mut Signal<UiState>, host: &mut Signal<HostData>| {
                let frame = source.frame();
                let handles = crate::ui::Handles::new();
                let _ = crate::ui::reconcile_issues(state, host);
                crate::ui::request_pending_chain(&source, state, &frame);
                crate::ui::after_drawer(&source, state, &frame, handles);
                crate::ui::subscribe_overview(&source, state, host, &frame);
                crate::ui::subscribe_issues(&source, host, &frame);
            };
            let commands = || -> Vec<kd_api::Command> {
                fixture
                    .sent_commands()
                    .into_iter()
                    .map(|(_, command)| command)
                    .collect()
            };
            dom.in_scope(ScopeId::APP, || {
                wake(&mut state, &mut host);
                wake(&mut state, &mut host);
            });
            let launch = commands();
            dom.in_scope(ScopeId::APP, || {
                state.with_mut(|ui| {
                    let _ = crate::keys::go_to(ui, crate::state::Screen::Pods);
                });
                wake(&mut state, &mut host);
                wake(&mut state, &mut host);
            });
            dom.mark_dirty(ScopeId::APP);
            let _ = dom.render_immediate_to_vec();
            (launch, commands(), dioxus_ssr::render(&dom))
        };
        let (launch, all, html) = run(true);
        assert_eq!(
            launch,
            vec![
                kd_api::Command::SubscribeOverview {
                    range: kd_api::OverviewRange::Day
                },
                kd_api::Command::SubscribeIssues,
            ]
        );
        assert_eq!(all, launch, "leaving sends nothing");
        assert!(html.contains("<h1>Pods</h1>"), "on Pods");
        let list = fixture::issue_list();
        let tone = if list.counts.critical > 0 {
            "bad"
        } else {
            "warn"
        };
        let open = list.counts.open();
        assert!(open > 0, "the fixture has open issues");
        assert!(
            html.contains(&format!(
                "<span class=\"nl\">Problèmes</span><span class=\"n {tone}\" title=\"{open} ouverts\">{open}</span>"
            )),
            "the Issues entry shows its count on Pods: {html}"
        );
        assert!(
            html.contains(
                "<span class=\"nl\">argoproj.io</span><span class=\"n warn\" title=\"1 à surveiller\">1</span>"
            ),
            "{html}"
        );
        assert!(
            html.contains(
                "<span class=\"nl\">cert-manager.io</span><span class=\"n warn\" title=\"2 à surveiller\">2</span>"
            ),
            "{html}"
        );
        // Without the readings: no add-on count, the same commands.
        let (launch_without, all_without, html) = run(false);
        assert_eq!(launch_without, launch);
        assert_eq!(all_without, all);
        assert!(
            html.contains("<span class=\"nl\">argoproj.io</span></"),
            "{html}"
        );
        assert!(
            html.contains("<span class=\"nl\">cert-manager.io</span></"),
            "{html}"
        );
    }

    /// A folded group keeps its header and drops its rows, in place; a refused source
    /// says so under the list; before the first data, skeleton rows.
    #[test]
    fn folding_and_the_quiet_states_change_in_place() {
        let mut dom = app();
        let html = change(
            &mut dom,
            |_| {},
            |ui| crate::issues::set_folded(ui, IssueGroup::Critical, true),
        );
        assert_eq!(rows(&html), 3);
        assert!(html.contains("class=\"igh folded\""));
        let html = change(
            &mut dom,
            |list| {
                list.unreadable = vec![kd_api::issues::IssueSource::Applications];
            },
            |ui| crate::issues::set_folded(ui, IssueGroup::Critical, false),
        );
        assert_eq!(rows(&html), 5);
        assert!(html.contains("Impossible de lire les Applications Argo CD\u{a0}: accès refusé"));
        let html = change(
            &mut dom,
            |list| list.failed = vec![kd_api::issues::IssueSource::Nodes],
            |_| {},
        );
        assert!(html.contains("<span>Impossible de lire les Nodes</span>"));
        let html = change(
            &mut dom,
            |list| list.pods = kd_api::Freshness::Untracked,
            |_| {},
        );
        assert!(html.contains("aria-busy=\"true\""));
        assert_eq!(html.matches("class=\"irow wait\"").count(), SKELETON_ROWS);
        // Nor does a tab count what nobody read.
        for tab in ["Ouverts", "En observation", "Résolus aujourd&#39;hui"] {
            assert!(html.contains(&format!(">{tab}</span></button>")), "{tab}");
        }
    }

    /// Until each source answered once, nobody knows that the rest is well.
    #[test]
    fn nothing_is_called_well_before_it_was_read() {
        use kd_api::overview::Reading;
        use kd_api::{Freshness, OverviewSummary};
        type Edit = fn(&mut IssueList, &mut OverviewSummary);
        let drawn = |edit: Edit, open: bool| {
            let mut fixture = read_view();
            let list = fixture.data.issues.as_mut().expect("the issues");
            if !open {
                list.open.clear();
                list.counts = Default::default();
            }
            let summary = fixture.data.overview_summary.as_mut().expect("a summary");
            edit(list, summary);
            page(fixture, fixture::issues_ui())
        };
        let said = |edit: Edit| {
            let html = drawn(edit, true);
            let strip = html.split("<div class=\"hh\">").nth(1).expect("the strip");
            strip[..strip.find("</div>").expect("its end")].to_string()
        };
        // Nor does "Ouverts" say that nothing needs the user.
        let nothing_open = |edit: Edit| {
            let html = drawn(edit, false);
            let empty = html.split("class=\"iempty\"").nth(1).unwrap_or_default();
            empty[..empty.find("</p>").unwrap_or(0)].to_string()
        };
        let calm = "Rien ne requiert votre attention pour l&#39;instant";
        let all_read = nothing_open(|_, _| {});
        assert!(
            all_read.contains("<svg") && all_read.contains(calm),
            "{all_read}"
        );
        assert!(said(|_, _| {}).contains(">Tout le reste va bien<"));
        let unread: [Edit; 6] = [
            // The skeleton of the first reading, whatever was refused so far.
            |list, _| {
                *list = IssueList::empty(list.at);
                list.unreadable = vec![kd_api::issues::IssueSource::Nodes];
            },
            |_, summary| summary.warnings.freshness = Freshness::Untracked,
            |_, summary| summary.kinds.nodes = Reading::Pending,
            |_, summary| summary.kinds.deployments = Reading::Pending,
            |_, summary| summary.kinds.persistent_volume_claims = Reading::Pending,
            // The summary has them, and the list was made before.
            |list, _| list.unanswered = vec![kd_api::issues::IssueSource::Deployments],
        ];
        for edit in unread {
            assert_eq!(said(edit), "<span>Dans tout le cluster</span>");
            let open = nothing_open(edit);
            assert!(!open.contains("<svg") && !open.contains(calm), "{open}");
        }
        // What failed was not read: only what was is called well.
        let failed: Edit = |list, _| list.failed = vec![kd_api::issues::IssueSource::Nodes];
        assert!(!said(failed).contains(">Tout le reste va bien<"));
        // A cluster without Argo CD nor cert-manager (none is in its kinds) never answers for them.
        let without: Edit = |list, summary| {
            use kd_api::issues::IssueSource::{Applications, Certificates};
            list.unanswered = vec![Applications, Certificates];
            summary.kinds.applications = Reading::Pending;
            summary.kinds.certificates = Reading::Pending;
        };
        assert!(said(without).contains(">Tout le reste va bien<"));
        assert!(nothing_open(without).contains(calm));
    }

    /// Offline, nobody asks what the cluster serves: what the cache kept does not wait for it.
    #[test]
    fn what_the_cache_kept_does_not_wait_for_the_kinds_of_the_cluster() {
        let drawn = |kept: bool| {
            let mut fixture = read_view();
            std::sync::Arc::make_mut(&mut fixture.kinds).discovered_at = None;
            if kept {
                let at = kd_api::Freshness::Cache { at: fixture.now };
                let summary = fixture.data.overview_summary.as_mut().expect("a summary");
                summary.pods.freshness = at.clone();
                fixture.data.issues.as_mut().expect("the issues").pods = at;
            }
            page(fixture, fixture::issues_ui())
        };
        assert!(drawn(true).contains(">Tout le reste va bien<"));
        assert!(!drawn(false).contains(">Tout le reste va bien<"));
    }

    /// The Applications and the Certificates are waited for where the cluster serves them.
    #[test]
    fn nothing_is_called_well_before_the_add_ons_of_the_cluster_were_read() {
        use kd_api::overview::Reading;
        let drawn = |add_ons: bool, open: bool| {
            let mut fixture = read_view();
            if add_ons {
                fixture::serve_add_ons(&mut fixture);
            }
            let list = fixture.data.issues.as_mut().expect("the issues");
            if !open {
                list.open.clear();
                list.counts = Default::default();
            }
            let summary = fixture.data.overview_summary.as_mut().expect("a summary");
            summary.kinds.certificates = Reading::Pending;
            page(fixture, fixture::issues_ui())
        };
        for (add_ons, well) in [(false, true), (true, false)] {
            let html = drawn(add_ons, true);
            assert_eq!(html.contains(">Tout le reste va bien<"), well, "{add_ons}");
            let html = drawn(add_ons, false);
            let calm = html.contains("Rien ne requiert votre attention pour l&#39;instant");
            assert_eq!(calm, well, "{add_ons}");
        }
    }

    /// A source that was refused may hold problems: the strip does not say that all is well.
    #[test]
    fn what_could_not_be_read_is_not_called_well() {
        let mut dom = window(read_view());
        let strip = |html: &str| {
            let strip = html.split("<div class=\"hh\">").nth(1).expect("the strip");
            strip[..strip.find("</div>").expect("its end")].to_string()
        };
        let read = strip(&dioxus_ssr::render(&dom));
        assert!(read.contains("<svg") && read.contains(">Tout le reste va bien<"));
        let html = change(
            &mut dom,
            |list| list.unreadable = vec![kd_api::issues::IssueSource::Nodes],
            |_| {},
        );
        assert_eq!(
            strip(&html),
            "<span>Rien d&#39;autre dans ce qui a pu être lu</span>"
        );
    }

    /// The strip has the figures of the whole cluster: while a namespace or a search hides open
    /// problems, it does not say that the rest is well.
    #[test]
    fn the_strip_does_not_call_well_the_problems_that_are_hidden() {
        let strip = |html: &str| {
            let strip = html.split("<div class=\"hh\">").nth(1).expect("the strip");
            strip[..strip.find("</div>").expect("its end")].to_string()
        };
        let whole = "<span>Dans tout le cluster</span>";
        let mut dom = window(read_view());
        let html = change(
            &mut dom,
            |_| {},
            |ui| ui.namespace = NamespaceFilter::one("payments"),
        );
        assert_eq!(strip(&html), whole);
        let html = change(
            &mut dom,
            |_| {},
            |ui| {
                ui.namespace = NamespaceFilter::all();
                ui.issues.search = "spark".to_string();
            },
        );
        assert_eq!(strip(&html), whole);
        // Nothing open is hidden.
        let html = change(&mut dom, |_| {}, |ui| ui.issues.search.clear());
        assert!(strip(&html).contains(">Tout le reste va bien<"));
        // What could not be read comes first.
        let html = change(
            &mut dom,
            |list| list.unreadable = vec![kd_api::issues::IssueSource::Nodes],
            |ui| ui.namespace = NamespaceFilter::one("payments"),
        );
        assert!(strip(&html).contains("Rien d&#39;autre dans ce qui a pu être lu"));
    }

    /// A list without a problem is only all right when every source was read.
    #[test]
    fn an_empty_list_read_in_part_does_not_say_that_nothing_is_wrong() {
        let empty = |html: &str| {
            let empty = html.split("class=\"iempty\"").nth(1).expect("the words");
            empty[..empty.find("</p>").expect("its end")].to_string()
        };
        let mut dom = window(read_view());
        let nothing = |list: &mut IssueList| {
            list.open.clear();
            list.watching.clear();
            list.counts = Default::default();
        };
        let html = empty(&change(&mut dom, nothing, |_| {}));
        assert!(html.contains("<svg") && html.contains(">Rien ne requiert votre attention"));
        let refused = |list: &mut IssueList| {
            list.unreadable = vec![kd_api::issues::IssueSource::Nodes];
        };
        let html = empty(&change(&mut dom, refused, |_| {}));
        assert!(!html.contains("<svg"), "{html}");
        assert!(html.contains("dans ce qui a pu être lu"), "{html}");
        let html = empty(&change(
            &mut dom,
            |_| {},
            |ui| crate::issues::set_tab(ui, IssueTab::Watching, None),
        ));
        assert!(!html.contains("<svg"), "{html}");
    }

    /// An element of the page, `top` pixels down, which notes where it is scrolled to.
    struct Placed {
        top: f64,
        height: f64,
        scrolled: Rc<Cell<Option<f64>>>,
    }

    type Answer<T> = Pin<Box<dyn Future<Output = MountedResult<T>>>>;

    impl RenderedElementBacking for Placed {
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }

        fn get_client_rect(&self) -> Answer<PixelsRect> {
            let origin = Point2D::new(0.0, self.top);
            let rect = PixelsRect::new(origin, Size2D::new(600.0, self.height));
            Box::pin(async move { Ok(rect) })
        }

        fn get_scroll_offset(&self) -> Answer<PixelsVector2D> {
            Box::pin(async { Ok(PixelsVector2D::new(0.0, 900.0)) })
        }

        fn scroll(&self, to: PixelsVector2D, _behavior: ScrollBehavior) -> Answer<()> {
            self.scrolled.set(Some(to.y));
            Box::pin(async { Ok(()) })
        }
    }

    /// A page that opens on a problem mounts its rows before its filter row: the row stops
    /// under it all the same.
    #[test]
    fn a_problem_opened_from_another_page_stops_under_the_filter_row() {
        let scrolled = Rc::new(Cell::new(None));
        let mut dom = VirtualDom::new(|| rsx! {});
        dom.rebuild_in_place();
        dom.in_scope(ScopeId::APP, || {
            let placed = |top: f64, height: f64| {
                Rc::new(MountedData::new(Placed {
                    top,
                    height,
                    scrolled: Rc::clone(&scrolled),
                }))
            };
            let mut handles = crate::ui::Handles::new();
            handles.table.set(Some(placed(100.0, 400.0)));
            let mut rows = handles.issue_rows;
            rows.write()
                .insert("crash".to_string(), placed(-660.0, 60.0));
            crate::ui::reveal_issue(handles, "crash");
            handles.filter_row.set(Some(placed(100.0, 44.0)));
        });
        for _ in 0..4 {
            dom.mark_dirty(ScopeId::APP);
            let _ = dom.render_immediate_to_vec();
        }
        // The top of the row is 760 px above the one of the list, scrolled by 900.
        assert_eq!(scrolled.get(), Some(900.0 - 760.0 - 44.0));
    }

    /// The namespaces changed and no row of the list stays: the first issue takes the
    /// highlight, and the list, scrolled down, comes back to it. Its row is only mounted
    /// once it is drawn.
    #[test]
    fn the_issue_the_highlight_goes_to_is_scrolled_into_view() {
        let own = |issue: &Issue, namespace: &str| {
            issue.cause.key.namespace.as_deref() == Some(namespace)
        };
        // The namespaces picked by hand, then the one picked that left the cluster.
        for vanished in [false, true] {
            let mut fixture = fixture::issues_view();
            fixture.kinds = std::sync::Arc::new(kd_api::resources::KindList {
                namespaces: Some(vec!["payments".to_string()]),
                ..Default::default()
            });
            let source = Source::fixture(fixture);
            let context = AppContext {
                source: source.clone(),
                catalog: Catalog::french_utc(),
                preferences: None,
                initial: fixture::issues_ui(),
                downloads: None,
            };
            let mut dom = VirtualDom::new(App).with_root_context(context.clone());
            let _ = dom.rebuild_to_vec();
            let html = change(
                &mut dom,
                |_| {},
                |ui| ui.namespace = NamespaceFilter::one("analytics"),
            );
            assert!(highlighted(&html).0.contains("analytics/spark-worker"));

            let mut host: Signal<HostData> = dom.in_scope(ScopeId::APP, consume_context);
            let state: Signal<UiState> = dom.in_scope(ScopeId::APP, consume_context);
            let handles = dom.in_scope(ScopeId::APP, crate::ui::Handles::new);
            let scrolled = Rc::new(Cell::new(None));
            let placed = |top: f64, height: f64| {
                Rc::new(MountedData::new(Placed {
                    top,
                    height,
                    scrolled: Rc::clone(&scrolled),
                }))
            };
            let notify = std::sync::Arc::new(tokio::sync::Notify::new());
            dom.in_scope(ScopeId::APP, || {
                let mut table = handles.table;
                table.set(Some(placed(100.0, 400.0)));
                if vanished {
                    host.with_mut(|data| {
                        if let Some(list) = data.issues.as_mut() {
                            list.open.retain(|issue| !own(issue, "analytics"));
                        }
                        data.narrow_issues_again();
                    });
                    let mut pump = crate::ui::Pump {
                        state,
                        data: host,
                        revision: Signal::new(0),
                        handles,
                        preferences: None,
                        catalog: Catalog::french_utc(),
                        status: Default::default(),
                    };
                    let (source, notify) = (source.clone(), notify.clone());
                    notify.notify_one();
                    spawn(async move {
                        let _ = pump.step(&source, &notify).await;
                    });
                } else {
                    let view = View {
                        frame: source.frame(),
                        ui: state.peek().clone(),
                        data: host.peek().clone(),
                        host_data: host,
                        app: context.clone(),
                        state,
                        handles,
                        wash: Default::default(),
                    };
                    view.update(|ui| {
                        crate::lists::set_namespace(ui, NamespaceFilter::one("payments"))
                    });
                }
            });
            // The page draws the rows after the change, over what they show.
            dom.in_scope(ScopeId::APP, || {
                let mut rows = handles.issue_rows;
                for issue in fixture::issue_list().open {
                    let key = issue.id.as_str().to_string();
                    rows.write().insert(key, placed(-760.0, 60.0));
                }
            });
            dom.mark_dirty(ScopeId::APP);
            let _ = dom.render_immediate_to_vec();
            let html = dioxus_ssr::render(&dom);
            assert!(!highlighted(&html).0.contains("spark-worker"));
            assert_eq!(scrolled.get(), Some(40.0), "vanished: {vanished}");
        }
    }
}
