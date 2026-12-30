//! The two tabs of an Argo CD Application and their short form in its Overview, then what
//! the popup of its way back adds to the popup of one object ([`super::protected`]). The
//! state, the rows and the keys are in [`crate::argo_tabs`].
//!
//! "Ressources": everything its source declares, the ones to look at first, each a click
//! away from its own detail. "Historique": what it deployed, the newest first, the version
//! chosen at the right with "Revenir à cette version…". What the reader must know before
//! reading the rows is one line over them: another cluster, a health Argo CD does not
//! write, a sync that would undo any way back.

use dioxus::html::geometry::PixelsVector2D;
use dioxus::prelude::*;
use kd_api::application::{ApplicationDepth, ApplicationRollback, DeployedVersion, VersionSource};
use kd_api::detail::{DetailSummary, DetailTab, DetailView};
use kd_api::protected::{ConfirmationRequest, ProtectedAction};
use kd_api::rows::Severity;
use kd_api::view::SortColumn;
use kd_api::{Code, ObjectKey, Params};
use kd_catalog::application::keys;
use kd_catalog::group::keys as group_keys;
use kd_catalog::keys as text;
use kd_catalog::rollout::keys as rollout;

use super::operate::short_commit;
use super::protected::{guarded_class, reason_text};
use super::{View, icons};
use crate::argo_tabs::{
    self as tabs, ArgoTabs, Drawn, FEW_RESOURCES, FEW_VERSIONS, List, Named, ROW, Row,
};
use crate::keys::{Effect, FocusTarget, select_tab};
use crate::logs::line_window;
use crate::protected::ActionKind;
use crate::state::{DetailUi, UiState};
use crate::text::display_safe;

/// The id of the line under "Revenir à cette version…": it describes the button.
const BACK_NOTE_ID: &str = "argo-back-note";

/// Most sources of a version the popup writes; the rest is counted.
const SOURCES: usize = 3;

/// A value the popup waits for.
const WAITED: &str = "…";

/// What `detail` deploys and deployed, when it is an Application the host read.
pub fn depth(detail: &DetailView) -> Option<&ApplicationDepth> {
    match &detail.summary {
        DetailSummary::Resource(summary) => summary.application.as_deref(),
        _ => None,
    }
}

/// The count of the items of `tab`, for its button. None: a tab without one.
pub(super) fn count(view: &View, detail: &DetailView, tab: DetailTab) -> Option<usize> {
    match tab {
        DetailTab::Analyses => return super::argo_rollout::count(view, detail),
        DetailTab::Applications => return super::application_set::count(detail),
        _ => {}
    }
    let depth = depth(detail)?;
    match tab {
        DetailTab::Resources => Some(depth.resource_count()),
        DetailTab::History => Some(depth.version_count()),
        _ => None,
    }
}

/// Tells the reducer what the tab on screen shows ([`Drawn`]), before a key is applied.
pub(super) fn note(view: &View, ui: &mut UiState) {
    let Some(state) = ui.detail.as_mut() else {
        return;
    };
    let Some(detail) = super::detail::shown_detail(view, state) else {
        return;
    };
    match state.tab {
        DetailTab::Analyses => {
            state.argo.drawn = Drawn::Runs(super::argo_rollout::names(view, detail));
            return;
        }
        DetailTab::Applications => {
            state.argo.drawn = Drawn::Made(super::application_set::rows(detail));
            return;
        }
        _ => {}
    }
    let Some(depth) = depth(detail) else {
        return;
    };
    state.argo.drawn = match state.tab {
        DetailTab::Resources => Drawn::Resources(
            tabs::shown(&all_rows(view, depth), &state.argo)
                .iter()
                .map(|row| (Named::of(row.resource), row.resource.key.clone()))
                .collect(),
        ),
        DetailTab::History => Drawn::Versions(
            depth
                .versions
                .iter()
                .map(|version| (version.id, blocked(view, &state.key, depth, version)))
                .collect(),
        ),
        _ => Drawn::Nothing,
    };
}

/// Every resource, with the state the app read itself where Argo CD writes none, in the word
/// of the page of the object.
fn all_rows<'a>(view: &View, depth: &'a ApplicationDepth) -> Vec<Row<'a>> {
    let mut seen = tabs::seen(depth, &view.app.source.palette());
    for (state, _) in seen.values_mut() {
        *state = super::why::state_word(view.catalog(), state);
    }
    tabs::rows(depth, &seen)
}

/// Why `version` cannot come back: Argo CD refuses it, else the gate of a rollback.
fn blocked(
    view: &View,
    key: &ObjectKey,
    depth: &ApplicationDepth,
    version: &DeployedVersion,
) -> Option<(Code, Params)> {
    tabs::refusal(depth, version)
        .map(|code| (code, Params::new()))
        .or_else(|| {
            crate::protected::write_block(
                &view.frame,
                &view.data.protected,
                key,
                ActionKind::Rollback,
            )
        })
}

fn safe(value: &str) -> String {
    display_safe(value).into_owned()
}

/// A revision as a row shows it: the start of a commit, a chart version whole. With the
/// whole commit, for its tooltip.
fn short_revision(revision: &str) -> (String, Option<String>) {
    let whole = safe(revision);
    match short_commit(&whole) {
        Some(short) => (short, Some(whole)),
        None => (whole, None),
    }
}

/// The revision of `version` in a row: the one of its first source and "and 1 more" for the
/// others, all of them whole in its tooltip.
fn revision_of(view: &View, version: &DeployedVersion) -> Element {
    let (short, more, whole) = revision_parts(view, version);
    rsx! {
        code { title: whole.as_deref(), "{short}" }
        if let Some(more) = more {
            span { class: "ag-more", title: whole.as_deref(), "{more}" }
        }
    }
}

/// The short revision, the words for the other sources, the whole ones.
fn revision_parts(
    view: &View,
    version: &DeployedVersion,
) -> (String, Option<String>, Option<String>) {
    let catalog = view.catalog();
    let first = version
        .sources
        .iter()
        .find_map(|source| source.revision.as_deref());
    let Some(first) = first else {
        return (catalog.text(text::TABLE_CELL_EMPTY), None, None);
    };
    let (short, whole) = short_revision(first);
    let others = version.sources.len().saturating_sub(1);
    if others == 0 {
        return (short, None, whole);
    }
    let count = catalog.count(u64::try_from(others).unwrap_or(u64::MAX));
    let more = catalog.text_with(group_keys::MORE, &[("count", &count)]);
    let all: Vec<String> = version
        .sources
        .iter()
        .filter_map(|source| source.revision.as_deref())
        .map(safe)
        .collect();
    (short, Some(more), Some(all.join("\n")))
}

/// Who started the sync of `version`. None: Argo CD did not write it.
fn started_by(view: &View, version: &DeployedVersion) -> Option<String> {
    if version.automated {
        return Some(view.catalog().text(keys::AUTOMATIC));
    }
    version.by.as_deref().map(safe)
}

/// How long the sync of `version` took.
fn took(view: &View, version: &DeployedVersion) -> Option<String> {
    version.took_ms.map(|took| view.catalog().age(0, took))
}

/// The class of a dot, or of a state, by how it goes. Nothing for one that goes well and
/// for one nobody knows.
pub(super) fn tone(severity: Severity) -> &'static str {
    match severity {
        Severity::Failing => "crit",
        Severity::Warning => "warn",
        Severity::Progressing => "prog",
        Severity::Healthy | Severity::Unknown => "",
    }
}

/// The tone of a sync status.
fn sync_tone(sync: &str) -> &'static str {
    if sync == "OutOfSync" { "warn" } else { "" }
}

/// A line over the rows: what it is, in bold, then what it means.
pub(super) fn say(lead: String, rest: &str, warns: bool) -> Element {
    rsx! {
        p { class: if warns { "ag-say warn" } else { "ag-say" }, role: "note",
            if !lead.is_empty() {
                b { "{lead}" }
                " "
            }
            "{rest}"
        }
    }
}

/// The place of the rows when there is none.
pub(super) fn nothing(line: String) -> Element {
    rsx! {
        div { class: "ag-state", role: "status", "{line}" }
    }
}

/// The scrolled rows of `list`: `spacers` are the heights of those not drawn. Another
/// `id` starts at its own scroll.
pub(super) fn scroller(
    view: &View,
    list: List,
    id: &str,
    top: f64,
    spacers: (f64, f64),
    rows: Vec<Element>,
) -> Element {
    let mut handle = view.handles.argo_scroll;
    let scroll_view = view.clone();
    let resize_view = view.clone();
    let (above, below) = spacers;
    rsx! {
        div {
            key: "{id}",
            class: "ag-rows",
            role: "rowgroup",
            onmounted: move |event| {
                let element = event.data();
                handle.set(Some(element.clone()));
                spawn(async move {
                    let _ = element
                        .scroll(PixelsVector2D::new(0.0, top), ScrollBehavior::Instant)
                        .await;
                });
            },
            onscroll: move |event| {
                let top = event.scroll_top();
                scroll_view
                    .update(move |ui| {
                        tabs::scrolled(ui, list, top);
                        Vec::new()
                    })
            },
            onresize: move |event| {
                // The resize listener of the window root must not get it.
                event.stop_propagation();
                if let Ok(size) = event.get_content_box_size() && size.height > 0.0 {
                    resize_view
                        .update(move |ui| {
                            tabs::measured(ui, list, size.height);
                            Vec::new()
                        })
                }
            },
            div { height: "{above}px" }
            {rows.into_iter()}
            div { height: "{below}px" }
        }
    }
}

// ------------------------------------------------------------------ what it deploys

/// The tab of what the Application deploys.
pub(super) fn resources(view: &View, state: &DetailUi, detail: &DetailView) -> Element {
    let Some(depth) = depth(detail) else {
        return rsx! {};
    };
    let catalog = view.catalog();
    let all = all_rows(view, depth);
    let watched = all.iter().filter(|row| row.to_watch()).count();
    let shown = tabs::shown(&all, &state.argo);
    let other = depth.other_cluster.as_ref().map(|cluster| {
        say(
            catalog.text_with(keys::OTHER_CLUSTER, &[("cluster", &safe(cluster))]),
            &catalog.text(keys::OTHER_CLUSTER_WHY),
            false,
        )
    });
    let elsewhere = (!depth.health_written && !depth.resources.is_empty()).then(|| {
        let means = match depth.other_cluster {
            Some(_) => keys::HEALTH_UNKNOWN,
            None => keys::HEALTH_SEEN,
        };
        say(
            catalog.text(keys::HEALTH_ELSEWHERE),
            &catalog.text(means),
            false,
        )
    });
    let body = if all.is_empty() {
        nothing(catalog.text(keys::NO_RESOURCES))
    } else if shown.is_empty() && state.argo.filter.trim().is_empty() {
        nothing(catalog.text(keys::NOTHING_TO_WATCH))
    } else if shown.is_empty() {
        nothing(catalog.text(keys::NO_MATCH))
    } else {
        resource_table(view, &state.argo, depth, &shown)
    };
    let declared = catalog.text(keys::DECLARED);
    let not_shown = (depth.more_resources > 0)
        .then(|| catalog.text_count(keys::NOT_SHOWN, u64::from(depth.more_resources), &[]));
    rsx! {
        div { class: "ag",
            {resource_bar(view, &state.argo, depth, watched)}
            if let Some(other) = other {
                {other}
            }
            if let Some(elsewhere) = elsewhere {
                {elsewhere}
            }
            {body}
            div { class: "ag-foot",
                span { title: "{declared}", "{declared}" }
                if let Some(not_shown) = not_shown {
                    span { class: "more", "{not_shown}" }
                }
            }
        }
    }
}

/// The bar: every resource or the ones to look at, the filter, when Argo CD compared last.
fn resource_bar(view: &View, argo: &ArgoTabs, depth: &ApplicationDepth, watched: usize) -> Element {
    let catalog = view.catalog();
    let label = catalog.detail_tab(DetailTab::Resources);
    let choices: Vec<Element> = [
        (false, keys::ALL, depth.resource_count()),
        (true, keys::WATCH, watched),
    ]
    .into_iter()
    .map(|(watch, name, count)| {
        let name = catalog.text(name);
        let count = catalog.count(u64::try_from(count).unwrap_or(u64::MAX));
        let on = argo.watch == watch;
        let choose_view = view.clone();
        rsx! {
            button {
                key: "{watch}",
                class: if on { "on" } else { "" },
                r#type: "button",
                "aria-pressed": if on { "true" } else { "false" },
                onclick: move |_| {
                    choose_view
                        .update(move |ui| {
                            tabs::show_watch(ui, watch);
                            vec![Effect::Focus(FocusTarget::Detail)]
                        })
                },
                "{name} "
                span { class: "n", "{count}" }
            }
        }
    })
    .collect();
    let compared = depth.compared_at.map(|at| {
        let age = catalog.age(at, view.frame.now);
        (
            catalog.text_with(keys::COMPARED, &[("age", &age)]),
            catalog.date_time(at, view.frame.now),
        )
    });
    rsx! {
        div { class: "ag-bar",
            div { class: "segm", role: "group", "aria-label": "{label}", {choices.into_iter()} }
            {filter_field(view, argo)}
            if let Some((compared, when)) = compared {
                span { class: "ago", title: "{when}", "{compared}" }
            }
        }
    }
}

/// The filter, in the shape of the one of a list.
fn filter_field(view: &View, argo: &ArgoTabs) -> Element {
    let placeholder = view.catalog().text(keys::FILTER);
    let class = if argo.filter_focused {
        "finput focus"
    } else {
        "finput"
    };
    let typed = argo.filter.clone();
    let mut handle = view.handles.argo_filter;
    let input_view = view.clone();
    let focus_view = view.clone();
    let blur_view = view.clone();
    let focused = |view: &View, focused: bool| {
        view.update(move |ui| {
            tabs::filter_focused(ui, focused);
            Vec::new()
        });
    };
    rsx! {
        label { class: class,
            {icons::search(14)}
            input {
                r#type: "text",
                value: "{typed}",
                placeholder: "{placeholder}",
                "aria-label": "{placeholder}",
                spellcheck: "false",
                autocomplete: "off",
                autocapitalize: "off",
                onmounted: move |event| handle.set(Some(event.data())),
                oninput: move |event| {
                    let text = event.value();
                    input_view
                        .update(move |ui| {
                            tabs::filter_typed(ui, text);
                            Vec::new()
                        })
                },
                onfocus: move |_| focused(&focus_view, true),
                onblur: move |_| focused(&blur_view, false),
            }
            span { class: "kbd", "/" }
        }
    }
}

/// The resources that match, the ones in view only.
fn resource_table(
    view: &View,
    argo: &ArgoTabs,
    depth: &ApplicationDepth,
    shown: &[Row<'_>],
) -> Element {
    let catalog = view.catalog();
    let at = argo.at(List::Resources);
    let window = line_window(shown.len(), at.top, at.height, ROW);
    let cursor = tabs::cursor(shown, argo.resource.as_ref());
    let rows: Vec<Element> = shown
        .iter()
        .enumerate()
        .skip(window.start)
        .take(window.len)
        .map(|(index, row)| resource_row(view, index, row, cursor == Some(index)))
        .collect();
    // Without the health of Argo CD, the column holds the state of the object itself.
    let state = if depth.health_written {
        catalog.text(keys::HEALTH)
    } else {
        catalog.column(SortColumn::State)
    };
    let names = [
        catalog.column(SortColumn::Name),
        catalog.text(keys::KIND),
        catalog.column(SortColumn::Namespace),
        catalog.text(keys::SYNC),
        catalog.text(keys::MESSAGE),
    ];
    let label = catalog.detail_tab(DetailTab::Resources);
    let count = shown.len() + 1;
    // Other rows start at their top, whatever the scroll of the ones before.
    let id = format!("{}-{}", argo.watch, argo.filter);
    rsx! {
        div {
            class: "ag-table",
            role: "grid",
            "aria-label": "{label}",
            "aria-rowcount": "{count}",
            div { class: "ag-grid ag-head", role: "row",
                span { role: "columnheader", "{names[0]}" }
                span { role: "columnheader", "{names[1]}" }
                span { class: "ns", role: "columnheader", "{names[2]}" }
                span { role: "columnheader", "{names[3]}" }
                span { role: "columnheader", "{state}" }
                span { class: "msg", role: "columnheader", "{names[4]}" }
            }
            {
                scroller(
                    view,
                    List::Resources,
                    &id,
                    at.top,
                    (window.top_spacer(), window.bottom_spacer()),
                    rows,
                )
            }
        }
    }
}

/// What there is to say of a resource: it is no longer in the source, the message of its
/// health, or that it runs during a sync.
fn message(view: &View, row: &Row<'_>) -> String {
    let catalog = view.catalog();
    let resource = row.resource;
    let health = resource.message.as_deref().map(safe);
    [
        resource.dropped.then(|| catalog.text(keys::DROPPED)),
        health.or_else(|| row.missing().then(|| catalog.text(keys::MISSING))),
        resource.hook.then(|| catalog.text(keys::HOOK)),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ")
}

fn resource_row(view: &View, index: usize, row: &Row<'_>, selected: bool) -> Element {
    let resource = row.resource;
    let empty = view.catalog().text(text::TABLE_CELL_EMPTY);
    let name = safe(&resource.name);
    let kind = safe(&resource.kind);
    let kind_title = if resource.group.is_empty() {
        kind.clone()
    } else {
        format!("{kind} · {}", safe(&resource.group))
    };
    let namespace = resource
        .namespace
        .as_deref()
        .map_or_else(|| empty.clone(), safe);
    let sync = resource.sync.as_deref();
    let sync_class = sync.map_or("dim", sync_tone);
    let sync = sync.map_or_else(|| empty.clone(), safe);
    let state_class = match row.state {
        Some(_) => tone(row.state_severity),
        None => "dim",
    };
    let state = row.state.as_deref().map_or(empty, safe);
    let message = message(view, row);
    let dot = tone(row.severity);
    let class = match (selected, resource.key.is_some()) {
        (true, true) => "row ag-grid sel",
        (true, false) => "row ag-grid still sel",
        (false, true) => "row ag-grid",
        (false, false) => "row ag-grid still",
    };
    let key = resource.key.clone();
    let open_view = view.clone();
    let rowindex = index + 2;
    rsx! {
        div {
            key: "{index}",
            class: class,
            role: "row",
            "aria-rowindex": "{rowindex}",
            "aria-selected": if selected { "true" } else { "false" },
            onclick: move |_| {
                if let Some(key) = key.clone() {
                    super::badges::open_in_drawer(&open_view, key);
                }
            },
            span { class: "nm", role: "gridcell", title: "{name}",
                i { class: dot, "aria-hidden": "true" }
                b { "{name}" }
            }
            span { role: "gridcell", title: "{kind_title}", "{kind}" }
            span { class: "ns", role: "gridcell", title: "{namespace}", "{namespace}" }
            span { class: sync_class, role: "gridcell", "{sync}" }
            span { class: state_class, role: "gridcell", title: "{state}", "{state}" }
            span { class: "msg", role: "gridcell", title: "{message}", "{message}" }
        }
    }
}

// ------------------------------------------------------------------ what it deployed

/// The tab of what the Application deployed.
pub(super) fn history(view: &View, state: &DetailUi, detail: &DetailView) -> Element {
    let Some(depth) = depth(detail) else {
        return rsx! {};
    };
    let catalog = view.catalog();
    let kept = catalog.text_count(keys::KEPT, u64::from(depth.kept), &[]);
    let auto = depth.auto_sync.then(|| {
        say(
            catalog.text(keys::AUTO),
            &catalog.text(keys::AUTO_WHY),
            true,
        )
    });
    let body = match tabs::chosen(depth, state.argo.version) {
        None => nothing(catalog.text(keys::NO_VERSIONS)),
        Some(chosen) => rsx! {
            div { class: "ag-cols",
                {version_table(view, &state.argo, depth, chosen.id)}
                {version_panel(view, &state.key, depth, chosen)}
            }
        },
    };
    rsx! {
        div { class: "ag",
            if let Some(auto) = auto {
                {auto}
            }
            {body}
            div { class: "ag-foot",
                span { title: "{kept}", "{kept}" }
            }
        }
    }
}

/// The versions, the ones in view only.
fn version_table(view: &View, argo: &ArgoTabs, depth: &ApplicationDepth, chosen: u64) -> Element {
    let catalog = view.catalog();
    let at = argo.at(List::Versions);
    let window = line_window(depth.versions.len(), at.top, at.height, ROW);
    let rows: Vec<Element> = depth
        .versions
        .iter()
        .enumerate()
        .skip(window.start)
        .take(window.len)
        .map(|(index, version)| version_row(view, index, version, version.id == chosen))
        .collect();
    let names = [
        keys::NUMBER,
        keys::REVISION,
        keys::DEPLOYED,
        keys::BY,
        keys::TOOK,
    ]
    .map(|key| catalog.text(key));
    let label = catalog.detail_tab(DetailTab::History);
    let count = depth.versions.len() + 1;
    rsx! {
        div {
            class: "ag-table",
            role: "grid",
            "aria-label": "{label}",
            "aria-rowcount": "{count}",
            div { class: "ag-hist ag-head", role: "row",
                span { role: "columnheader", "{names[0]}" }
                span { role: "columnheader", "{names[1]}" }
                span { role: "columnheader", "{names[2]}" }
                span { class: "by", role: "columnheader", "{names[3]}" }
                span { class: "num", role: "columnheader", "{names[4]}" }
            }
            {
                scroller(
                    view,
                    List::Versions,
                    "versions",
                    at.top,
                    (window.top_spacer(), window.bottom_spacer()),
                    rows,
                )
            }
        }
    }
}

fn version_row(view: &View, index: usize, version: &DeployedVersion, selected: bool) -> Element {
    let catalog = view.catalog();
    let id = version.id;
    let empty = catalog.text(text::TABLE_CELL_EMPTY);
    let revision = revision_of(view, version);
    let here = version.current.then(|| catalog.text(keys::IN_PLACE));
    let when = catalog.date_time(version.deployed_at, view.frame.now);
    let age = catalog.age(version.deployed_at, view.frame.now);
    let by = started_by(view, version).unwrap_or_else(|| empty.clone());
    let took = took(view, version).unwrap_or(empty);
    let choose_view = view.clone();
    let rowindex = index + 2;
    rsx! {
        div {
            key: "{id}",
            class: if selected { "row ag-hist sel" } else { "row ag-hist" },
            role: "row",
            "aria-rowindex": "{rowindex}",
            "aria-selected": if selected { "true" } else { "false" },
            onclick: move |_| {
                choose_view
                    .update(move |ui| {
                        tabs::choose(ui, id);
                        Vec::new()
                    })
            },
            span { role: "gridcell", "{id}" }
            span { class: "rev", role: "gridcell",
                {revision}
                if let Some(here) = here {
                    span { class: "ag-here", "{here}" }
                }
            }
            span { role: "gridcell", title: "{age}", "{when}" }
            span { class: "by", role: "gridcell", title: "{by}", "{by}" }
            span { class: "num", role: "gridcell", "{took}" }
        }
    }
}

/// One line of the version chosen.
struct Line {
    label: String,
    value: String,
    mono: bool,
}

/// What a source of a version is, without its settings.
fn source_lines(view: &View, source: &VersionSource) -> Vec<Line> {
    let catalog = view.catalog();
    [
        (keys::REVISION, source.revision.as_deref()),
        (keys::REPOSITORY, Some(source.repository.as_str())),
        (keys::PATH, source.path.as_deref()),
        (keys::CHART, source.chart.as_deref()),
        (keys::ASKED, source.target.as_deref()),
    ]
    .into_iter()
    .filter_map(|(label, value)| {
        value.filter(|value| !value.is_empty()).map(|value| Line {
            label: catalog.text(label),
            value: safe(value),
            mono: true,
        })
    })
    .collect()
}

/// That a source kept the settings of its tool, never what they are.
fn settings_line(view: &View, source: &VersionSource) -> Option<Line> {
    let catalog = view.catalog();
    source.settings.as_deref().map(|tool| Line {
        label: catalog.text(keys::SETTINGS),
        value: catalog.text_with(keys::SETTINGS_KEPT, &[("tool", &safe(tool))]),
        mono: false,
    })
}

fn line_list(lines: Vec<Line>) -> Element {
    rsx! {
        dl { class: "okv",
            for (index , line) in lines.into_iter().enumerate() {
                div { key: "{index}", class: "okv-row",
                    dt { title: "{line.label}", "{line.label}" }
                    dd { class: if line.mono { "mono selectable" } else { "" }, "{line.value}" }
                }
            }
        }
    }
}

/// The version chosen: when it was deployed, its sources, who started it, then
/// "Revenir à cette version…" and what to know of it.
fn version_panel(
    view: &View,
    key: &ObjectKey,
    depth: &ApplicationDepth,
    version: &DeployedVersion,
) -> Element {
    let catalog = view.catalog();
    let id = version.id;
    let number = id.to_string();
    let title = catalog.text_with(keys::VERSION, &[("version", &number)]);
    let deployed = catalog.text_with(
        keys::DEPLOYED_ON,
        &[
            (
                "date",
                &catalog.date_time(version.deployed_at, view.frame.now),
            ),
            ("age", &catalog.age(version.deployed_at, view.frame.now)),
        ],
    );
    let sync = [
        (keys::BY, started_by(view, version)),
        (keys::TOOK, took(view, version)),
    ]
    .into_iter()
    .filter_map(|(label, value)| {
        value.map(|value| Line {
            label: catalog.text(label),
            value,
            mono: false,
        })
    });
    // One source: one list. Several: who and how long first, then each under its title.
    let lists: Vec<(Option<String>, Vec<Line>)> = match version.sources.as_slice() {
        [source] => {
            let mut lines = source_lines(view, source);
            lines.extend(sync);
            lines.extend(settings_line(view, source));
            vec![(None, lines)]
        }
        sources => std::iter::once((None, sync.collect()))
            .chain(sources.iter().enumerate().map(|(index, source)| {
                let number = (index + 1).to_string();
                let mut lines = source_lines(view, source);
                lines.extend(settings_line(view, source));
                (
                    Some(catalog.text_with(keys::SOURCE_NUMBER, &[("number", &number)])),
                    lines,
                )
            }))
            .collect(),
    };
    let blocked = blocked(view, key, depth, version);
    let note = match &blocked {
        None => catalog.text(keys::BACK_NOTE),
        Some((Code::WriteRevisionCurrent, _)) => catalog.text(keys::BACK_CURRENT),
        Some((Code::WriteAutoSync, _)) => catalog.text(keys::BACK_AUTO),
        Some((Code::WriteRevisionNoSource, _)) => catalog.text(keys::BACK_NO_SOURCE),
        Some((code, params)) => reason_text(view, *code, params),
    };
    let back = (!version.current).then(|| back_button(view, key, id, blocked.is_some(), &note));
    rsx! {
        section { class: "ag-one", "aria-label": "{title}",
            h3 { "{title}" }
            p { class: "sub", "{deployed}" }
            for (index , (title , lines)) in lists.into_iter().enumerate() {
                div { key: "{index}", class: "src",
                    if let Some(title) = title {
                        h4 { "{title}" }
                    }
                    {line_list(lines)}
                }
            }
            if let Some(back) = back {
                {back}
            }
            p { id: BACK_NOTE_ID, class: "ag-note", "{note}" }
        }
    }
}

/// "Revenir à cette version…": it only asks the host for its popup.
fn back_button(view: &View, key: &ObjectKey, id: u64, disabled: bool, note: &str) -> Element {
    let catalog = view.catalog();
    let label = catalog.text(rollout::TO_VERSION);
    let spoken = catalog.text_with(rollout::TO_REVISION, &[("revision", &id.to_string())]);
    let class = guarded_class(view, "btn primary");
    let reason = disabled.then(|| note.to_string());
    let click_view = view.clone();
    let key = key.clone();
    rsx! {
        div { class: "go",
            span { class: "dact", title: reason,
                button {
                    class: "{class}",
                    r#type: "button",
                    "aria-disabled": if disabled { "true" },
                    "aria-label": "{spoken}",
                    "aria-describedby": BACK_NOTE_ID,
                    onclick: move |_| {
                        if disabled {
                            return;
                        }
                        let command = tabs::request_click(&click_view.state.peek(), &key, id);
                        if let Some(command) = command {
                            super::protected::send(&click_view.app.source, &click_view.frame, command);
                        }
                    },
                    {icons::undo(14)}
                    "{label}"
                }
            }
        }
    }
}

// ------------------------------------------------------------------ in the Overview

/// A link at the right of a title of the Overview, to a tab.
pub(super) fn tab_link(view: &View, label: String, tab: DetailTab) -> Element {
    let link_view = view.clone();
    rsx! {
        button {
            class: "lnk",
            r#type: "button",
            onclick: move |_| {
                link_view
                    .update(move |ui| {
                        let table = ui.active_table();
                        let mut effects = select_tab(ui, table, tab);
                        effects.push(Effect::Focus(FocusTarget::Detail));
                        effects
                    })
            },
            "{label}"
        }
    }
}

/// "Ressources à regarder": the first ones that drift, fail or move. None when nothing
/// does, as far as Argo CD and the app say.
pub(super) fn watch_section(view: &View, depth: &ApplicationDepth) -> Option<Element> {
    let all = all_rows(view, depth);
    let rows: Vec<Element> = all
        .iter()
        .take_while(|row| row.to_watch())
        .take(FEW_RESOURCES)
        .enumerate()
        .map(|(index, row)| watch_row(view, index, row))
        .collect();
    if rows.is_empty() {
        return None;
    }
    let catalog = view.catalog();
    let count = catalog.count(u64::try_from(depth.resource_count()).unwrap_or(u64::MAX));
    let link = tab_link(
        view,
        catalog.text_with(keys::ALL_LINK, &[("count", &count)]),
        DetailTab::Resources,
    );
    Some(super::detail::section(
        catalog.text(keys::WATCH_TITLE),
        Some(link),
        rsx! {
            div { class: "ag-few", {rows.into_iter()} }
        },
    ))
}

fn watch_row(view: &View, index: usize, row: &Row<'_>) -> Element {
    let name = safe(&row.resource.name);
    let kind = safe(&row.resource.kind);
    let message = message(view, row);
    let dot = tone(row.severity);
    // Only what is wrong: "OutOfSync", then the state.
    let sync = row
        .resource
        .sync
        .as_deref()
        .filter(|sync| !sync_tone(sync).is_empty())
        .map(|sync| (sync_tone(sync), safe(sync)));
    let state = row
        .state
        .as_deref()
        .filter(|_| !tone(row.state_severity).is_empty())
        .map(|state| (tone(row.state_severity), safe(state)));
    let both = sync.is_some() && state.is_some();
    let open = row.resource.key.clone().map(|key| (view.clone(), key));
    rsx! {
        div { key: "{index}", class: "ag-few-row", title: "{message}",
            span { class: "nm",
                i { class: dot, "aria-hidden": "true" }
                if let Some((open_view, key)) = open {
                    button {
                        class: "rlink",
                        r#type: "button",
                        onclick: move |_| super::badges::open_in_drawer(&open_view, key.clone()),
                        "{name}"
                    }
                } else {
                    b { "{name}" }
                }
            }
            span { class: "kd", "{kind}" }
            span { class: "s",
                if let Some((class, sync)) = sync {
                    span { class: class, "{sync}" }
                }
                if both {
                    " · "
                }
                if let Some((class, state)) = state {
                    span { class: class, "{state}" }
                }
            }
        }
    }
}

/// "Dernières versions": the newest ones. None while there is none.
pub(super) fn versions_section(view: &View, detail: &DetailView) -> Option<Element> {
    let depth = depth(detail)?;
    if depth.versions.is_empty() {
        return None;
    }
    let catalog = view.catalog();
    let rows: Vec<Element> = depth
        .versions
        .iter()
        .take(FEW_VERSIONS)
        .map(|version| {
            let id = version.id;
            let revision = revision_of(view, version);
            let here = version.current.then(|| catalog.text(keys::IN_PLACE));
            let when = catalog.date_time(version.deployed_at, view.frame.now);
            let age = catalog.age(version.deployed_at, view.frame.now);
            rsx! {
                div { key: "{id}", class: "rel ag-ver",
                    span { class: "kd", "{id}" }
                    {revision}
                    if let Some(here) = here {
                        span { class: "ag-here", "{here}" }
                    }
                    span { class: "rst st", title: "{age}", "{when}" }
                }
            }
        })
        .collect();
    let count = catalog.count(u64::try_from(depth.version_count()).unwrap_or(u64::MAX));
    let link = tab_link(
        view,
        catalog.text_with(keys::HISTORY_LINK, &[("count", &count)]),
        DetailTab::History,
    );
    Some(super::detail::section(
        catalog.text(keys::LAST_VERSIONS),
        Some(link),
        rsx! {
            div { class: "rels", {rows.into_iter()} }
        },
    ))
}

// ------------------------------------------------------------------ the popup

/// What the popup of a way back says, once the host read it. None for another action.
fn facts(request: &ConfirmationRequest) -> Option<(u64, Option<&ApplicationRollback>)> {
    match &request.action {
        ProtectedAction::RollBackApplication { version, .. } => Some((
            *version,
            request
                .write
                .as_ref()
                .and_then(|write| write.application.as_deref()),
        )),
        _ => None,
    }
}

/// A source of the recap: its revision, its repository, then its path or its chart, `None`
/// when it has neither.
struct SourceRows {
    revision: Change,
    repository: String,
    place: Option<Place>,
}

/// The path or the chart of a source: the same in both versions, or what it becomes.
enum Place {
    Same { label: String, value: String },
    Moved(Change),
}

/// The path of `source`, or its chart, against the one of `running`, the same source in the
/// version that runs.
fn place_of(
    view: &View,
    source: &VersionSource,
    running: Option<&VersionSource>,
    empty: &str,
) -> Option<Place> {
    let filled = |value: &Option<String>| value.clone().filter(|value| !value.is_empty());
    let (label, after, before) = if filled(&source.chart).is_some() {
        let before = running.and_then(|running| filled(&running.chart));
        (keys::CHART, filled(&source.chart), before)
    } else {
        let before = running.and_then(|running| filled(&running.path));
        (keys::PATH, filled(&source.path), before)
    };
    let label = view.catalog().text(label);
    let shown = |value: Option<&str>| value.map_or_else(|| empty.to_string(), safe);
    match (before, after) {
        (None, None) => None,
        (before, Some(value)) if before.as_ref() == Some(&value) => Some(Place::Same {
            label,
            value: safe(&value),
        }),
        (before, after) => Some(Place::Moved(Change {
            label,
            before: shown(before.as_deref()),
            after: shown(after.as_deref()),
            when: None,
        })),
    }
}

/// A row "before → after" of the recap: its label, its values, and when the version was
/// deployed (in short, then whole).
struct Change {
    label: String,
    before: String,
    after: String,
    when: Option<(String, String)>,
}

/// The rows of the recap of a way back: the versions, then the revision, the repository and the
/// path (or the chart) of each source. They are there while the host reads them, so that nothing
/// moves when they come. Nothing for another action.
pub(super) fn recap_rows(view: &View, request: &ConfirmationRequest) -> Element {
    let Some((asked, facts)) = facts(request) else {
        return rsx! {};
    };
    let catalog = view.catalog();
    let empty = catalog.text(text::TABLE_CELL_EMPTY);
    let source_label = catalog.text(kd_catalog::operate::keys::SYNC_SOURCE);
    let versions = Change {
        label: catalog.text(rollout::VERSION),
        before: facts.map_or_else(|| WAITED.to_string(), |facts| facts.from.id.to_string()),
        after: asked.to_string(),
        when: facts.map(|facts| {
            (
                catalog.age(facts.to.deployed_at, view.frame.now),
                catalog.date_time(facts.to.deployed_at, view.frame.now),
            )
        }),
    };
    let revision = |source: Option<&VersionSource>| {
        source
            .and_then(|source| source.revision.as_deref())
            .map_or_else(|| empty.clone(), |revision| short_revision(revision).0)
    };
    let sources: Vec<SourceRows> = match facts {
        Some(facts) => facts
            .to
            .sources
            .iter()
            .take(SOURCES)
            .enumerate()
            .map(|(index, source)| {
                // The same place in the version that runs, when it is the same repository.
                let running = facts.from.sources.get(index);
                let running = running.filter(|from| from.repository == source.repository);
                SourceRows {
                    revision: Change {
                        label: catalog.text(keys::REVISION),
                        before: revision(running),
                        after: revision(Some(source)),
                        when: None,
                    },
                    repository: safe(&source.repository),
                    place: place_of(view, source, running, &empty),
                }
            })
            .collect(),
        None => vec![SourceRows {
            revision: Change {
                label: catalog.text(keys::REVISION),
                before: WAITED.to_string(),
                after: WAITED.to_string(),
                when: None,
            },
            repository: WAITED.to_string(),
            place: Some(Place::Same {
                label: catalog.text(keys::PATH),
                value: WAITED.to_string(),
            }),
        }],
    };
    let more = facts
        .map(|facts| facts.to.sources.len().saturating_sub(SOURCES))
        .filter(|more| *more > 0)
        .map(|more| {
            let count = catalog.count(u64::try_from(more).unwrap_or(u64::MAX));
            catalog.text_with(group_keys::MORE, &[("count", &count)])
        });
    rsx! {
        {change_row(versions)}
        for (index , source) in sources.into_iter().enumerate() {
            Fragment { key: "{index}",
                {change_row(source.revision)}
                div { class: "recap-row",
                    dt { "{source_label}" }
                    dd { code { "{source.repository}" } }
                }
                match source.place {
                    Some(Place::Moved(change)) => change_row(change),
                    Some(Place::Same { label, value }) => rsx! {
                        div { class: "recap-row",
                            dt { "{label}" }
                            dd { code { "{value}" } }
                        }
                    },
                    None => rsx! {},
                }
            }
        }
        if let Some(more) = more {
            div { class: "recap-row",
                dt { "{source_label}" }
                dd { "{more}" }
            }
        }
    }
}

fn change_row(change: Change) -> Element {
    let Change {
        label,
        before,
        after,
        when,
    } = change;
    rsx! {
        div { class: "recap-row",
            dt { "{label}" }
            dd { class: "replicas",
                code { class: "before", "{before}" }
                span { class: "arrow", " → " }
                code { class: "after", "{after}" }
                if let Some((age, date)) = when {
                    span { class: "muted", title: "{date}", " · {age}" }
                }
            }
        }
    }
}

/// Under the box of the prune: what stays on the cluster, or what goes. Nobody but Argo CD
/// can list it: the source is read by its server only.
pub(super) fn prune_note(view: &View, prune: bool) -> Element {
    let catalog = view.catalog();
    if !prune {
        let kept = catalog.text(keys::PRUNE_KEPT);
        return rsx! {
            div { class: "write-notes plain", role: "note",
                p { "{kept}" }
            }
        };
    }
    let pruned = catalog.text(keys::PRUNED);
    let last = catalog.text(text::DELETE_CONSEQUENCE_FINAL);
    rsx! {
        div { class: "delete-consequences", role: "note",
            p { "{pruned}" }
            p { class: "final", "{last}" }
        }
    }
}
