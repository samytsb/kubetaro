//! The page "Scan results" (X1 to X8 of `docs/behaviour.md`): its filter row, the answer in
//! one sentence, and the images that have a fix first; under an unfolded row the packages to
//! update. What it asks and its words are in [`crate::scans`]. Nothing here is red or green: a vulnerability is not a
//! breakdown, and no report is not good news.

use dioxus::html::geometry::PixelsVector2D;
use dioxus::prelude::*;
use kd_api::scans::ScansReport;
use kd_catalog::lists::keys as list_keys;
use kd_catalog::scans::keys;

use super::{View, icons};
use crate::clipboard;
use crate::keys::Effect;
use crate::scans::{
    FixCell, FlawId, Floor, Fold, GapText, ImagePanel, ImageRow, Line, Note, Num, ObjectRow,
    Packages, Page, Shown, Stop, Unfolded,
};
use crate::state::{Region, UiState};

/// How many grey rows stand for the list before the first answer.
const SKELETON_ROWS: usize = 6;

/// The DOM id of the page in Markdown, where the webview copies it.
const MARKDOWN_ID: &str = "scn-markdown";

/// What the page shows, from the state of the last render or of a key.
fn shown(view: &View, ui: &UiState) -> Option<Shown> {
    let report = report(view)?;
    crate::scans::page(view.catalog(), report, &ui.scans, view.frame.now)
}

/// The rows for the keyboard, while the page has the focus.
pub fn stops(view: &View) -> Vec<Stop> {
    shown(view, &view.state.peek())
        .and_then(Shown::page)
        .map(|page| crate::scans::stops(&page))
        .unwrap_or_default()
}

fn report(view: &View) -> Option<&ScansReport> {
    view.data.scans.as_deref()
}

// ---------------------------------------------------------------- the page

/// The page: its filter row, then the answer.
pub fn screen(view: &View) -> Element {
    let mut handle = view.handles.table;
    let focus_on_mount = view.ui.focus == Region::Table && !view.ui.picker.open;
    let mut scroll = view.handles.scans_scroll;
    let focus_view = view.clone();
    let shown = shown(view, &view.ui);
    let class = if view.ui.focus == Region::Table {
        "center scn on-slab has-focus"
    } else {
        "center scn on-slab"
    };
    let content = match &shown {
        Some(Shown::Page(page)) => answer(view, page),
        Some(Shown::Nothing(title, note)) => rsx! {
            div { class: "empty", role: "status",
                p { class: "empty-title", "{title}" }
                p { class: "empty-note", "{note}" }
            }
        },
        None => skeleton(view),
    };
    let page = shown.as_ref().and_then(|shown| match shown {
        Shown::Page(page) => Some(&**page),
        Shown::Nothing(..) => None,
    });
    rsx! {
        main {
            class: "{class}",
            tabindex: "-1",
            onmounted: move |event| {
                let element = event.data();
                handle.set(Some(element.clone()));
                spawn(async move {
                    if focus_on_mount {
                        let _ = element.set_focus(true).await;
                    }
                });
            },
            // Not reactive: only the next mount of the list reads it ([`place`]).
            onscroll: move |event| scroll.set(event.scroll_top()),
            onfocus: move |_| {
                focus_view
                    .update(|ui| {
                        ui.focus = Region::Table;
                        Vec::new()
                    })
            },
            {filter_row(view, page)}
            {content}
        }
    }
}

/// Puts the page where it was (back from the detail of an object).
fn place(view: &View) {
    let top = *view.handles.scans_scroll.peek();
    let Some(scroller) = view.handles.table.peek().clone() else {
        return;
    };
    spawn(async move {
        let _ = scroller
            .scroll(PixelsVector2D::new(0.0, top), ScrollBehavior::Instant)
            .await;
    });
}

/// Grey bars where the rows will be, before the first answer.
fn skeleton(view: &View) -> Element {
    let label = view.catalog().text(keys::READING);
    rsx! {
        div { class: "scn-wait skeleton", "aria-busy": "true", "aria-label": "{label}",
            for index in 0..SKELETON_ROWS {
                div { key: "{index}", class: "scn-bone",
                    span { class: "sk-dot" }
                    span { class: "sk-bar w{index}" }
                    span { class: "sk-bar meta" }
                }
            }
        }
    }
}

// ---------------------------------------------------------------- the filter row

/// The namespaces, the severities, the copy, and when the reports were read.
fn filter_row(view: &View, page: Option<&Page>) -> Element {
    let mut bar = view.handles.filter_row;
    let filters = page.map(|_| {
        rsx! {
            {floors(view)}
            {fixable(view)}
        }
    });
    let copy = page.map(|_| copy_button(view));
    rsx! {
        div { class: "fbar", onmounted: move |event| bar.set(Some(event.data())),
            {super::lists::namespace_token(view)}
            {filters}
            div { class: "fbar-right", {copy} {read_at(view)} }
        }
    }
}

/// "Tout | Critiques et hautes | Critiques".
fn floors(view: &View) -> Element {
    let catalog = view.catalog();
    let label = catalog.text(keys::COL_SEVERITY);
    let buttons: Vec<Element> = Floor::ALL
        .into_iter()
        .enumerate()
        .map(|(index, floor)| {
            let text = catalog.text(floor.key());
            let on = view.ui.scans.floor == floor;
            let click_view = view.clone();
            rsx! {
                button {
                    key: "{index}",
                    class: if on { "on" } else { "" },
                    r#type: "button",
                    "aria-pressed": if on { "true" } else { "false" },
                    onclick: move |_| {
                        click_view
                            .update(move |ui| {
                                crate::scans::set_floor(ui, floor);
                                Vec::new()
                            })
                    },
                    "{text}"
                }
            }
        })
        .collect();
    rsx! {
        div { class: "segm", role: "group", "aria-label": "{label}", {buttons.into_iter()} }
    }
}

/// "Avec un correctif" (`f`).
fn fixable(view: &View) -> Element {
    let catalog = view.catalog();
    let text = catalog.text(keys::FIXABLE);
    let title = catalog.text_with(list_keys::VIEW_TITLE, &[("view", &text), ("key", "f")]);
    let on = view.ui.scans.fixable;
    let click_view = view.clone();
    rsx! {
        div { class: "segm",
            button {
                class: if on { "on" } else { "" },
                r#type: "button",
                title: "{title}",
                "aria-pressed": if on { "true" } else { "false" },
                onclick: move |_| {
                    click_view
                        .update(|ui| {
                            crate::scans::toggle_fixable(ui);
                            Vec::new()
                        })
                },
                "{text}"
            }
        }
    }
}

/// "Copier en Markdown", then that it is copied.
fn copy_button(view: &View) -> Element {
    let label = view.catalog().text(keys::COPY);
    let copied = super::banner::copied_text(view, MARKDOWN_ID, &reading(view));
    let source = clipboard::COPIES_IN_WEBVIEW
        .then(|| markdown(view, &view.ui))
        .flatten();
    let click_view = view.clone();
    rsx! {
        if let Some(copied) = copied {
            span { class: "copied", role: "status", "{copied}" }
        }
        button {
            class: "btn small scn-quiet",
            r#type: "button",
            onclick: move |_| click_view.update(|_| vec![Effect::CopyScans]),
            {icons::copy(14)}
            "{label}"
            span { class: "kbd", "aria-hidden": "true", "y" }
        }
        if let Some(source) = source {
            pre { id: MARKDOWN_ID, class: "vh", "aria-hidden": "true", "{source}" }
        }
    }
}

fn markdown(view: &View, ui: &UiState) -> Option<String> {
    crate::scans::copy::markdown(
        view.catalog(),
        report(view)?,
        &ui.scans,
        view.frame.context_name(),
        view.frame.now,
    )
}

/// Copies the page in Markdown, then says so.
pub fn copy(view: &View) {
    let text = markdown(view, &view.state.peek());
    if text.is_none() {
        return;
    }
    if clipboard::COPIES_IN_WEBVIEW {
        super::banner::copy_element_text(MARKDOWN_ID);
    } else if !text.is_some_and(|text| clipboard::copy_text(&text)) {
        return;
    }
    note_copy(view);
}

/// The page is in the clipboard: its button says so.
pub(super) fn note_copy(view: &View) {
    super::banner::note_copied(view, MARKDOWN_ID, &reading(view));
}

/// What the page shows, for its note ([`crate::state::CopiedText`]): when the lists were read,
/// and how many whole reports since.
fn reading(view: &View) -> String {
    let read = report(view).map(|report| (report.read_at, report.images_read));
    format!("{read:?}")
}

/// "Lu à 14:06" and the button that reads the reports again.
fn read_at(view: &View) -> Element {
    let catalog = view.catalog();
    let report = report(view);
    let whole = report.is_some_and(|report| report.reading_whole);
    let reading = whole || report.is_none_or(|report| report.reading);
    let progress = report.map(|report| report.images_read);
    let text = match (report.and_then(|report| report.read_at), progress) {
        (Some(_), Some(progress)) if whole && progress.total > 0 => {
            let values = [progress.read, progress.total].map(|n| catalog.count(u64::from(n)));
            let values = [("read", &*values[0]), ("total", &*values[1])];
            catalog.text_with(keys::READING_WHOLE, &values)
        }
        (Some(at), _) if !reading => {
            let time = catalog.date_time(at, view.frame.now);
            catalog.text_with(kd_catalog::rights::keys::READ_AT, &[("time", &time)])
        }
        _ if reading => catalog.text(keys::READING),
        _ => String::new(),
    };
    let label = catalog.text(keys::REFRESH);
    let title = catalog.text_with(list_keys::VIEW_TITLE, &[("view", &label), ("key", "r")]);
    let click_view = view.clone();
    rsx! {
        div { class: "scn-read",
            span { role: "status", "{text}" }
            {again(&label, &title, reading, move || click_view.update(|_| crate::scans::refresh()))}
        }
    }
}

/// The button that reads again: dimmed while it reads, never disabled, so that it keeps the
/// focus.
pub(super) fn again(
    label: &str,
    title: &str,
    reading: bool,
    click: impl Fn() + 'static,
) -> Element {
    rsx! {
        button {
            class: "scn-again",
            r#type: "button",
            title: "{title}",
            "aria-label": "{label}",
            "aria-disabled": if reading { "true" },
            onclick: move |_| {
                if !reading {
                    click();
                }
            },
            {icons::sync(15)}
        }
    }
}

// ---------------------------------------------------------------- the answer

fn answer(view: &View, page: &Page) -> Element {
    let current = crate::scans::current_id(page, &view.ui.scans);
    let lines: Vec<Element> = page
        .lines
        .iter()
        .enumerate()
        .map(|(index, line)| draw_line(view, index, line, current.as_deref()))
        .collect();
    let facts = page.facts.join(" ");
    let rows = |line: &Line| matches!(line, Line::Image(_));
    let head = page.lines.iter().any(rows).then(|| head(view));
    let place_view = view.clone();
    let limits = page.limits.join(" ");
    let list = rsx! {
        div {
            class: "scn-list",
            role: "list",
            onmounted: move |_| place(&place_view),
            {lines.into_iter()}
        }
    };
    rsx! {
        {gaps(view, &page.gaps, "scn-command")}
        div { class: "scn-top",
            p { class: "scn-lede", role: "status", "{page.lede}" }
            if !facts.is_empty() {
                p { class: "scn-facts", "{facts}" }
            }
        }
        {head}
        {list}
        div { class: "scn-limits",
            p { "{limits}" }
        }
    }
}

/// The titles of the columns.
fn head(view: &View) -> Element {
    let columns = [
        ("", keys::COL_IMAGE),
        ("", keys::COL_RUNS),
        ("scn-num", keys::COL_CRITICAL),
        ("scn-num", keys::COL_HIGH),
        ("scn-after", keys::FIXABLE),
        ("scn-age", keys::COL_AGE),
    ];
    let columns = columns
        .into_iter()
        .enumerate()
        .map(|(index, (class, key))| {
            let text = view.catalog().text(key);
            rsx! {
                span { key: "{index}", class: class, title: "{text}", "{text}" }
            }
        });
    rsx! {
        div { class: "scn-head scn-grid", "aria-hidden": "true",
            span {}
            {columns}
        }
    }
}

/// What was not read, each with the command that says the same.
pub(super) fn gaps(view: &View, gaps: &[GapText], prefix: &str) -> Option<Element> {
    if gaps.is_empty() {
        return None;
    }
    let title = view.catalog().text(keys::INCOMPLETE);
    let copy = view.catalog().text(kd_catalog::keys::ACTION_COPY);
    let rows: Vec<Element> = gaps
        .iter()
        .enumerate()
        .map(|(index, gap)| {
            let id = format!("{prefix}-{index}");
            let command = gap.command.as_deref();
            let copied =
                command.and_then(|command| super::banner::copied_text(view, &id, command));
            let click_view = view.clone();
            let click_id = id.clone();
            let click_text = command.unwrap_or_default().to_string();
            rsx! {
                div { key: "{index}", class: "scn-gap",
                    div {
                        p {
                            b { "{gap.what}" }
                            " {gap.why}"
                        }
                        if let Some(command) = &gap.command {
                            code { id: "{id}", class: "selectable", "{command}" }
                        }
                    }
                    if let Some(copied) = copied {
                        span { class: "copied", role: "status", "{copied}" }
                    }
                    if gap.command.is_some() {
                        button {
                            class: "btn small",
                            r#type: "button",
                            onclick: move |_| super::banner::copy_command(&click_view, &click_id, &click_text),
                            "{copy}"
                        }
                    }
                }
            }
        })
        .collect();
    Some(rsx! {
        section { class: "scn-gaps", "aria-label": "{title}", {rows.into_iter()} }
    })
}

fn draw_line(view: &View, index: usize, line: &Line, current: Option<&str>) -> Element {
    match line {
        Line::Section(title, count) => {
            let count = u64::try_from(*count).unwrap_or(u64::MAX);
            let count = view.catalog().count(count);
            rsx! {
                h2 { key: "section-{index}", class: "scn-sec",
                    "{title}"
                    span { class: "c", "{count}" }
                }
            }
        }
        Line::Image(row) => {
            let cells = image_cells(view, row);
            let panel = row.panel.as_ref().map(|panel| image_panel(view, panel));
            draw_row(view, &row.id, &row.on, cells, panel, current)
        }
        Line::Fold(fold) => draw_fold(view, fold, current),
        Line::Text(text) => rsx! {
            p { key: "text-{index}", class: "scn-text", "{text}" }
        },
        Line::Left(text, more) => rsx! {
            div { key: "left-{index}", class: "scn-line",
                p { class: "scn-text", "{text}" }
                {read_more(view, more.as_deref())}
            }
        },
    }
}

/// "En lire 20 de plus", "Lire la suite".
fn read_more(view: &View, label: Option<&str>) -> Option<Element> {
    let label = label?;
    let click_view = view.clone();
    Some(rsx! {
        button {
            class: "btn small",
            r#type: "button",
            onclick: move |_| click_view.update(|_| crate::scans::read_more()),
            "{label}"
        }
    })
}

/// A row of the list: a click unfolds it.
fn draw_row(
    view: &View,
    id: &str,
    on: &Unfolded,
    cells: Element,
    panel: Option<Element>,
    current: Option<&str>,
) -> Element {
    let is_current = current == Some(id);
    let open = panel.is_some();
    let mut class = String::from("scn-row scn-grid");
    for (is, name) in [(open, " open"), (is_current, " on")] {
        if is {
            class.push_str(name);
        }
    }
    let mount_id = id.to_string();
    let mut mounted_rows = view.handles.issue_rows;
    let click_view = view.clone();
    let on = on.clone();
    rsx! {
        div {
            key: "{id}",
            class: "{class}",
            role: "listitem",
            "aria-current": if is_current { "true" },
            "aria-expanded": if open { "true" } else { "false" },
            onmounted: move |event| {
                mounted_rows.write().insert(mount_id.clone(), event.data());
            },
            onclick: move |_| {
                let on = on.clone();
                click_view
                    .update(move |ui| {
                        crate::scans::toggle_row(ui, &on);
                        Vec::new()
                    })
            },
            span { class: "scn-chev", {icons::chevron_right(13)} }
            {cells}
        }
        {panel}
    }
}

fn number(num: &Num, strong: bool) -> Element {
    let class = match (num.quiet, strong) {
        (true, _) => "scn-num z",
        (false, true) => "scn-num w",
        (false, false) => "scn-num",
    };
    rsx! {
        span { class: class, "{num.text}" }
    }
}

fn image_cells(view: &View, row: &ImageRow) -> Element {
    let old = row.old.then(|| {
        let catalog = view.catalog();
        (catalog.text(keys::OLD), catalog.text(keys::OLD_TITLE))
    });
    let fix = match &row.fix {
        FixCell::Of(text, fill) => {
            let fill = fill * 100.0;
            rsx! {
                span { class: "scn-fix",
                    span { class: "use-bar scn-bar", "aria-hidden": "true",
                        i { width: "{fill:.1}%" }
                    }
                    span { class: "of", "{text}" }
                }
            }
        }
        FixCell::Text(text) => rsx! {
            span { class: "scn-fix none", title: "{text}", "{text}" }
        },
    };
    rsx! {
        span { class: "scn-name", title: "{row.title}",
            span { class: "reg", "{row.registry}" }
            b { "{row.name}" }
            "{row.tag}"
        }
        span { class: "scn-who", title: "{row.runs}",
            "{row.runs}"
            if let Some(more) = &row.runs_more {
                span { class: "scn-rest", "{more}" }
            }
        }
        {number(&row.critical, true)}
        {number(&row.high, false)}
        {fix}
        span { class: "scn-age",
            "{row.age}"
            if let Some((tag, title)) = old {
                span { class: "scn-tag", title: "{title}", "{tag}" }
            }
        }
    }
}

/// "warning", "not checked", and what that means.
pub(super) fn tag(tag: Option<&(String, String)>) -> Option<Element> {
    let (tag, title) = tag?;
    Some(rsx! {
        span { class: "scn-tag", title: "{title}", "{tag}" }
    })
}

/// A folded line: a click shows its rows.
fn draw_fold(view: &View, fold: &Fold, current: Option<&str>) -> Element {
    let id = fold.group.id();
    let group = fold.group;
    let on = current == Some(id);
    let mut mounted_rows = view.handles.issue_rows;
    let click_view = view.clone();
    let count = view
        .catalog()
        .count(u64::try_from(fold.count).unwrap_or(u64::MAX));
    rsx! {
        div { key: "{id}", class: "scn-line",
            button {
                class: fold_class(fold.open, on),
                r#type: "button",
                tabindex: "-1",
                "aria-expanded": if fold.open { "true" } else { "false" },
                "aria-current": if on { "true" },
                onmounted: move |event| {
                    mounted_rows.write().insert(id.to_string(), event.data());
                },
                onclick: move |_| {
                    click_view
                        .update(move |ui| {
                            crate::scans::toggle_group(ui, group);
                            Vec::new()
                        })
                },
                span { class: "scn-chev", {icons::chevron_right(13)} }
                span { class: "scn-title",
                    b {
                        "{fold.title}"
                        i { class: "c", "{count}" }
                    }
                    span { "{fold.text}" }
                }
            }
            {read_more(view, fold.more.as_deref())}
        }
    }
}

pub(super) fn fold_class(open: bool, on: bool) -> String {
    let mut class = String::from("scn-fold");
    for (is, name) in [(open, " open"), (on, " on")] {
        if is {
            class.push_str(name);
        }
    }
    class
}

// ---------------------------------------------------------------- what a row unfolds

/// A sentence, its beginning stronger.
pub(super) fn note(index: usize, note: &Note) -> Element {
    rsx! {
        p { key: "{index}",
            if !note.strong.is_empty() {
                b { "{note.strong}" }
                if !note.text.is_empty() && !note.strong.ends_with(' ') {
                    " "
                }
            }
            "{note.text}"
        }
    }
}

/// The identifier of a vulnerability: a link to its page on a site of the list
/// ([`kd_api::scans::flaw_link`]), that a click opens in the browser.
pub(super) fn flaw_id(flaw: &FlawId) -> Element {
    match &flaw.link {
        Some(link) => rsx! {
            a { class: "scn-cve", href: "{link}", rel: "noreferrer", title: "{link}", "{flaw.id}" }
        },
        None => rsx! {
            span { class: "scn-id", title: "{flaw.id}", "{flaw.id}" }
        },
    }
}

fn image_panel(view: &View, panel: &ImagePanel) -> Element {
    let catalog = view.catalog();
    let head = [
        ("p", keys::PACKAGE),
        ("v", keys::INSTALLED),
        ("v", keys::FIXED_IN),
        ("n", keys::COL_CRITICAL),
        ("n", keys::COL_HIGH),
        ("", keys::WORST),
    ]
    .map(|(class, key)| (class, catalog.text(key)));
    let groups: Vec<Element> = panel
        .packages
        .iter()
        .enumerate()
        .map(|(index, packages)| draw_packages(index, packages))
        .collect();
    let notes = panel
        .notes
        .iter()
        .enumerate()
        .map(|(index, own)| note(index, own));
    let runs: Vec<Element> = panel.runs.iter().map(|run| draw_run(view, run)).collect();
    let runs_title = catalog.text(keys::COL_RUNS);
    let class = if runs.is_empty() {
        "scn-open whole"
    } else {
        "scn-open"
    };
    rsx! {
        div { class: class, role: "listitem",
            div { class: "scn-what",
                if !groups.is_empty() {
                    table { class: "scn-t scn-pk",
                        thead {
                            tr {
                                for (index , (class , title)) in head.into_iter().enumerate() {
                                    th { key: "{index}", class: class, scope: "col", "{title}" }
                                }
                            }
                        }
                        {groups.into_iter()}
                    }
                }
                div { class: "scn-notes", {notes} }
            }
            if !runs.is_empty() {
                div { class: "scn-side",
                    h3 { "{runs_title}" }
                    {runs.into_iter()}
                    if let Some(more) = &panel.more {
                        p { class: "more-runs", "{more}" }
                    }
                }
            }
        }
    }
}

fn draw_packages(index: usize, packages: &Packages) -> Element {
    let rows = packages.rows.iter().enumerate().map(|(index, row)| {
        let count = |num: &Num, strong: bool| match (num.quiet, strong) {
            (true, _) => "n z",
            (false, true) => "n w",
            (false, false) => "n",
        };
        rsx! {
            tr { key: "{index}",
                th { scope: "row", title: "{row.name}", "{row.name}" }
                td { title: "{row.installed}", "{row.installed}" }
                td { class: "to", title: "{row.fixed}", "{row.fixed}" }
                td { class: count(&row.critical, true), "{row.critical.text}" }
                td { class: count(&row.high, false), "{row.high.text}" }
                td { class: "q", title: "{row.title}",
                    {flaw_id(&row.flaw)}
                    " {row.title}"
                }
            }
        }
    });
    rsx! {
        tbody { key: "{index}",
            tr {
                th { class: "from", colspan: "6", scope: "rowgroup",
                    b { "{packages.from.strong}" }
                    "{packages.from.text}"
                }
            }
            {rows}
        }
    }
}

/// A workload that runs the image.
fn draw_run(view: &View, run: &ObjectRow) -> Element {
    rsx! {
        p { key: "{run.id}", title: "{run.kind} {run.namespace}/{run.name}",
            {object_name(view, run)}
            span { "{run.namespace}" }
        }
    }
}

/// The name of an object: a click opens it, when the app has its page.
fn object_name(view: &View, object: &ObjectRow) -> Element {
    let Some(key) = object.key.clone() else {
        return rsx! {
            b { "{object.name}" }
        };
    };
    let current = view.ui.scans.selected.as_deref() == Some(&*object.id);
    let mut mounted_rows = view.handles.issue_rows;
    let mount_id = object.id.clone();
    let id = object.id.clone();
    let click_view = view.clone();
    let kinds = std::sync::Arc::clone(&view.frame.kinds);
    rsx! {
        button {
            class: if current { "scn-go on" } else { "scn-go" },
            r#type: "button",
            tabindex: "-1",
            "aria-current": if current { "true" },
            onmounted: move |event| {
                mounted_rows.write().insert(mount_id.clone(), event.data());
            },
            onclick: move |_| {
                let (id, key) = (id.clone(), key.clone());
                let kinds = std::sync::Arc::clone(&kinds);
                click_view.update(move |ui| crate::scans::open(ui, &id, key, &kinds))
            },
            "{object.name}"
        }
    }
}
