//! The Logs tab of a Pod detail, and of a workload: the lines of its
//! Pods in one list.
//!
//! - Toolbar, left to right: for a workload, the Pod selector (every Pod, or one); the
//!   container selector (init containers, sidecars and
//!   ephemeral containers marked); "Current | Previous run" (on Previous run by default
//!   for a restarted container that waits; Previous run is off, with its reason, for a
//!   container that never restarted); the levels "All | Error n | Warn n | Info n"
//!   (`⇧E`: errors only); the search (`/`) with "3 / 9" and ↑ ↓ (`n` / `N`); then the
//!   toggles that show their state: Timestamps, Wrap, Follow, Paused (the stream is
//!   paused, a click resumes it); and the download of the lines held.
//! - The state line: connecting, not started yet, live, paused, ended or cut with
//!   "Resume", or why the logs cannot be read (403 with the permission
//!   `get pods/log`, no previous container, offline, Pod gone). For a workload it also
//!   says, in words: the Pods left out by the limit of streams, those not started, cut
//!   or unreadable, and for a while those that came or went.
//! - The lines: only the visible window is rendered ([`crate::logs::line_window`]),
//!   each line a text node (its text was cleaned by `kd_api::text::log_safe`: no
//!   control character, bidi control or escape sequence is left): the time in
//!   `--text-3` when Timestamps is on, the short name of its Pod for a workload (its full
//!   name in the tooltip; brighter on the first line of a Pod than on the ones that
//!   follow it: the names tell the Pods apart, never a colour), the level word coloured (error red, warn amber,
//!   info `--text-3`) when the line has a level, the text; every match highlighted in
//!   `mark` elements and the line of the current match marked; "line truncated" after a
//!   cut line. Scrolling up stops following the end and shows "N new lines · resume
//!   End" at the bottom right.
//!
//! The levels, the counts, the filter and the matches are kept by the buffer as the
//! lines arrive ([`crate::logs::LogBuffer`]): a render only slices them.

use dioxus::html::geometry::PixelsVector2D;
use dioxus::prelude::*;
use kd_api::codes::param;
use kd_api::connection::ConnectionState;
use kd_api::detail::{
    ContainerRole, ContainerView, DetailSummary, DetailView, LogPods, LogState, MAX_LOG_STREAMS,
    WorkloadPods,
};
use kd_api::{Code, Command, ObjectKey, Params, UnixMillis};
use kd_catalog::detail::keys as dkeys;
use kd_catalog::keys;

use super::banner::{copied_text, copy_command};
use super::{View, icons};
use crate::keys::{
    Effect, FocusTarget, focus_back, focus_region, follow_logs, go_to_match, log_area_resized,
    log_scrolled, log_text_measured, log_wheel_up, set_log_level, set_previous_run, show_match,
    toggle_follow, toggle_wrap,
};
use crate::logs::{
    BOTTOM_TOLERANCE, Level, LevelCounts, LevelFilter, LogBuffer, NavLines, SharedLogs,
    WrapGeometry, WrapMeasure, download_text, effective_scroll_top, leading_level_word,
    log_file_base, match_ranges, pod_label, previous_by_default, save_log_file, workload_pods,
};
use crate::state::{DOWNLOAD_TOAST_MS, DetailUi, DownloadNotice, Region, UiState};
use crate::text::{display_safe, middle_truncate};

/// How long the Pods that came or went stay on the state line.
const PODS_CHANGE_MS: UnixMillis = 120_000;

/// The longest Pod name the Pod selector draws, in characters: a longer one loses its
/// middle, its end stays.
const POD_SELECT_CHARS: usize = 30;

/// Makes the buffer follow the level filter and the search of the Logs tab shown (a
/// walk of the lines only when one of them changed).
pub fn sync_view(ui: &UiState, logs: &SharedLogs) {
    let Some(detail) = ui.detail.as_ref() else {
        return;
    };
    let (level, query) = (detail.logs.level, detail.logs.search.draft.as_str());
    let current = {
        let buffer = logs.read();
        buffer.level_filter() == level && buffer.query() == query
    };
    if !current {
        logs.write().set_view(level, query);
    }
}

/// What the keys and the buttons of the tab read from the lines shown, laid out as
/// they are drawn (wrapped or not).
pub fn nav_lines(view: &View) -> NavLines {
    let geometry = wrap_geometry(&view.state.peek());
    view.data.logs.read().nav_lines_in(geometry)
}

/// The geometry the lines of the detail of `ui` wrap in, if any.
fn wrap_geometry(ui: &UiState) -> Option<WrapGeometry> {
    ui.detail
        .as_ref()
        .and_then(|detail| detail.logs.wrap_geometry())
}

/// The number of characters of each probe that measures an advance with "Wrap" on.
const ADVANCE_PROBE_CHARS: usize = 16;

/// The measure a probe of an advance reads from its width over its characters.
type MeasureOf = fn(f64) -> WrapMeasure;

/// The characters whose advance the probes measure with "Wrap" on: the mono font, a
/// CJK character, an emoji.
const ADVANCE_PROBES: [(&str, MeasureOf); 3] = [
    ("0", WrapMeasure::Advance),
    ("日", WrapMeasure::WideAdvance),
    ("🚀", WrapMeasure::EmojiAdvance),
];

/// A resize handler of a probe of the wrapped rows: the measure it reads from the
/// content box goes to [`log_text_measured`].
fn measure_handler(
    view: &View,
    measure: impl Fn(
        dioxus::html::geometry::euclid::Size2D<f64, dioxus::html::geometry::Pixels>,
    ) -> WrapMeasure
    + 'static,
) -> impl FnMut(Event<ResizeData>) + 'static {
    let view = view.clone();
    move |event: Event<ResizeData>| {
        event.stop_propagation();
        if let Ok(size) = event.get_content_box_size() {
            let measure = measure(size);
            let logs = view.data.logs.clone();
            view.update(move |ui| log_text_measured(ui, measure, &logs.read()));
        }
    }
}

/// Scrolls the current match of the search into view once the buffer follows the level
/// filter and the search of the tab ([`crate::keys::Effect::ShowLogMatch`]: `⇧E`, as a
/// click on the level control does).
pub fn show_current_match(view: &View) {
    let ui = view.state.peek().clone();
    sync_view(&ui, &view.data.logs);
    let lines = nav_lines(view);
    view.update(move |ui| show_match(ui, lines.nav()));
}

/// The Logs tab.
pub fn render(view: &View, state: &DetailUi, detail: Option<&DetailView>) -> Element {
    let logs = view.data.logs.clone();
    // The lists of the buffer follow the filter and the search drawn (nothing walks
    // the lines when they already do).
    sync_view(&view.ui, &logs);
    let buffer = logs.read();
    rsx! {
        div { class: "logs",
            {toolbar(view, state, detail, &buffer)}
            {state_line(view, state, &buffer)}
            {lines_area(view, state, &buffer)}
        }
    }
}

/// The container shown in the selector: the one of the session, else the default of
/// the Pod.
fn current_container(state: &DetailUi, detail: Option<&DetailView>) -> Option<String> {
    state
        .logs
        .container
        .clone()
        .or_else(|| match detail.map(|view| &view.summary) {
            Some(DetailSummary::Pod(pod)) => pod.default_container.clone().or_else(|| {
                pod.containers
                    .first()
                    .map(|container| container.name.clone())
            }),
            Some(summary) => workload_pods(summary).and_then(|pods| pods.default_container.clone()),
            None => None,
        })
}

/// The view of the container `name` of the Pod.
fn container_view<'a>(detail: Option<&'a DetailView>, name: &str) -> Option<&'a ContainerView> {
    match detail.map(|view| &view.summary) {
        Some(DetailSummary::Pod(pod)) => pod
            .containers
            .iter()
            .find(|container| container.name == name),
        _ => None,
    }
}

/// Whether the container `name` has a run before the current one to read: it restarted,
/// or it ended once; for a workload, in one of its Pods at least (`pod`: in that one).
fn has_previous_run(detail: Option<&DetailView>, pod: Option<&str>, name: &str) -> bool {
    if let Some(pods) = detail.and_then(|view| workload_pods(&view.summary)) {
        return restarted_in(pods, pod, name);
    }
    container_view(detail, name)
        .is_none_or(|container| container.restart_count > 0 || container.last_terminated.is_some())
}

/// Whether the container `name` restarted in the Pod `pod`, or in any of `pods`.
fn restarted_in(pods: &WorkloadPods, pod: Option<&str>, name: &str) -> bool {
    pods.pods
        .iter()
        .filter(|candidate| pod.is_none_or(|pod| candidate.name == pod))
        .any(|candidate| {
            candidate
                .restarted
                .iter()
                .any(|container| container == name)
        })
}

/// The label of a container in the selector: its name, and its role unless regular.
pub(super) fn container_label(view: &View, name: &str, role: ContainerRole) -> String {
    let name = display_safe(name).into_owned();
    if role == ContainerRole::Regular {
        return name;
    }
    let role = view
        .catalog()
        .text(kd_api::catalog::container_role_key(role));
    format!("{name} · {role}")
}

/// The width of a selector for the label it shows (a native select takes the width of
/// its longest option): its chevron and padding added.
pub(super) fn select_width(label: &str, max: f64) -> f64 {
    (crate::text::face_width(label, 12.5, crate::text::Face::Strong) + 40.0)
        .clamp(56.0, max)
        .round()
}

/// Notes that a selector of the toolbar has the keyboard focus or lost it: while it has
/// it, the letters go to its type-ahead, not to the shortcuts (`s` would open a shell).
fn select_focused(view: &View, focused: bool) {
    view.update(move |ui| {
        if focused {
            ui.focus = Region::Detail;
        }
        if let Some(detail) = ui.detail.as_mut() {
            detail.logs.container_focused = focused;
            if focused {
                detail.menu = false;
            }
        }
        Vec::new()
    });
}

/// The Pod selector of a workload: every Pod, or one. The name of the Pod shown keeps
/// its end whatever its length (a native select would cut it there): it is drawn over
/// the select.
fn pod_select(view: &View, state: &DetailUi, pods: &WorkloadPods, container: &str) -> Element {
    let catalog = view.catalog();
    let label = catalog.text(dkeys::LOGS_POD);
    let count = catalog.count(pods.pods.len() as u64);
    let all = catalog.text_with(dkeys::LOGS_ALL_PODS, &[("count", &count)]);
    let chosen = state.logs.pod.clone();
    let shown = match &chosen {
        Some(pod) => middle_truncate(&display_safe(pod), POD_SELECT_CHARS).into_owned(),
        None => all.clone(),
    };
    let title = match &chosen {
        Some(pod) => display_safe(pod).into_owned(),
        None => label.clone(),
    };
    let mut names: Vec<String> = pods.pods.iter().map(|pod| pod.name.clone()).collect();
    names.sort();
    // The Pod read may be gone: its lines are still there.
    if let Some(pod) = chosen.as_ref().filter(|pod| !names.contains(pod)) {
        names.push(pod.clone());
    }
    let options: Vec<(String, String)> = names
        .into_iter()
        .map(|name| {
            let text = display_safe(&name).into_owned();
            (name, text)
        })
        .collect();
    let value = chosen.clone().unwrap_or_default();
    let width = select_width(&shown, 290.0);
    let focus_view = view.clone();
    let blur_view = view.clone();
    let change_view = view.clone();
    let change_pods = pods.clone();
    let change_container = container.to_string();
    rsx! {
        label { class: "lsel lpod", title: "{title}", width: "{width}px",
            span { class: "lshown", "aria-hidden": "true", "{shown}" }
            select {
                value: "{value}",
                "aria-label": "{label}",
                onfocus: move |_| select_focused(&focus_view, true),
                onblur: move |_| select_focused(&blur_view, false),
                onchange: move |event| {
                    let pod = Some(event.value()).filter(|name| !name.is_empty());
                    let has_previous = restarted_in(
                        &change_pods,
                        pod.as_deref(),
                        &change_container,
                    );
                    change_view
                        .update(move |ui| {
                            if let Some(detail) = ui.detail.as_mut() {
                                detail.logs.pod = pod;
                                detail.logs.previous = detail.logs.previous && has_previous;
                                detail.logs.start_pending = true;
                            }
                            Vec::new()
                        })
                },
                option { key: "", value: "", selected: chosen.is_none(), "{all}" }
                for (name , text) in options {
                    option {
                        key: "{name}",
                        value: "{name}",
                        selected: chosen.as_deref() == Some(name.as_str()),
                        "{text}"
                    }
                }
            }
            {icons::chevron(13)}
        }
    }
}

/// The toolbar of the tab.
fn toolbar(
    view: &View,
    state: &DetailUi,
    detail: Option<&DetailView>,
    buffer: &LogBuffer,
) -> Element {
    let catalog = view.catalog();
    let workload = detail.and_then(|view| workload_pods(&view.summary));
    let containers: Vec<(String, String)> = match (detail.map(|view| &view.summary), workload) {
        (Some(DetailSummary::Pod(pod)), _) => pod
            .containers
            .iter()
            .map(|container| {
                let label = container_label(view, &container.name, container.role);
                (container.name.clone(), label)
            })
            .collect(),
        (_, Some(pods)) => pods
            .containers
            .iter()
            .map(|container| {
                let label = container_label(view, &container.name, container.role);
                (container.name.clone(), label)
            })
            .collect(),
        _ => Vec::new(),
    };
    let current = current_container(state, detail).unwrap_or_default();
    let shown_label = containers
        .iter()
        .find(|(name, _)| *name == current)
        .map_or_else(
            || display_safe(&current).into_owned(),
            |(_, label)| label.clone(),
        );
    let select_width = select_width(&shown_label, 220.0);
    let container_title = catalog.text(keys::LOGS_CONTAINER);
    let select_focus_view = view.clone();
    let select_blur_view = view.clone();
    let change_view = view.clone();
    let change_detail = detail.cloned();
    let download = download_button(view, buffer);
    let pods = workload.map(|pods| pod_select(view, state, pods, &current));
    rsx! {
        div { class: "ltool",
            {pods}
            label { class: "lsel", title: "{container_title}",
                select {
                    value: "{current}",
                    "aria-label": "{container_title}",
                    width: "{select_width}px",
                    onfocus: move |_| select_focused(&select_focus_view, true),
                    onblur: move |_| select_focused(&select_blur_view, false),
                    onchange: move |event| {
                        let name = event.value();
                        let previous = change_detail
                            .as_ref()
                            .is_some_and(|detail| previous_by_default(detail, &name));
                        change_view
                            .update(move |ui| {
                                if let Some(detail) = ui.detail.as_mut() {
                                    detail.logs.container = Some(name);
                                    detail.logs.previous = previous;
                                    detail.logs.start_pending = true;
                                }
                                Vec::new()
                            })
                    },
                    for (name , label) in containers {
                        option {
                            key: "{name}",
                            value: "{name}",
                            selected: name == current,
                            "{label}"
                        }
                    }
                }
                {icons::chevron(13)}
            }
            {run_control(view, state, detail, &current)}
            {level_control(view, state, buffer.counts())}
            {search(view, state, buffer)}
            // The toggles and the download stay together: in a narrow window they go to
            // a second row, the search keeps its room.
            div { class: "ltogs",
                {toggles(view, state, buffer)}
                {download}
            }
        }
    }
}

/// "Current | Previous run".
fn run_control(
    view: &View,
    state: &DetailUi,
    detail: Option<&DetailView>,
    current: &str,
) -> Element {
    let catalog = view.catalog();
    let label = catalog.text(dkeys::LOGS_RUN);
    let current_label = catalog.text(dkeys::LOGS_CURRENT);
    let previous_label = catalog.text(keys::LOGS_PREVIOUS);
    let previous_on = state.logs.previous;
    let has_previous = has_previous_run(detail, state.logs.pod.as_deref(), current) || previous_on;
    let reason = (!has_previous).then(|| {
        catalog.text_with(
            dkeys::LOGS_NO_PREVIOUS,
            &[("container", &display_safe(current))],
        )
    });
    let fallback = (!current.is_empty()).then(|| current.to_string());
    let current_view = view.clone();
    let previous_view = view.clone();
    let current_fallback = fallback.clone();
    let pressed = |on: bool| if on { "true" } else { "false" };
    rsx! {
        div { class: "segm", role: "group", "aria-label": "{label}",
            button {
                class: if previous_on { "" } else { "on" },
                r#type: "button",
                "aria-pressed": pressed(!previous_on),
                onclick: move |_| {
                    let fallback = current_fallback.clone();
                    current_view.update(move |ui| set_previous_run(ui, false, fallback))
                },
                "{current_label}"
            }
            button {
                class: if previous_on { "on" } else { "" },
                r#type: "button",
                "aria-pressed": pressed(previous_on),
                disabled: !has_previous,
                title: reason.clone(),
                onclick: move |_| {
                    let fallback = fallback.clone();
                    previous_view.update(move |ui| set_previous_run(ui, true, fallback))
                },
                "{previous_label}"
            }
        }
    }
}

/// The label of a level filter.
fn level_label(view: &View, filter: LevelFilter) -> String {
    view.catalog().text(match filter {
        LevelFilter::All => dkeys::LOGS_LEVEL_ALL,
        LevelFilter::Error => dkeys::LOGS_LEVEL_ERROR,
        LevelFilter::Warn => dkeys::LOGS_LEVEL_WARN,
        LevelFilter::Info => dkeys::LOGS_LEVEL_INFO,
    })
}

/// "All | Error 42 | Warn 118 | Info 3 000": the level filter, with the count of each
/// level the buffer holds.
fn level_control(view: &View, state: &DetailUi, counts: LevelCounts) -> Element {
    let catalog = view.catalog();
    let label = catalog.text(dkeys::LOGS_LEVELS);
    let selected = state.logs.level;
    let items: Vec<Element> = LevelFilter::ALL
        .into_iter()
        .map(|filter| {
            let text = level_label(view, filter);
            // Four digits and more in short ("1.4k"): the row keeps its room for the
            // search; the exact count is in the tooltip.
            let count = counts.of(filter).map(|count| catalog.compact_count(count));
            let exact = counts
                .of(filter)
                .filter(|count| *count >= 1_000)
                .map(|count| catalog.text_count(dkeys::LOGS_LEVEL_LINES, count, &[]));
            let dot = match filter {
                LevelFilter::Error => Some("dot bad"),
                LevelFilter::Warn => Some("dot warn"),
                _ => None,
            };
            let on = filter == selected;
            let click_view = view.clone();
            let query = state.logs.search.draft.clone();
            let id = format!("{filter:?}");
            rsx! {
                button {
                    key: "{id}",
                    class: if on { "on" } else { "" },
                    r#type: "button",
                    "aria-pressed": if on { "true" } else { "false" },
                    title: exact,
                    onclick: move |_| {
                        let geometry = wrap_geometry(&click_view.state.peek());
                        let lines = {
                            let mut buffer = click_view.data.logs.write();
                            buffer.set_view(filter, &query);
                            buffer.nav_lines_in(geometry)
                        };
                        click_view
                            .update(move |ui| {
                                let mut effects = set_log_level(ui, filter);
                                effects.extend(show_match(ui, lines.nav()));
                                effects
                            })
                    },
                    if let Some(dot) = dot {
                        i { class: dot }
                    }
                    "{text}"
                    if let Some(count) = count {
                        span { class: "n", "{count}" }
                    }
                }
            }
        })
        .collect();
    rsx! {
        div { class: "segm levels", role: "group", "aria-label": "{label}", {items.into_iter()} }
    }
}

/// The search of the logs: the field, "3 / 9", previous and next.
fn search(view: &View, state: &DetailUi, buffer: &LogBuffer) -> Element {
    let catalog = view.catalog();
    let placeholder = catalog.text(keys::LOGS_SEARCH);
    let draft = state.logs.search.draft.clone();
    let focused = view.ui.focus == Region::Detail && state.logs.search.focused;
    let class = if focused { "lsearch focus" } else { "lsearch" };
    let count = buffer.match_count();
    let (position, title) = if draft.is_empty() {
        (None, String::new())
    } else if count == 0 {
        (
            Some(catalog.text_with(
                dkeys::LOGS_MATCH_POSITION,
                &[("position", "0"), ("count", "0")],
            )),
            catalog.text_with(keys::LOGS_SEARCH_NO_MATCH, &[("text", &draft)]),
        )
    } else {
        let position = state.logs.search.current.min(count - 1) + 1;
        (
            Some(catalog.text_with(
                dkeys::LOGS_MATCH_POSITION,
                &[
                    ("position", &catalog.count(position as u64)),
                    ("count", &catalog.count(count as u64)),
                ],
            )),
            catalog.text_count(keys::LOGS_SEARCH_MATCHES, count as u64, &[]),
        )
    };
    let previous_label = catalog.text(keys::LOGS_SEARCH_PREVIOUS);
    let next_label = catalog.text(keys::LOGS_SEARCH_NEXT);
    let mut search_handle = view.handles.log_search;
    let input_view = view.clone();
    let focus_view = view.clone();
    let blur_view = view.clone();
    let previous_view = view.clone();
    let next_view = view.clone();
    let level = state.logs.level;
    rsx! {
        label { class: class,
            {icons::search(14)}
            input {
                r#type: "text",
                class: "mono",
                value: "{draft}",
                placeholder: "{placeholder}",
                "aria-label": "{placeholder}",
                spellcheck: "false",
                autocomplete: "off",
                onmounted: move |event| search_handle.set(Some(event.data())),
                oninput: move |event| {
                    let text = event.value();
                    let geometry = wrap_geometry(&input_view.state.peek());
                    let lines = {
                        let mut buffer = input_view.data.logs.write();
                        buffer.set_view(level, &text);
                        buffer.nav_lines_in(geometry)
                    };
                    input_view
                        .update(move |ui| {
                            if let Some(detail) = ui.detail.as_mut() {
                                detail.logs.search.draft = text;
                                detail.logs.search.current = 0;
                            }
                            show_match(ui, lines.nav())
                        });
                },
                onfocus: move |_| {
                    focus_view
                        .update(|ui| {
                            ui.focus = Region::Detail;
                            if let Some(detail) = ui.detail.as_mut() {
                                detail.logs.search.focused = true;
                                detail.menu = false;
                            }
                            Vec::new()
                        })
                },
                onblur: move |_| {
                    blur_view
                        .update(|ui| {
                            if let Some(detail) = ui.detail.as_mut() {
                                detail.logs.search.focused = false;
                            }
                            Vec::new()
                        })
                },
            }
            if let Some(position) = position {
                span {
                    class: if count == 0 { "lcount none" } else { "lcount" },
                    title: "{title}",
                    "aria-label": "{title}",
                    "{position}"
                }
            } else if !focused {
                span { class: "kbd", "/" }
            }
            button {
                class: "icon-btn",
                r#type: "button",
                title: "{previous_label}",
                "aria-label": "{previous_label}",
                disabled: count == 0,
                onclick: move |_| {
                    let lines = nav_lines(&previous_view);
                    previous_view.update(move |ui| go_to_match(ui, lines.nav(), false))
                },
                {icons::arrow_up(13)}
            }
            button {
                class: "icon-btn",
                r#type: "button",
                title: "{next_label}",
                "aria-label": "{next_label}",
                disabled: count == 0,
                onclick: move |_| {
                    let lines = nav_lines(&next_view);
                    next_view.update(move |ui| go_to_match(ui, lines.nav(), true))
                },
                {icons::arrow_down(13)}
            }
        }
    }
}

/// A toggle drawn as its icon, on a wash while it is on, its label in its tooltip and its
/// accessible name (Timestamps, Wrap and Follow: the row keeps its room for the search
/// in every language at 1 440 px, with counts of four digits).
fn compact_toggle(
    label: String,
    on: bool,
    icon: Element,
    disabled: bool,
    onclick: EventHandler<MouseEvent>,
) -> Element {
    rsx! {
        button {
            class: if on { "tog compact on" } else { "tog compact" },
            r#type: "button",
            title: "{label}",
            "aria-label": "{label}",
            "aria-pressed": if on { "true" } else { "false" },
            disabled: disabled,
            onclick: move |event| onclick.call(event),
            {icon}
        }
    }
}

/// Timestamps, Wrap and Follow (compact: their icon), then Paused (the state
/// of the stream: on while it is paused, a click pauses or resumes it; off and dimmed
/// when the stream does neither).
fn toggles(view: &View, state: &DetailUi, buffer: &LogBuffer) -> Element {
    let catalog = view.catalog();
    let stamps_view = view.clone();
    let wrap_view = view.clone();
    let follow_view = view.clone();
    let paused_view = view.clone();
    let following = state.logs.following();
    // A previous run read to its end gets no new line: nothing to follow or pause.
    let finished = finished_run(buffer);
    let (paused, command, title) = match &buffer.state {
        Some(LogState::Streaming) => (
            false,
            Some(Command::PauseLogs),
            catalog.text(keys::LOGS_PAUSE),
        ),
        Some(LogState::Paused { .. }) => (
            true,
            Some(Command::ResumeLogs),
            catalog.text(keys::LOGS_RESUME),
        ),
        _ => (false, None, String::new()),
    };
    let paused_label = catalog.text(dkeys::LOGS_PAUSED);
    let enabled = command.is_some();
    rsx! {
        {
            compact_toggle(
                catalog.text(keys::LOGS_TIMESTAMPS),
                state.logs.timestamps,
                icons::clock(13),
                false,
                EventHandler::new(move |_| {
                    stamps_view
                        .update(|ui| {
                            if let Some(detail) = ui.detail.as_mut() {
                                detail.logs.timestamps = !detail.logs.timestamps;
                            }
                            Vec::new()
                        })
                }),
            )
        }
        {
            compact_toggle(
                catalog.text(dkeys::LOGS_WRAP),
                state.logs.wrap,
                icons::wrap_text(13),
                false,
                EventHandler::new(move |_| {
                    let logs = wrap_view.data.logs.clone();
                    wrap_view.update(move |ui| toggle_wrap(ui, &logs.read()))
                }),
            )
        }
        {
            compact_toggle(
                catalog.text(keys::LOGS_FOLLOW),
                following && !finished,
                icons::arrow_down(13),
                finished,
                EventHandler::new(move |_| {
                    let lines = nav_lines(&follow_view);
                    follow_view.update(move |ui| toggle_follow(ui, lines.nav()))
                }),
            )
        }
        button {
            class: if paused { "tog on paused" } else { "tog paused" },
            r#type: "button",
            "aria-pressed": if paused { "true" } else { "false" },
            title: "{title}",
            disabled: !enabled,
            onclick: move |_| {
                if let Some(command) = command.clone() {
                    paused_view
                        .update(move |ui| {
                            vec![
                                Effect::Send {
                                    table: ui.active_table(),
                                    command,
                                },
                            ]
                        })
                }
            },
            {icons::pause(13)}
            "{paused_label}"
        }
    }
}

/// The download button: the lines held for the container and run of the session, to
/// a file of the Downloads folder.
fn download_button(view: &View, buffer: &LogBuffer) -> Element {
    let catalog = view.catalog();
    let available = view.app.downloads.is_some();
    let title = if available {
        catalog.text(dkeys::LOGS_DOWNLOAD)
    } else {
        catalog.text(dkeys::LOGS_DOWNLOAD_UNAVAILABLE)
    };
    let disabled = !available || buffer.is_empty() || buffer.target.is_none();
    let click_view = view.clone();
    rsx! {
        button {
            class: "icon-btn ldown",
            r#type: "button",
            title: "{title}",
            "aria-label": "{title}",
            disabled: disabled,
            onclick: move |_| download(&click_view),
            {icons::download(15)}
        }
    }
}

/// The time now on the wall clock, in milliseconds (the name of a download and its
/// toast: the time of the user, whatever the clock of the host or the fixture).
pub(super) fn wall_clock() -> UnixMillis {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            UnixMillis::try_from(elapsed.as_millis()).unwrap_or(UnixMillis::MAX)
        })
}

/// Writes the lines held for the container and run of the session (unfiltered, with
/// their times) to `<pod>-<container>[-previous]-<yyyymmdd-hhmmss>.log` in the
/// downloads folder of the app, never over another file, then says where in a toast.
pub fn download(view: &View) {
    let Some(dir) = view.app.downloads.clone() else {
        return;
    };
    let (target, text) = {
        let buffer = view.data.logs.read();
        let Some(target) = buffer.target.clone() else {
            return;
        };
        (target, download_text(&buffer))
    };
    let now = wall_clock();
    let base = log_file_base(&target, &view.catalog().file_stamp(now));
    let result = save_log_file(&dir, &base, &text).map_err(|error| error.to_string());
    view.update(move |ui| {
        ui.download = Some(DownloadNotice { result, at: now });
        Vec::new()
    });
}

/// Whether the last download is recent enough for its toast ([`download_toast`]).
pub(super) fn shows_toast(view: &View) -> bool {
    view.ui
        .download
        .as_ref()
        .is_some_and(|notice| wall_clock().saturating_sub(notice.at) <= DOWNLOAD_TOAST_MS)
}

/// The toast of the last download: where the file went with "Show in Finder", or why
/// it was not written; it goes after a while or with its ×.
pub fn download_toast(view: &View) -> Element {
    let Some(notice) = view.ui.download.clone() else {
        return rsx! {};
    };
    // One toast at a time: the answer to an action first.
    if super::protected::shows_toast(view) {
        return rsx! {};
    }
    if !shows_toast(view) {
        return rsx! {};
    }
    let catalog = view.catalog();
    let close = catalog.text(keys::ACTION_CLOSE);
    let close_view = view.clone();
    let (text, path) = match &notice.result {
        Ok(path) => (
            catalog.text_with(
                dkeys::LOGS_DOWNLOADED,
                &[("path", &display_safe(&path.display().to_string()))],
            ),
            Some(path.clone()),
        ),
        Err(reason) => (
            catalog.text_with(
                dkeys::LOGS_DOWNLOAD_FAILED,
                &[("reason", &display_safe(reason))],
            ),
            None,
        ),
    };
    let reveal = (cfg!(target_os = "macos") && path.is_some())
        .then(|| catalog.text(dkeys::LOGS_SHOW_IN_FINDER));
    rsx! {
        div {
            class: if notice.result.is_ok() { "toast download on-slab" } else { "toast download failed on-slab" },
            role: "status",
            span { class: "t", title: "{text}", "{text}" }
            if let (Some(reveal), Some(path)) = (reveal, path) {
                button {
                    class: "lnk",
                    r#type: "button",
                    onclick: move |_| crate::logs::reveal_in_finder(&path),
                    "{reveal}"
                }
            }
            button {
                class: "icon-btn",
                r#type: "button",
                title: "{close}",
                "aria-label": "{close}",
                onclick: move |_| {
                    close_view
                        .update(|ui| {
                            ui.download = None;
                            focus_back(ui)
                        })
                },
                {icons::close(12)}
            }
        }
    }
}

/// The tone class of a log state.
fn state_class(state: &LogState) -> &'static str {
    match state {
        LogState::Streaming => "log-state live",
        LogState::Connecting | LogState::WaitingToStart { .. } => "log-state progress",
        LogState::Paused { .. } | LogState::Ended | LogState::NoPod => "log-state done",
        LogState::Cut { .. } => "log-state warning",
        LogState::Failed { .. } => "log-state critical",
    }
}

/// Whether the session reads a previous run (`--previous`): a finished container, whose
/// stream always ends.
fn previous_run(buffer: &LogBuffer) -> bool {
    buffer.target.as_ref().is_some_and(|target| target.previous)
}

/// Whether the session read a previous run to its end: it has every line it will get.
fn finished_run(buffer: &LogBuffer) -> bool {
    previous_run(buffer) && matches!(buffer.state, Some(LogState::Ended))
}

/// What the state line adds about the Pods of a workload.
#[derive(Default)]
struct PodNotes {
    /// The sentences, each with its tooltip.
    notes: Vec<(String, Option<String>)>,
    /// Streams were cut while others go on: "Resume" opens them again.
    resume: bool,
}

/// The Pods left out by the limit, not started, cut or unreadable, and those that came
/// or went lately.
fn pod_notes(view: &View, workload: &ObjectKey, state: &LogState, pods: &LogPods) -> PodNotes {
    let catalog = view.catalog();
    let mut lines = PodNotes::default();
    // The sentence of these states is about every Pod.
    if matches!(state, LogState::Failed { .. } | LogState::NoPod) {
        return lines;
    }
    if pods.over_limit > 0 {
        let text = catalog.text_with(
            dkeys::LOGS_PODS_LIMIT,
            &[
                ("read", &catalog.count(u64::from(pods.read))),
                ("total", &catalog.count(u64::from(pods.total))),
                ("limit", &catalog.count(MAX_LOG_STREAMS as u64)),
            ],
        );
        lines.notes.push((text, None));
    }
    let waits = matches!(state, LogState::WaitingToStart { .. }) && pods.waiting <= 1;
    let cut = matches!(state, LogState::Cut { .. });
    lines.resume = !cut && !matches!(state, LogState::Paused { .. }) && pods.cut > 0;
    for (count, key, said) in [
        (pods.waiting, dkeys::LOGS_PODS_WAITING, waits),
        (pods.cut, dkeys::LOGS_PODS_CUT, cut),
        (pods.unreadable, dkeys::LOGS_PODS_UNREADABLE, false),
    ] {
        if count > 0 && !said {
            let text = catalog.text_count(key, u64::from(count), &[]);
            lines.notes.push((text, None));
        }
    }
    let recent = pods
        .change
        .as_ref()
        .filter(|change| view.frame.now.saturating_sub(change.at) < PODS_CHANGE_MS);
    if let Some(change) = recent {
        for (names, key) in [
            (&change.joined, dkeys::LOGS_PODS_JOINED),
            (&change.left, dkeys::LOGS_PODS_LEFT),
        ] {
            let Some(first) = names.first() else {
                continue;
            };
            let first = display_safe(&pod_label(workload, first)).into_owned();
            let text = catalog.text_count(key, names.len() as u64, &[("pod", &first)]);
            let title: Vec<String> = names
                .iter()
                .map(|name| display_safe(name).into_owned())
                .collect();
            lines.notes.push((text, Some(title.join("\n"))));
        }
    }
    lines
}

/// The state line: the catalog sentence of the state, "Resume" on a cut stream or an
/// ended one of the current run, the action and code of a failure, what a workload adds
/// about its Pods, and the lines dropped by a full buffer. The normal states draw no
/// line (frame A6): a live stream, a previous run being read or read to its end; unless
/// lines were dropped, or a Pod needs a word.
fn state_line(view: &View, state: &DetailUi, buffer: &LogBuffer) -> Element {
    let catalog = view.catalog();
    let now = view.frame.now;
    // Before the first event of the session, the request is on its way.
    let shown = buffer.state.clone().unwrap_or_else(|| {
        // A workload whose containers are not known yet waits for its object, which only
        // a connection gives.
        let offline = matches!(
            view.frame.status.connection.shown_state(),
            ConnectionState::Offline | ConnectionState::Failed { .. }
        );
        if offline && state.logs.start_pending {
            LogState::Failed {
                code: Code::DetailOffline,
                params: Params::new(),
            }
        } else {
            LogState::Connecting
        }
    });
    let previous = previous_run(buffer);
    let pods = match (&buffer.target, &buffer.pods) {
        (Some(target), Some(pods)) => pod_notes(view, &target.object, &shown, pods),
        _ => PodNotes::default(),
    };
    let normal =
        matches!(shown, LogState::Streaming) || (previous && matches!(shown, LogState::Ended));
    if normal && buffer.dropped == 0 && pods.notes.is_empty() {
        return rsx! {};
    }
    let container = buffer
        .target
        .as_ref()
        .map(|target| target.container.clone())
        .or_else(|| state.logs.container.clone())
        .unwrap_or_default();
    let container = display_safe(&container).into_owned();
    let text = display_safe(&catalog.log_state(&shown, &container, now)).into_owned();
    // The command that checks a refused read says it all: no sentence around it.
    let command = match &shown {
        LogState::Failed { params, .. } => params
            .get(param::COMMAND)
            .map(|command| display_safe(command).into_owned()),
        _ => None,
    };
    let (action, code) = match &shown {
        LogState::Failed { code, .. } if command.is_some() => (None, Some(code.as_str())),
        LogState::Failed { code, params } => (
            catalog
                .action(*code, params, now)
                .map(|action| display_safe(&action).into_owned()),
            Some(code.as_str()),
        ),
        LogState::Cut { code, .. } => (None, Some(code.as_str())),
        _ => (None, None),
    };
    // A previous run that ended has nothing more to read: no "Resume".
    let resume = (matches!(shown, LogState::Cut { .. })
        || (matches!(shown, LogState::Ended) && !previous)
        || pods.resume)
        .then(|| catalog.text(keys::LOGS_RESUME));
    let dropped =
        (buffer.dropped > 0).then(|| catalog.text_count(keys::LOGS_DROPPED, buffer.dropped, &[]));
    let class = state_class(&shown);
    // The text before a note ends with the dot between the two.
    let dotted = |class: &str, dot: bool| match dot {
        true => format!("{class} log-dot"),
        false => class.to_string(),
    };
    let count = pods.notes.len();
    let noted = count > 0;
    let text_class = dotted(
        "log-state-text",
        noted && action.is_none() && code.is_none(),
    );
    let action_class = dotted("selectable log-action", noted && code.is_none());
    let code_class = dotted("mono log-code", noted);
    let notes = pods
        .notes
        .into_iter()
        .enumerate()
        .map(|(index, (note, title))| {
            let class = dotted("log-note", index + 1 < count);
            rsx! {
                span { key: "{index}", class: class, title: title, "{note}" }
            }
        });
    let resume_view = view.clone();
    rsx! {
        div { class: class, role: "status",
            i {}
            span { class: text_class, "{text}" }
            if let Some(action) = action {
                span { class: action_class, "{action}" }
            }
            if let Some(command) = command {
                {can_i(view, command)}
            }
            if let Some(code) = code {
                span { class: code_class, "{code}" }
            }
            {notes}
            if let Some(resume) = resume {
                button {
                    class: "btn small resume",
                    r#type: "button",
                    onclick: move |_| {
                        resume_view
                            .update(|ui| {
                                let mut effects = vec![
                                    Effect::Send {
                                        table: ui.active_table(),
                                        command: Command::ResumeLogs,
                                    },
                                ];
                                effects.extend(focus_region(ui, Region::Detail));
                                effects
                            })
                    },
                    "{resume}"
                }
            }
            if let Some(dropped) = dropped {
                span { class: "log-dropped", "{dropped}" }
            }
        }
    }
}

/// The element of the command of a refused read of logs.
const LOGS_COMMAND_ID: &str = "kd-logs-command";

/// The command of a refused read, "Copy the command", then the note that it was copied.
fn can_i(view: &View, command: String) -> Element {
    let copy_label = view.catalog().text(keys::ACTION_COPY_COMMAND);
    let copied = copied_text(view, LOGS_COMMAND_ID, &command);
    let click_view = view.clone();
    let text = command.clone();
    rsx! {
        code { id: LOGS_COMMAND_ID, class: "selectable log-action", "{command}" }
        button {
            class: "btn small",
            r#type: "button",
            onclick: move |_| copy_command(&click_view, LOGS_COMMAND_ID, &text),
            "{copy_label}"
        }
        if let Some(copied) = copied {
            span { class: "copied", role: "status", "{copied}" }
        }
    }
}

/// "18:31:05": the time of a line, seconds included (time zones move whole minutes).
fn line_time(view: &View, at: UnixMillis) -> String {
    let seconds = at.div_euclid(1_000).rem_euclid(60);
    format!("{}:{seconds:02}", view.catalog().time(at))
}

/// The parts of `text[from..to]`, plain or matched, for the match `ranges` of `text`.
fn parts_between(
    text: &str,
    ranges: &[(usize, usize)],
    from: usize,
    to: usize,
) -> Vec<(String, bool)> {
    let mut parts = Vec::new();
    let mut at = from;
    for &(start, end) in ranges {
        let (start, end) = (start.max(from), end.min(to));
        if start >= end {
            continue;
        }
        if start > at {
            parts.push((text[at..start].to_string(), false));
        }
        parts.push((text[start..end].to_string(), true));
        at = end;
    }
    if at < to || parts.is_empty() {
        parts.push((text[at.min(to)..to].to_string(), false));
    }
    parts
}

/// The parts drawn, each keyed by its place (a keyed list of elements).
fn parts_element(parts: Vec<(String, bool)>) -> Element {
    rsx! {
        for (index , (part , matched)) in parts.into_iter().enumerate() {
            if matched {
                mark { key: "{index}", "{part}" }
            } else {
                span { key: "{index}", "{part}" }
            }
        }
    }
}

/// The lines, virtualized, and the "N new lines · resume" pill.
fn lines_area(view: &View, state: &DetailUi, buffer: &LogBuffer) -> Element {
    let catalog = view.catalog();
    let following = state.logs.following();
    let viewport = state.logs.viewport_height;
    let count = buffer.shown_count();
    let layout = buffer.row_layout(state.logs.wrap_geometry());
    let top = effective_scroll_top(following, state.logs.scroll_top, &layout, viewport);
    let window = layout.window(top, viewport);
    let query = state.logs.search.draft.clone();
    let matches = buffer.match_count();
    let current_line = if matches == 0 {
        None
    } else {
        buffer.match_line(state.logs.search.current.min(matches - 1))
    };
    let truncated_label = catalog.text(keys::LOGS_TRUNCATED);
    let timestamps = state.logs.timestamps;
    // A workload: the short name of the Pod of each line, in a column as wide as the
    // longest.
    let workload = buffer
        .target
        .as_ref()
        .filter(|target| target.object.kind != kd_api::Kind::Pod)
        .map(|target| target.object.clone());
    let pod_columns = workload.as_ref().map(|workload| {
        buffer
            .pods_read()
            .map(|pod| pod_label(workload, pod).chars().count())
            .max()
            .unwrap_or_default()
    });
    // A property of the elements: the policy of the page refuses a style attribute.
    let pod_width = pod_columns
        .map(|columns| format!("{columns}ch"))
        .unwrap_or_default();
    let mut pod_above: Option<String> = window
        .start
        .checked_sub(1)
        .and_then(|above| buffer.shown_lines(above, 1).next())
        .and_then(|(_, line, _)| line.pod.clone());
    let rendered: Vec<Element> = buffer
        .shown_lines(window.start, window.len)
        .map(|(index, line, level)| {
            let text = display_safe(&line.text);
            let ranges = match_ranges(&text, &query);
            // The level word the line starts with goes to the level column; a line
            // whose level comes from elsewhere (a continuation, logfmt, JSON, klog)
            // shows the word of its level there, and its whole text.
            let (word_parts, text_from) = match leading_level_word(&text) {
                Some((word, rest)) if level.is_some() => {
                    (parts_between(&text, &ranges, 0, word.len()), rest)
                }
                _ => (
                    vec![(
                        level.map(Level::word).unwrap_or_default().to_string(),
                        false,
                    )],
                    0,
                ),
            };
            let text_parts = parts_between(&text, &ranges, text_from, text.len());
            // With Timestamps on, a line without a time keeps an empty time column: its
            // level and text stay in their columns.
            let time = if timestamps {
                Some(line.at.map(|at| line_time(view, at)).unwrap_or_default())
            } else {
                None
            };
            let tone = level.map(Level::css_class).unwrap_or("none");
            let class = if current_line == Some(index) {
                format!("ll {tone} hit")
            } else {
                format!("ll {tone}")
            };
            let truncated = line.truncated.then(|| truncated_label.clone());
            let pod = workload.as_ref().map(|workload| {
                let name = line.pod.clone().unwrap_or_default();
                let first = pod_above.as_ref() != Some(&name);
                let label = display_safe(&pod_label(workload, &name)).into_owned();
                let title = display_safe(&name).into_owned();
                pod_above = Some(name);
                (if first { "pd first" } else { "pd" }, label, title)
            });
            rsx! {
                div { key: "{line.seq}", class: "{class}",
                    if let Some(time) = time {
                        span { class: "ts", "{time}" }
                    }
                    if let Some((class, label, title)) = pod {
                        span { class: class, title: "{title}", width: "{pod_width}", "{label}" }
                    }
                    span { class: "lv", {parts_element(word_parts)} }
                    span { class: "tx",
                        {parts_element(text_parts)}
                        if let Some(truncated) = truncated {
                            span { class: "trunc", "{truncated}" }
                        }
                    }
                }
            }
        })
        .collect();
    let failed = matches!(buffer.state, Some(LogState::Failed { .. }));
    // "No Pod yet" is said above.
    let no_pod = matches!(buffer.state, Some(LogState::NoPod));
    let empty = if buffer.is_empty() && !failed && !no_pod {
        Some(catalog.text(keys::LOGS_EMPTY))
    } else if count == 0 && !buffer.is_empty() {
        Some(catalog.text_with(
            kd_catalog::lists::keys::VIEW_EMPTY,
            &[("view", &level_label(view, state.logs.level))],
        ))
    } else {
        None
    };
    let last_seq = buffer.last_seq;
    // The lines shown that came in since the view stopped following (those the level
    // filter hides are not promised). A previous run read to its end gets no new line:
    // without lines that came in, there is nothing to resume.
    let finished = finished_run(buffer);
    let pill = state.logs.scrolled_up_at.and_then(|since| {
        let new_lines = buffer.shown_after(since);
        if new_lines > 0 {
            Some(catalog.text_count(dkeys::LOGS_NEW_LINES, new_lines, &[]))
        } else {
            (!finished).then(|| catalog.text(keys::LOGS_RESUME))
        }
    });
    let top_spacer = window.top_spacer();
    let bottom_spacer = window.bottom_spacer();
    let mut scroll_handle = view.handles.log_scroll;
    let mut left_handle = view.handles.log_left;
    let scroll_view = view.clone();
    let wheel_view = view.clone();
    let resize_view = view.clone();
    let pill_view = view.clone();
    let wrap = state.logs.wrap;
    let mut class = String::from("log-scroll");
    if timestamps {
        class.push_str(" stamps");
    }
    if wrap {
        class.push_str(" wrap");
    }
    if pod_columns.is_some() {
        class.push_str(" pods");
    }
    // A wrapped view that follows the end scrolls to its real end (its rows are taller
    // than the estimate of the spacers).
    let mount_top = if wrap && following {
        crate::logs::FOLLOW_END_SCROLL
    } else {
        top
    };
    rsx! {
        div { class: "log-wrap",
            div {
                class: "{class}",
                role: "log",
                onmounted: move |event| {
                    let element = event.data();
                    scroll_handle.set(Some(element.clone()));
                    left_handle.set(0.0);
                    // A tab shown again starts where it was (at the end while following).
                    spawn(async move {
                        let _ = element
                            .scroll(PixelsVector2D::new(0.0, mount_top), ScrollBehavior::Instant)
                            .await;
                    });
                },
                onscroll: move |event| {
                    left_handle.set(event.scroll_left());
                    let top = event.scroll_top();
                    let client = f64::from(event.client_height());
                    let height = f64::from(event.scroll_height());
                    let at_end = top + client >= height - BOTTOM_TOLERANCE;
                    scroll_view.update(move |ui| log_scrolled(ui, top, at_end, last_seq))
                },
                onwheel: move |event| {
                    if event.delta().strip_units().y < 0.0 {
                        wheel_view.update(move |ui| log_wheel_up(ui, last_seq));
                    }
                },
                onresize: move |event| {
                    // The resize listener of the window root must not get it.
                    event.stop_propagation();
                    if let Ok(size) = event.get_content_box_size()
                        && size.height > 0.0
                    {
                        resize_view.update(move |ui| log_area_resized(ui, size.height))
                    }
                },
                if let Some(empty) = empty {
                    div { class: "log-empty", "{empty}" }
                }
                if wrap {
                    // With Wrap on a line wraps at the last column that fits: a hidden
                    // row measures the width of the text column and the advance of a
                    // character, and the rows of each line follow from its columns.
                    div { class: "ll probe", "aria-hidden": "true",
                        if timestamps {
                            span { class: "ts" }
                        }
                        if pod_columns.is_some() {
                            span { class: "pd", width: "{pod_width}" }
                        }
                        span { class: "lv" }
                        span {
                            class: "tx",
                            onresize: measure_handler(view, |size| WrapMeasure::TextWidth(size.width)),
                            for (index , (sample , kind)) in ADVANCE_PROBES.iter().enumerate() {
                                span {
                                    key: "{index}",
                                    class: "adv",
                                    onresize: measure_handler(view, move |size| kind(size.width / ADVANCE_PROBE_CHARS as f64)),
                                    "{sample.repeat(ADVANCE_PROBE_CHARS)}"
                                }
                            }
                        }
                    }
                }
                div { class: "spacer", height: "{top_spacer}px" }
                div { class: "log-rows", {rendered.into_iter()} }
                div { class: "spacer", height: "{bottom_spacer}px" }
            }
            if let Some(pill) = pill {
                button {
                    class: "newlines",
                    r#type: "button",
                    onclick: move |_| {
                        let lines = nav_lines(&pill_view);
                        pill_view
                            .update(move |ui| {
                                let mut effects = follow_logs(ui, lines.nav());
                                ui.focus = Region::Detail;
                                effects.push(Effect::Focus(FocusTarget::Detail));
                                effects
                            })
                    },
                    {icons::arrow_down(14)}
                    span { "{pill}" }
                    span { class: "kbd", "End" }
                }
            }
        }
    }
}
