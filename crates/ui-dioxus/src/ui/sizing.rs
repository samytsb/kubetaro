//! The page "Right-sizing" (M11 to M18 of `docs/behaviour.md`): its tabs in the main bar, its
//! filter row, the answer in one sentence, the workloads to raise and to lower with their
//! bars, and under an unfolded one its containers and the YAML to copy. What it asks and its
//! words are in [`crate::sizing`].

use dioxus::html::geometry::PixelsVector2D;
use dioxus::prelude::*;
use kd_api::view::SortColumn;
use kd_catalog::lists::keys as list_keys;
use kd_catalog::sizing::keys;

use super::{Handles, View, icons, with_key};
use crate::sizing::{
    Cells, ContainerRow, End, Group, Line, Note, Page, Panel, Proposed, Row, Side, SizingTab, Stop,
    StopOn, Tone, Trouble, Use,
};
use crate::state::Region;

/// How many grey rows stand for the table before its first data.
const SKELETON_ROWS: usize = 6;

/// The DOM id of the YAML to copy.
const YAML_ID: &str = "rsz-yaml";

/// The page as it is now, from the state of the last render or of a key.
fn page_of(view: &View, ui: &crate::state::UiState) -> Option<Page> {
    let report = crate::sizing::shown(view.data.sizing.as_deref(), ui.prometheus.as_ref())?;
    crate::sizing::page(
        view.catalog(),
        report,
        &ui.sizing,
        &ui.namespace,
        view.frame.now,
    )
}

/// The rows for the keyboard, while the page has the focus.
pub fn stops(view: &View) -> Vec<Stop> {
    page_of(view, &view.state.peek())
        .map(|page| crate::sizing::stops(&page))
        .unwrap_or_default()
}

/// Copies the YAML of the unfolded row, once it is there.
pub fn copy(view: &View) {
    let ui = view.state.peek().clone();
    let text = page_of(view, &ui).and_then(|page| {
        page.lines.iter().find_map(|line| match line {
            Line::Row(row) => match &row.panel.as_ref()?.side {
                Side::Yaml(lines) => Some(yaml_text(lines)),
                _ => None,
            },
            _ => None,
        })
    });
    if let Some(text) = text {
        super::banner::copy_command(view, YAML_ID, &text);
    }
}

// ---------------------------------------------------------------- main bar

/// The tabs with their counts, in the main bar (`1` to `3`); none under a detail, nor without
/// a Prometheus.
pub fn tabs(view: &View) -> Option<Element> {
    if view.ui.list_covered() || view.ui.prometheus.is_none() {
        return None;
    }
    let catalog = view.catalog();
    let label = catalog.text(keys::TABS);
    let counts = crate::sizing::shown(view.data.sizing.as_deref(), view.ui.prometheus.as_ref())
        .filter(|report| report.read_at.is_some())
        .map(|report| crate::sizing::counts(report, &view.ui.namespace));
    let items: Vec<Element> = SizingTab::ALL
        .into_iter()
        .enumerate()
        .map(|(index, tab)| {
            let name = catalog.text(tab.key());
            let digit = (index + 1).to_string();
            let title =
                catalog.text_with(list_keys::VIEW_TITLE, &[("view", &name), ("key", &digit)]);
            let on = view.ui.sizing.tab == tab;
            let count = counts
                .and_then(|counts| counts.get(index).copied())
                .map(|count| catalog.count(u64::try_from(count).unwrap_or(u64::MAX)));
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
                        click_view
                            .update(move |ui| {
                                crate::sizing::set_tab(ui, tab);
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
    Some(rsx! {
        div {
            class: "vtabs",
            role: "tablist",
            "aria-label": "{label}",
            // A press on a tab must not start a window drag.
            onmousedown: move |event| event.stop_propagation(),
            {items.into_iter()}
        }
    })
}

// ---------------------------------------------------------------- the page

/// The page: its filter row, then the answer.
pub fn screen(view: &View) -> Element {
    let mut handle = view.handles.table;
    let focus_on_mount = view.ui.focus == Region::Table && !view.ui.picker.open;
    // Back from a detail or another screen, the page is where it was.
    let mut scroll = view.handles.sizing_scroll;
    let restore_top = *scroll.peek();
    let focus_view = view.clone();
    let class = if view.ui.focus == Region::Table {
        "center rsz on-slab has-focus"
    } else {
        "center rsz on-slab"
    };
    let content = if view.ui.prometheus.is_none() {
        no_prometheus(view)
    } else {
        match page_of(view, &view.ui) {
            Some(page) => answer(view, &page),
            None => skeleton(view),
        }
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
                        ui.focus = Region::Table;
                        Vec::new()
                    })
            },
            {filter_row(view)}
            {content}
        }
    }
}

/// Brings the containers of the row `key` into view as it unfolds, and the row with them: it
/// goes first when there is no place for both (best effort).
fn reveal_panel(handles: Handles, key: &str) {
    let mut open = handles.sizing_open;
    // Back on the page, its scroll offset is the one that counts.
    if open.peek().as_deref() == Some(key) {
        return;
    }
    open.set(Some(key.to_string()));
    let rows = handles.issue_rows.read();
    let items = [rows.get(&panel_key(key)).cloned(), rows.get(key).cloned()];
    let scroller = handles.table.peek().clone();
    let bar = handles.filter_row.peek().clone();
    let Some(scroller) = scroller else {
        return;
    };
    spawn(async move {
        for item in items.into_iter().flatten() {
            let _ = super::scroll_below(&item, &scroller, bar.as_slice()).await;
        }
    });
}

/// The DOM key of what is under the row `key`.
fn panel_key(key: &str) -> String {
    format!("{key}/panel")
}

/// Grey bars where the rows will be, before the first answer.
fn skeleton(view: &View) -> Element {
    let label = view.catalog().text(keys::READING);
    rsx! {
        div { class: "rsz-wait skeleton", "aria-busy": "true", "aria-label": "{label}",
            for index in 0..SKELETON_ROWS {
                div { key: "{index}", class: "rsz-row wait",
                    span { class: "sk-dot" }
                    span { class: "sk-bar w{index}" }
                }
            }
        }
    }
}

/// The context has no Prometheus: why the page needs one, and the setting.
fn no_prometheus(view: &View) -> Element {
    let catalog = view.catalog();
    let title = catalog.text(keys::EMPTY_TITLE);
    let note = catalog.text(keys::EMPTY_NOTE);
    let action = catalog.text(keys::EMPTY_ACTION);
    let click_view = view.clone();
    rsx! {
        div { class: "empty", role: "status",
            p { class: "empty-title", "{title}" }
            p { class: "empty-note", "{note}" }
            button {
                class: "btn primary",
                r#type: "button",
                onclick: move |_| click_view.update(crate::prometheus_setting::open),
                "{action}"
            }
        }
    }
}

// ---------------------------------------------------------------- the filter row

fn filter_row(view: &View) -> Element {
    let mut bar = view.handles.filter_row;
    let read = view.ui.prometheus.is_some().then(|| read_at(view));
    rsx! {
        div { class: "fbar", onmounted: move |event| bar.set(Some(event.data())),
            {super::lists::namespace_token(view)}
            {read}
        }
    }
}

/// "Prometheus 7 days, read at 14:06" and the button that reads again.
fn read_at(view: &View) -> Element {
    let catalog = view.catalog();
    let target = view.ui.prometheus.as_ref();
    let report = crate::sizing::shown(view.data.sizing.as_deref(), target);
    let progress = report.and_then(|report| report.reading);
    let reading = report.is_none() || progress.is_some();
    let text = match (progress, report.and_then(|report| report.read_at)) {
        (Some(progress), _) if progress.total > 1 => catalog.text_with(
            keys::READING_GROUPS,
            &[
                ("done", &catalog.count(u64::from(progress.done))),
                ("total", &catalog.count(u64::from(progress.total))),
            ],
        ),
        (None, Some(at)) => catalog.text_with(
            keys::READ_AT,
            &[("time", &catalog.date_time(at, view.frame.now))],
        ),
        _ if reading => catalog.text(keys::READING),
        _ => String::new(),
    };
    let service = target.map(ToString::to_string).unwrap_or_default();
    let source = catalog.text_with(keys::SOURCE_TITLE, &[("service", &service)]);
    let label = catalog.text(keys::REFRESH);
    let title = with_key(&label, "r");
    let click_view = view.clone();
    let source_view = view.clone();
    rsx! {
        div { class: "rsz-read",
            button {
                class: "rsz-link",
                r#type: "button",
                title: "{source}",
                onclick: move |_| source_view.update(crate::prometheus_setting::open),
                "Prometheus"
            }
            span { role: "status", "{text}" }
            button {
                class: "rsz-again",
                r#type: "button",
                title: "{title}",
                "aria-label": "{label}",
                "aria-disabled": if reading { "true" },
                onclick: move |_| {
                    if !reading {
                        click_view.update(|ui| crate::sizing::refresh(ui));
                    }
                },
                {icons::sync(14)}
            }
        }
    }
}

// ---------------------------------------------------------------- the answer

/// What is missing, the sentence, the rows, then what the page does not count.
fn answer(view: &View, page: &Page) -> Element {
    let catalog = view.catalog();
    let current = crate::sizing::current_id(page, &view.ui.sizing);
    let has_rows = page.lines.iter().any(|line| matches!(line, Line::Row(_)));
    let unfolded = |line: &Line| matches!(line, Line::Row(row) if row.panel.is_some());
    if !page.lines.iter().any(unfolded) {
        // Not reactive: the next row to unfold is brought into view.
        let mut open = view.handles.sizing_open;
        open.set(None);
    }
    let lines: Vec<Element> = page
        .lines
        .iter()
        .enumerate()
        .map(|(index, line)| draw_line(view, index, line, current.as_deref()))
        .collect();
    let columns = [
        ("", catalog.text(keys::COL_WORKLOAD)),
        ("rsz-ns", catalog.column(SortColumn::Namespace)),
        ("rsz-num", catalog.text(kd_catalog::keys::NAV_PODS)),
        ("", catalog.text(keys::COL_CPU)),
        ("", catalog.text(keys::COL_MEMORY)),
    ];
    rsx! {
        {troubles(view, &page.troubles, "rsz-command")}
        div { class: "rsz-top",
            if let Some(lede) = &page.lede {
                p { class: "rsz-lede", role: "status", "{lede}" }
            }
            if let Some(facts) = &page.facts {
                p { class: "rsz-facts", "{facts}" }
            }
        }
        if has_rows {
            div { class: "rsz-head rsz-grid", "aria-hidden": "true",
                span {}
                for (index , (class , column)) in columns.into_iter().enumerate() {
                    span { key: "{index}", class: class, title: "{column}", "{column}" }
                }
                span {}
            }
        }
        div { class: "rsz-list", role: "list", {lines.into_iter()} }
        {unread(view, page.unread.as_ref())}
        div { class: "rsz-limits",
            p { {catalog.text(keys::LIMIT_KINDS)} " " {catalog.text(keys::LIMIT_LIMITS)} }
        }
    }
}

/// Why the page is not whole, each reason with the command that checks it and the button that
/// reads on.
fn troubles(view: &View, troubles: &[Trouble], prefix: &str) -> Element {
    if troubles.is_empty() {
        return rsx! {};
    }
    let catalog = view.catalog();
    let title = catalog.text(keys::INCOMPLETE);
    let copy = catalog.text(kd_catalog::keys::ACTION_COPY);
    let rows: Vec<Element> = troubles
        .iter()
        .enumerate()
        .map(|(index, trouble)| {
            let id = format!("{prefix}-{index}");
            let command = trouble.command.as_deref();
            let copied =
                command.and_then(|command| super::banner::copied_text(view, &id, command));
            let click_view = view.clone();
            let click_id = id.clone();
            let click_text = command.unwrap_or_default().to_string();
            let text = &trouble.text;
            rsx! {
                div { key: "{index}", class: "rsz-gap",
                    div {
                        p {
                            if index == 0 {
                                b { "{title}" }
                            }
                            "{text}"
                        }
                        if let Some(command) = &trouble.command {
                            code { id: "{id}", class: "selectable", "{command}" }
                        }
                    }
                    if let Some(copied) = copied {
                        span { class: "copied", role: "status", "{copied}" }
                    }
                    if trouble.command.is_some() {
                        button {
                            class: "btn small",
                            r#type: "button",
                            onclick: move |_| super::banner::copy_command(&click_view, &click_id, &click_text),
                            "{copy}"
                        }
                    }
                    {again(view, trouble.again.as_deref())}
                }
            }
        })
        .collect();
    rsx! {
        section { class: "rsz-gaps", "aria-label": "{title}", {rows.into_iter()} }
    }
}

/// "Retry", "Read the rest".
fn again(view: &View, label: Option<&str>) -> Element {
    let Some(label) = label else {
        return rsx! {};
    };
    let click_view = view.clone();
    rsx! {
        button {
            class: "btn small",
            r#type: "button",
            onclick: move |_| click_view.update(|_| crate::sizing::read_more()),
            "{label}"
        }
    }
}

/// The workloads the app did not read by itself.
fn unread(view: &View, unread: Option<&Trouble>) -> Element {
    let Some(unread) = unread else {
        return rsx! {};
    };
    let text = &unread.text;
    rsx! {
        div { class: "rsz-rest",
            span { "{text}" }
            {again(view, unread.again.as_deref())}
        }
    }
}

fn draw_line(view: &View, index: usize, line: &Line, current: Option<&str>) -> Element {
    match line {
        Line::Section(title, count, column, end) => {
            let count = view
                .catalog()
                .count(u64::try_from(*count).unwrap_or(u64::MAX));
            rsx! {
                div { key: "section-{index}", class: "rsz-sec rsz-grid",
                    h2 {
                        "{title} "
                        span { class: "c", "{count}" }
                    }
                    span { class: if *end { "rsz-num" } else { "" }, "{column}" }
                }
            }
        }
        Line::Row(line) => row(view, line, current == Some(line.id.as_str())),
        Line::Fold(group, title, text, open) => {
            let on = current == Some(crate::sizing::group_id(*group));
            fold(view, *group, title, text, *open, on)
        }
        Line::Text(text) => rsx! {
            p { key: "text-{index}", class: "rsz-text", "{text}" }
        },
    }
}

/// A workload: a click unfolds it.
fn row(view: &View, row: &Row, on: bool) -> Element {
    let stop = Stop {
        id: row.id.clone(),
        open: row.panel.is_some(),
        on: StopOn::Workload(row.key.clone()),
    };
    let mut class = String::from("rsz-row rsz-grid");
    for (is, name) in [(stop.open, " open"), (on, " on")] {
        if is {
            class.push_str(name);
        }
    }
    let key = row.id.clone();
    let mount_key = key.clone();
    let mut mounted_rows = view.handles.issue_rows;
    let click_view = view.clone();
    let panel = row.panel.as_ref().map(|panel| draw_panel(view, row, panel));
    let title = format!("{} {}/{}", row.kind, row.namespace, row.name);
    rsx! {
        div {
            key: "{key}",
            class: "{class}",
            role: "listitem",
            "aria-current": if on { "true" },
            "aria-expanded": if stop.open { "true" } else { "false" },
            onmounted: move |event| {
                mounted_rows.write().insert(mount_key.clone(), event.data());
            },
            onclick: move |_| {
                let stop = stop.clone();
                click_view
                    .update(move |ui| {
                        crate::sizing::toggle(ui, &stop);
                        Vec::new()
                    })
            },
            span { class: "rsz-chev", {icons::chevron_right(13)} }
            span { class: "rsz-name", title: "{title}",
                b { "{row.name}" }
                " "
                span { class: "k", "{row.kind}" }
                if row.scaled {
                    " "
                    span { class: "rsz-tag", title: "HorizontalPodAutoscaler", "HPA" }
                }
            }
            span { class: "rsz-ns", title: "{row.namespace}", "{row.namespace}" }
            span { class: "rsz-num", "{row.pods}" }
            {pod_use(&row.cpu)}
            {pod_use(&row.memory)}
            {end(&row.end)}
        }
        {panel}
    }
}

fn tone_class(tone: Tone) -> &'static str {
    match tone {
        Tone::Plain => "",
        Tone::Watch => "watch",
        Tone::Hot => "hot",
    }
}

/// "165m / 1 core" and its bar.
fn pod_use(cell: &Use) -> Element {
    let tone = tone_class(cell.tone);
    let bar = match cell.bar {
        Some((fill, tick)) => {
            let (fill, tick) = (fill * 100.0, tick.map(|tick| tick * 100.0));
            rsx! {
                span { class: "use-bar rsz-bar {tone}", "aria-hidden": "true",
                    i { width: "{fill:.1}%" }
                    if let Some(tick) = tick {
                        u { left: "{tick:.1}%" }
                    }
                }
            }
        }
        None => rsx! {
            span { class: "use-bar rsz-bar none", "aria-hidden": "true" }
        },
    };
    rsx! {
        span { class: "rsz-use",
            span { class: "u {tone}", "{cell.used}" }
            span { class: "of", "/ {cell.asked}" }
            {bar}
        }
    }
}

fn end(end: &End) -> Element {
    match end {
        End::Why { text, title, tone } => {
            let tone = tone_class(*tone);
            rsx! {
                span { class: "rsz-why {tone}", title: "{title}", "{text}" }
            }
        }
        End::Spare(cpu, memory) => {
            let cells = [cpu, memory].map(|spare| match spare {
                Some(spare) => rsx! {
                    span { "{spare}" }
                },
                None => rsx! {
                    span { class: "z", "–" }
                },
            });
            rsx! {
                span { class: "rsz-over", {cells.into_iter()} }
            }
        }
        End::Text(text) => rsx! {
            span { class: "rsz-why", title: "{text}", "{text}" }
        },
    }
}

/// A folded line: a click shows its rows.
fn fold(view: &View, group: Group, title: &str, text: &str, open: bool, on: bool) -> Element {
    let key = crate::sizing::group_id(group);
    let stop = Stop {
        id: key.to_string(),
        open,
        on: StopOn::Group(group),
    };
    let mut mounted_rows = view.handles.issue_rows;
    let click_view = view.clone();
    let mut class = String::from("rsz-fold");
    for (is, name) in [(open, " open"), (on, " on")] {
        if is {
            class.push_str(name);
        }
    }
    rsx! {
        button {
            key: "{key}",
            class: "{class}",
            r#type: "button",
            tabindex: "-1",
            "aria-expanded": if open { "true" } else { "false" },
            "aria-current": if on { "true" },
            onmounted: move |event| {
                mounted_rows.write().insert(key.to_string(), event.data());
            },
            onclick: move |_| {
                let stop = stop.clone();
                click_view
                    .update(move |ui| {
                        crate::sizing::toggle(ui, &stop);
                        Vec::new()
                    })
            },
            span { class: "rsz-chev", {icons::chevron_right(13)} }
            span { class: "rsz-title",
                b { "{title}" }
                span { "{text}" }
            }
        }
    }
}

// ---------------------------------------------------------------- the unfolded row

fn draw_panel(view: &View, row: &Row, panel: &Panel) -> Element {
    let catalog = view.catalog();
    let key = panel_key(&row.id);
    let mount_key = key.clone();
    let row_key = row.id.clone();
    let handles = view.handles;
    let mut mounted_rows = handles.issue_rows;
    let head = [
        catalog.text(keys::CONTAINER),
        String::new(),
        catalog.text(keys::USED),
        catalog.text(kd_catalog::usage::keys::REQUESTED),
        catalog.text(keys::PROPOSED),
        catalog.text(kd_catalog::usage::keys::LIMIT),
    ];
    let containers: Vec<Element> = panel
        .containers
        .iter()
        .map(|container| draw_container(view, container))
        .collect();
    let notes: Vec<Element> = panel
        .notes
        .iter()
        .enumerate()
        .map(|(index, Note { strong, text })| {
            rsx! {
                p { key: "{index}",
                    if !strong.is_empty() {
                        b { "{strong}" }
                    }
                    "{text}"
                }
            }
        })
        .collect();
    let side = draw_side(view, row, &panel.side);
    let class = if panel.side == Side::Nothing {
        "rsz-open whole"
    } else {
        "rsz-open"
    };
    rsx! {
        div {
            key: "{key}",
            class: class,
            role: "listitem",
            onmounted: move |event| {
                mounted_rows.write().insert(mount_key.clone(), event.data());
                reveal_panel(handles, &row_key);
            },
            div { class: "rsz-what",
                table { class: "rsz-t",
                    thead {
                        tr {
                            for (index , title) in head.into_iter().enumerate() {
                                th { key: "{index}", scope: "col", "{title}" }
                            }
                        }
                    }
                    {containers.into_iter()}
                }
                div { class: "rsz-notes", {notes.into_iter()} }
            }
            {side}
        }
    }
}

fn draw_container(view: &View, container: &ContainerRow) -> Element {
    let catalog = view.catalog();
    let added = container.added.then(|| catalog.text(keys::ADDED));
    let cpu = cells(view, &container.cpu);
    let memory = cells(view, &container.memory);
    let cpu_name = catalog.column(SortColumn::Cpu);
    let memory_name = catalog.column(SortColumn::Memory);
    rsx! {
        tbody { key: "{container.name}",
            tr {
                th { class: "n", scope: "rowgroup", rowspan: "2", title: "{container.name}",
                    span { "{container.name}" }
                    if let Some(added) = added {
                        " "
                        span { class: "rsz-tag", "{added}" }
                    }
                }
                td { class: "k", "{cpu_name}" }
                {cpu}
            }
            tr {
                td { class: "k", "{memory_name}" }
                {memory}
            }
        }
    }
}

fn cells(view: &View, cells: &Cells) -> Element {
    let catalog = view.catalog();
    let tone = tone_class(cells.tone);
    let (proposed, class) = match &cells.proposed {
        Proposed::New(value) => (value.clone(), "now"),
        Proposed::Same => (catalog.text(keys::SAME), "same"),
        Proposed::None => ("–".to_string(), "same"),
    };
    let no_limit = catalog.text(kd_catalog::usage::keys::NO_LIMIT);
    rsx! {
        td { class: tone, "{cells.used}" }
        td { "{cells.asked}" }
        td { class: class, "{proposed}" }
        td { class: if cells.limit.is_none() { "same" },
            if let Some(limit) = &cells.limit {
                "{limit}"
            } else {
                "{no_limit}"
            }
            if let Some(limit) = &cells.new_limit {
                " → "
                span { class: "now", "{limit}" }
            }
        }
    }
}

/// The YAML as one text.
fn yaml_text(lines: &[(String, bool)]) -> String {
    let lines: Vec<&str> = lines.iter().map(|(line, _)| line.as_str()).collect();
    lines.join("\n")
}

/// The YAML with its two buttons, or why there is none.
fn draw_side(view: &View, row: &Row, side: &Side) -> Element {
    let lines = match side {
        Side::Nothing => return rsx! {},
        Side::Text(text) => {
            return rsx! {
                div { class: "rsz-side",
                    p { class: "rsz-none", role: "status", "{text}" }
                }
            };
        }
        Side::Yaml(lines) => lines,
    };
    let catalog = view.catalog();
    let label = catalog.text(keys::YAML);
    let copy_label = catalog.text(keys::COPY);
    let copied = super::banner::copied_text(view, YAML_ID, &yaml_text(lines));
    let last = lines.len().saturating_sub(1);
    let text = lines.iter().enumerate().map(|(index, (line, changed))| {
        let end = if index == last { "" } else { "\n" };
        rsx! {
            if *changed {
                b { key: "{index}", "{line}{end}" }
            } else {
                span { key: "{index}", "{line}{end}" }
            }
        }
    });
    let copy_view = view.clone();
    rsx! {
        div { class: "rsz-side",
            pre { id: YAML_ID, class: "rsz-yaml selectable", "aria-label": "{label}", {text} }
            div { class: "rsz-acts",
                button {
                    class: "btn small primary",
                    r#type: "button",
                    onclick: move |_| copy_view.update(|_| vec![crate::keys::Effect::CopySizing]),
                    {icons::copy(14)}
                    "{copy_label}"
                    span { class: "kbd", "aria-hidden": "true", "c" }
                }
                {edit(view, row)}
                if let Some(copied) = copied {
                    span { class: "copied", role: "status", "{copied}" }
                }
            }
        }
    }
}

/// "Edit…", under the gate of every edit.
fn edit(view: &View, row: &Row) -> Element {
    let label = view.catalog().text(keys::EDIT);
    let reason = crate::protected::edit_block(&view.frame, &view.data.protected, &row.key)
        .map(|(code, params)| super::protected::reason_text(view, code, &params));
    let disabled = reason.is_some();
    let workload = crate::sizing::shown(view.data.sizing.as_deref(), view.ui.prometheus.as_ref())
        .and_then(|report| {
            report
                .workloads
                .iter()
                .find(|workload| workload.key == row.key)
        })
        .cloned();
    let kinds = std::sync::Arc::clone(&view.frame.kinds);
    let click_view = view.clone();
    rsx! {
        button {
            class: "btn small",
            r#type: "button",
            disabled: disabled,
            title: reason,
            onclick: move |_| {
                let Some(workload) = workload.clone() else {
                    return;
                };
                let kinds = std::sync::Arc::clone(&kinds);
                click_view.update(move |ui| crate::sizing::edit(ui, &workload, &kinds))
            },
            {icons::pencil(14)}
            "{label}"
        }
    }
}
