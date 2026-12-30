//! The page "Compliance" (X11 to X20 of `docs/behaviour.md`): its tabs in the main bar, its
//! filter row, the answer in one sentence, the rules by what has to be done, or who breaks them
//! by namespace; and the overview of a rule opened. What it asks and its words are in
//! [`crate::compliance`]; what changes a rule is drawn by [`super::compliance_orders`]. A rule
//! that is broken is not a breakdown: ink only, no ember, no green.

use dioxus::html::geometry::PixelsVector2D;
use dioxus::prelude::*;
use kd_api::ObjectKey;
use kd_api::compliance::{ComplianceReport, ExceptionFor, ModeFixed, PolicyRule};
use kd_api::detail::DetailView;
use kd_api::view::SortColumn;
use kd_catalog::compliance::keys;
use kd_catalog::lists::keys as list_keys;
use kd_catalog::scans::keys as scan_keys;

use super::actions::Offered;
use super::scans::{fold_class, gaps, tag};
use super::{View, compliance_orders as orders, icons, read_again};
use crate::actions::ObjectAction;
use crate::clipboard;
use crate::compliance::order;
use crate::compliance::rule::{Breaker, Card, ExceptionRow, Manager, PartRow, Removal, card};
use crate::compliance::{
    CheckRow, ComplianceTab, Count, DebtRow, DebtorRow, Fold, Keep, Line, Look, Mode, Page,
    PolicyRow, Shown, Stop, Unfolded,
};
use crate::keys::Effect;
use crate::scans::ObjectRow;
use crate::state::{Region, UiState};

/// How many grey rows stand for the list before the first answer.
const SKELETON_ROWS: usize = 6;

/// The DOM id of the page in Markdown, where the webview copies it.
const MARKDOWN_ID: &str = "rul-markdown";

/// What the page shows, from the state of the last render or of a key.
fn shown(view: &View, ui: &UiState) -> Option<Shown> {
    let report = report(view)?;
    crate::compliance::page(view.catalog(), report, &ui.compliance, view.frame.now)
}

/// The rows for the keyboard, while the page has the focus.
pub fn stops(view: &View) -> Vec<Stop> {
    shown(view, &view.state.peek())
        .and_then(Shown::page)
        .map(|page| crate::compliance::stops(&page))
        .unwrap_or_default()
}

/// The last answer of the host.
pub(super) fn report(view: &View) -> Option<&ComplianceReport> {
    view.data.compliance.as_deref()
}

/// The rule `key`, once it was read.
pub(super) fn rule<'a>(view: &'a View, key: &ObjectKey) -> Option<&'a PolicyRule> {
    crate::compliance::rule_of(report(view)?, key)
}

// ---------------------------------------------------------------- main bar

/// The tabs with their counts, in the main bar (`1` and `2`); none under a detail, nor where
/// the page only shows the checks of another tool.
pub fn tabs(view: &View) -> Option<Element> {
    let report = report(view).filter(|report| report.tools.manages())?;
    if view.ui.list_covered() {
        return None;
    }
    let catalog = view.catalog();
    let label = catalog.text(keys::TABS);
    let items = ComplianceTab::ALL
        .into_iter()
        .enumerate()
        .map(|(index, tab)| {
            let name = catalog.text(tab.key());
            let digit = (index + 1).to_string();
            let title =
                catalog.text_with(list_keys::VIEW_TITLE, &[("view", &name), ("key", &digit)]);
            let on = tab == view.ui.compliance.tab;
            let count = crate::compliance::tab_count(report, tab)
                .map(|count| catalog.count(u64::from(count)));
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
                                crate::compliance::set_tab(ui, tab);
                                Vec::new()
                            })
                    },
                    span { class: "n", "{name}" }
                    if let Some(count) = count {
                        span { class: "c", "{count}" }
                    }
                }
            }
        });
    Some(rsx! {
        div {
            class: "vtabs",
            role: "tablist",
            "aria-label": "{label}",
            // A press on a tab must not start a window drag.
            onmousedown: move |event| event.stop_propagation(),
            {items}
        }
    })
}

// ---------------------------------------------------------------- the page

/// The page: its filter row, then the answer.
pub fn screen(view: &View) -> Element {
    let mut handle = view.handles.table;
    let focus_on_mount = view.ui.focus == Region::Table && !view.ui.picker.open;
    let mut scroll = view.handles.compliance_scroll;
    let focus_view = view.clone();
    let shown = shown(view, &view.ui);
    let tab = view.ui.compliance.tab;
    let mut class = String::from("center scn rul on-slab");
    for (is, name) in [
        (tab == ComplianceTab::Who, " rul-by"),
        (view.ui.focus == Region::Table, " has-focus"),
    ] {
        if is {
            class.push_str(name);
        }
    }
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
    let ready = matches!(shown, Some(Shown::Page(_)));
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
            // Not reactive: only the next mount of a tab reads it ([`place`]).
            onscroll: move |event| scroll.set((tab, event.scroll_top())),
            onfocus: move |_| {
                focus_view
                    .update(|ui| {
                        ui.focus = Region::Table;
                        Vec::new()
                    })
            },
            {filter_row(view, ready)}
            {content}
        }
    }
}

/// Puts the page at its top for another tab, and where it was for the one it showed last (back
/// from a rule).
fn place(view: &View, tab: ComplianceTab) {
    let last = *view.handles.compliance_scroll.peek();
    let top = if last.0 == tab { last.1 } else { 0.0 };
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

/// The namespaces, the modes, a new rule, the copy, and when the rules were read.
fn filter_row(view: &View, ready: bool) -> Element {
    let mut bar = view.handles.filter_row;
    let manages = report(view).is_some_and(|report| report.tools.manages());
    let filters = (ready && manages).then(|| modes(view));
    let new = (ready && manages).then(|| orders::new_button(view));
    let copy = ready.then(|| copy_button(view));
    rsx! {
        div { class: "fbar", onmounted: move |event| bar.set(Some(event.data())),
            {super::lists::namespace_token(view)}
            {filters}
            div { class: "fbar-right", {new} {copy} {read_at(view)} }
        }
    }
}

/// "All | Block | Warn | Observe".
fn modes(view: &View) -> Element {
    let catalog = view.catalog();
    let label = catalog.text(keys::COL_MODE);
    let buttons = Keep::ALL.into_iter().enumerate().map(|(index, keep)| {
        let text = catalog.text(keep.key());
        let on = view.ui.compliance.keep == keep;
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
                            crate::compliance::set_keep(ui, keep);
                            Vec::new()
                        })
                },
                "{text}"
            }
        }
    });
    rsx! {
        div { class: "segm", role: "group", "aria-label": "{label}", {buttons} }
    }
}

/// "Copy as Markdown", then that it is copied.
fn copy_button(view: &View) -> Element {
    let label = view.catalog().text(scan_keys::COPY);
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
            onclick: move |_| click_view.update(|_| vec![Effect::CopyCompliance]),
            {icons::copy(14)}
            "{label}"
            span { class: "kbd", "aria-hidden": "true", "y" }
        }
        if let Some(source) = source {
            pre { id: MARKDOWN_ID, class: "copy-source selectable", "aria-hidden": "true", "{source}" }
        }
    }
}

fn markdown(view: &View, ui: &UiState) -> Option<String> {
    crate::compliance::copy::markdown(
        view.catalog(),
        report(view)?,
        &ui.compliance,
        view.frame.context_name(),
        view.frame.now,
    )
}

/// Copies the page in Markdown, then says so.
pub fn copy(view: &View) {
    let text = markdown(view, &view.state.peek());
    if let Some(text) = text {
        super::banner::copy_text(view, MARKDOWN_ID, &text, note_copy);
    }
}

/// The page is in the clipboard: its button says so.
pub(super) fn note_copy(view: &View) {
    super::banner::note_copied(view, MARKDOWN_ID, &reading(view));
}

/// What the page shows, for its note ([`crate::state::CopiedText`]): when the rules were read,
/// and how many whole reports since.
fn reading(view: &View) -> String {
    let read = report(view).map(|report| (report.read_at, report.reports_read));
    format!("{read:?}")
}

/// "Read at 14:06" and the button that reads again.
fn read_at(view: &View) -> Element {
    let catalog = view.catalog();
    let report = report(view);
    let whole = report.is_some_and(|report| report.reading_whole);
    let reading = whole || report.is_none_or(|report| report.reading);
    let text = match report.map(|report| (report.read_at, report.reports_read)) {
        Some((Some(_), progress)) if whole && progress.total > 0 => {
            let values = [progress.read, progress.total].map(|n| catalog.count(u64::from(n)));
            let values = [("read", &*values[0]), ("total", &*values[1])];
            catalog.text_with(scan_keys::READING_WHOLE, &values)
        }
        Some((Some(at), _)) if !reading => {
            let time = catalog.date_time(at, view.frame.now);
            catalog.text_with(kd_catalog::rights::keys::READ_AT, &[("time", &time)])
        }
        _ if reading => catalog.text(keys::READING),
        _ => String::new(),
    };
    let label = catalog.text(keys::REFRESH);
    let again = read_again(view, "scn-again", 15, &label, reading, |view| {
        view.update(|_| crate::compliance::refresh());
    });
    rsx! {
        div { class: "scn-read",
            span { role: "status", "{text}" }
            {again}
        }
    }
}

// ---------------------------------------------------------------- the answer

fn answer(view: &View, page: &Page) -> Element {
    let current = crate::compliance::current_id(page, &view.ui.compliance);
    let lines: Vec<Element> = page
        .lines
        .iter()
        .enumerate()
        .map(|(index, line)| draw_line(view, index, line, current.as_deref()))
        .collect();
    let facts = page.facts.join(" ");
    let rows = |line: &Line| matches!(line, Line::Rule(_) | Line::Debtor(_));
    let head = page.lines.iter().any(rows).then(|| head(view, page.tab));
    let tab = page.tab;
    let place_view = view.clone();
    let limits = page.limits.join(" ");
    // Another tab is another list: it starts at the top of the page.
    let list = rsx! {
        div {
            key: "{tab:?}",
            class: "scn-list",
            role: "list",
            onmounted: move |_| place(&place_view, tab),
            {lines.into_iter()}
        }
    };
    rsx! {
        {gaps(view, &page.gaps, "rul-command")}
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
fn head(view: &View, tab: ComplianceTab) -> Element {
    let columns: Vec<(&str, Option<&str>)> = match tab {
        ComplianceTab::Rules => vec![
            ("", Some(keys::COL_MODE)),
            ("", Some(scan_keys::COL_RULE)),
            ("", Some(scan_keys::COL_BROKEN_BY)),
            ("scn-num", Some(keys::COL_COUNT)),
            ("scn-num", Some(keys::COL_EXCEPTIONS)),
            ("rul-tool", Some(scan_keys::COL_TOOL)),
        ],
        ComplianceTab::Who => vec![
            ("", None),
            ("", Some(keys::COL_WORKLOAD)),
            ("", Some(keys::COL_BREAKS)),
            ("scn-num", Some(keys::COL_COUNT)),
        ],
    };
    let columns = columns
        .into_iter()
        .enumerate()
        .map(|(index, (class, key))| {
            let text = key.map(|key| view.catalog().text(key)).unwrap_or_default();
            rsx! {
                span { key: "{index}", class: class, title: "{text}", "{text}" }
            }
        });
    rsx! {
        div { class: "scn-head scn-grid", "aria-hidden": "true", {columns} }
    }
}

fn draw_line(view: &View, index: usize, line: &Line, current: Option<&str>) -> Element {
    match line {
        Line::Section(title, count) => {
            let count = u64::try_from(*count).unwrap_or(u64::MAX);
            let count = view.catalog().count(count);
            rsx! {
                h2 { key: "section-{index}", class: "scn-sec",
                    "{title} "
                    span { class: "c", "{count}" }
                }
            }
        }
        Line::Rule(row) => draw_rule(view, row, current),
        Line::Debtor(row) => {
            let panel = row
                .panel
                .as_ref()
                .map(|debts| debts_panel(view, row, debts));
            draw_unfolding(
                view,
                &row.id,
                &row.on,
                "scn-row scn-grid",
                debtor_cells(row),
                panel,
                current,
            )
        }
        Line::Check(row) => {
            let panel = row
                .panel
                .as_ref()
                .map(|(objects, more)| objects_panel(view, objects, more.as_deref()));
            draw_unfolding(
                view,
                &row.id,
                &row.on,
                "scn-row scn-grid rul-other",
                check_cells(row),
                panel,
                current,
            )
        }
        Line::Fold(fold) => draw_fold(view, fold, current),
        Line::Text(text) => rsx! {
            p { key: "text-{index}", class: "scn-text", "{text}" }
        },
        Line::Left(text, more) => {
            let click_view = view.clone();
            rsx! {
                div { key: "left-{index}", class: "scn-line",
                    p { class: "scn-text", "{text}" }
                    if let Some(more) = more {
                        button {
                            class: "btn small",
                            r#type: "button",
                            onclick: move |_| click_view.update(|_| crate::compliance::read_more()),
                            "{more}"
                        }
                    }
                }
            }
        }
    }
}

/// The icon of a look.
fn look_icon(look: Look) -> Option<Element> {
    Some(match look {
        Look::Block => icons::ban(14),
        Look::Warn => icons::chat(14),
        Look::Observe => icons::eye(14),
        Look::Off => icons::alert_circle(14),
        Look::Plain => return None,
    })
}

fn look_class(look: Look) -> &'static str {
    match look {
        Look::Block => "rul-mode block",
        Look::Warn => "rul-mode warn",
        Look::Off => "rul-mode off",
        Look::Observe => "rul-mode",
        Look::Plain => "rul-mode bare",
    }
}

/// The mode of a rule: its icon and its word.
pub(super) fn mode(mode: &Mode) -> Element {
    let icon = look_icon(mode.look);
    rsx! {
        span { class: look_class(mode.look), title: "{mode.text}",
            {icon}
            span { "{mode.text}" }
        }
    }
}

fn count(count: &Count) -> Element {
    rsx! {
        span { class: "rul-n",
            if count.num.quiet {
                "{count.num.text}"
            } else {
                b { "{count.num.text}" }
            }
            " {count.unit}"
        }
    }
}

/// A rule: a click opens it.
fn draw_rule(view: &View, row: &PolicyRow, current: Option<&str>) -> Element {
    let on = current == Some(&*row.id);
    let mut mounted_rows = view.handles.issue_rows;
    let mount_id = row.id.clone();
    let click_view = view.clone();
    let (id, key) = (row.id.clone(), row.key.clone());
    let title = format!("{} {}", row.name, row.title);
    let number = row.count.as_ref().map_or_else(|| rsx! { span {} }, count);
    let exceptions = if row.exceptions.quiet {
        "rul-ex z"
    } else {
        "rul-ex"
    };
    rsx! {
        div {
            key: "{row.id}",
            class: if on { "scn-row scn-grid on" } else { "scn-row scn-grid" },
            role: "listitem",
            "aria-current": if on { "true" },
            onmounted: move |event| {
                mounted_rows.write().insert(mount_id.clone(), event.data());
            },
            onclick: move |_| {
                let (id, key) = (id.clone(), key.clone());
                click_view.update(move |ui| crate::compliance::open_rule(ui, &id, key))
            },
            {mode(&row.mode)}
            span { class: "scn-name", title: "{title}",
                b { "{row.name}" }
                " "
                span { class: "t", "{row.title}" }
            }
            span { class: if row.why { "scn-who rul-why" } else { "scn-who" }, title: "{row.who}", "{row.who}" }
            {number}
            span { class: exceptions, "{row.exceptions.text}" }
            span { class: "rul-tool", "{row.tool}" }
        }
    }
}

/// A row that unfolds at a click.
fn draw_unfolding(
    view: &View,
    id: &str,
    on: &Unfolded,
    base: &str,
    cells: Element,
    panel: Option<Element>,
    current: Option<&str>,
) -> Element {
    let is_current = current == Some(id);
    let open = panel.is_some();
    let mut class = String::from(base);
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
                        crate::compliance::toggle_row(ui, &on);
                        Vec::new()
                    })
            },
            span { class: "scn-chev", {icons::chevron_right(13)} }
            {cells}
        }
        {panel}
    }
}

fn debtor_cells(row: &DebtorRow) -> Element {
    let breaks = row.breaks.iter().enumerate().map(|(index, (look, name))| {
        let icon = look_icon(*look);
        rsx! {
            span { key: "{index}", class: if *look == Look::Block { "block" } else { "" },
                {icon}
                "{name}"
            }
        }
    });
    let names: Vec<&str> = row.breaks.iter().map(|(_, name)| name.as_str()).collect();
    let title = names.join(", ");
    rsx! {
        span { class: "scn-name", title: "{row.kind} {row.name}",
            b { "{row.name}" }
            " "
            span { class: "t", "{row.kind}" }
        }
        span { class: "rul-broken", title: "{title}", {breaks} }
        {count(&row.count)}
    }
}

fn check_cells(row: &CheckRow) -> Element {
    let title = format!("{} {}", row.name, row.title);
    rsx! {
        span { class: "scn-name", title: "{title}",
            b { "{row.name}" }
            " "
            {tag(row.tag.as_ref())}
            " "
            span { class: "t", "{row.title}" }
        }
        span { class: "scn-who", title: "{row.who}", "{row.who}" }
        {count(&row.count)}
        span { class: "rul-ex z", "{row.severity}" }
        span { class: "rul-tool", title: "{row.tool}", "{row.tool}" }
    }
}

/// A folded line: a click shows its rows.
fn draw_fold(view: &View, fold: &Fold, current: Option<&str>) -> Element {
    let id = fold.group.id();
    let group = fold.group;
    let on = current == Some(id);
    let mut mounted_rows = view.handles.issue_rows;
    let click_view = view.clone();
    let count = u64::try_from(fold.count).unwrap_or(u64::MAX);
    let count = view.catalog().count(count);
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
                            crate::compliance::toggle_group(ui, group);
                            Vec::new()
                        })
                },
                span { class: "scn-chev", {icons::chevron_right(13)} }
                span { class: "scn-title",
                    b {
                        "{fold.title} "
                        i { class: "c", "{count}" }
                    }
                    span { "{fold.text}" }
                }
            }
        }
    }
}

// ---------------------------------------------------------------- what a row unfolds

/// A name that a click opens, a stop of the keyboard.
fn go(
    view: &View,
    id: &str,
    text: &str,
    click: impl Fn(&mut UiState) -> Vec<Effect> + Clone + 'static,
) -> Element {
    let current = view.ui.compliance.selected.as_deref() == Some(id);
    let mut mounted_rows = view.handles.issue_rows;
    let mount_id = id.to_string();
    let click_view = view.clone();
    rsx! {
        button {
            class: if current { "scn-go on" } else { "scn-go" },
            r#type: "button",
            tabindex: "-1",
            title: "{text}",
            "aria-current": if current { "true" },
            onmounted: move |event| {
                mounted_rows.write().insert(mount_id.clone(), event.data());
            },
            onclick: move |_| {
                let click = click.clone();
                click_view.update(move |ui| click(ui))
            },
            "{text}"
        }
    }
}

/// The name of an object: a click opens it, when the app has its page.
fn object_name(view: &View, object: &ObjectRow) -> Element {
    let Some(key) = object.key.clone() else {
        return rsx! {
            b { title: "{object.name}", "{object.name}" }
        };
    };
    let id = object.id.clone();
    let kinds = std::sync::Arc::clone(&view.frame.kinds);
    go(view, &object.id, &object.name, move |ui| {
        crate::compliance::open_object(ui, &id, key.clone(), &kinds)
    })
}

/// The rules a workload breaks, what each says of it, and the way to an exception.
fn debts_panel(view: &View, row: &DebtorRow, debts: &[DebtRow]) -> Element {
    let catalog = view.catalog();
    let head = [
        ("r", scan_keys::COL_RULE),
        ("m", keys::COL_MODE),
        ("", scan_keys::SAYS),
    ]
    .map(|(class, key)| (class, catalog.text(key)));
    let target = match &row.on {
        Unfolded::Debtor(Some(namespace), kind, name) => Some(ExceptionFor {
            namespace: namespace.clone(),
            workload: Some((kind.clone(), name.clone())),
        }),
        _ => None,
    };
    let rows = debts.iter().map(|debt| {
        let (id, key) = (debt.id.clone(), debt.key.clone());
        let name = go(view, &debt.id, &debt.name, move |ui| {
            crate::compliance::open_rule(ui, &id, key.clone())
        });
        let except = target
            .as_ref()
            .filter(|_| debt.except)
            .map(|target| orders::except_button(view, &debt.key, target));
        rsx! {
            tr { key: "{debt.id}",
                th { scope: "row", {name} }
                td { {mode(&debt.mode)} }
                td { class: "says", "{debt.says}" }
                td { class: "act", {except} }
            }
        }
    });
    let object = row.object.key.clone().map(|key| {
        let id = row.object.id.clone();
        let kinds = std::sync::Arc::clone(&view.frame.kinds);
        let label = view.catalog().open_kind(&row.kind);
        go(view, &row.object.id, &label, move |ui| {
            crate::compliance::open_object(ui, &id, key.clone(), &kinds)
        })
    });
    rsx! {
        div { class: "scn-open whole", role: "listitem",
            table { class: "scn-t rul-t",
                thead {
                    tr {
                        for (index , (class , title)) in head.into_iter().enumerate() {
                            th { key: "{index}", class: class, scope: "col", "{title}" }
                        }
                        th { class: "act" }
                    }
                }
                tbody { {rows} }
            }
            if let Some(object) = object {
                p { class: "rul-obj", {object} }
            }
        }
    }
}

/// "not checked", and what that means.
fn unchecked(view: &View) -> (String, String) {
    let catalog = view.catalog();
    (
        catalog.text(scan_keys::UNCHECKED),
        catalog.text(scan_keys::UNCHECKED_TITLE),
    )
}

/// The table of the objects that break a rule. `except`: the way to an exception, by row.
fn objects_table(
    view: &View,
    says: String,
    rows: &[(&ObjectRow, Option<Element>)],
    acts: bool,
) -> Element {
    let catalog = view.catalog();
    let head = [
        ("o", catalog.text(scan_keys::OBJECT)),
        ("k", catalog.text(scan_keys::OBJECT_KIND)),
        ("k", catalog.column(SortColumn::Namespace)),
        ("", says),
    ];
    let unchecked = unchecked(view);
    let rows = rows.iter().map(|(object, except)| {
        rsx! {
            tr { key: "{object.id}",
                th { scope: "row", {object_name(view, object)} }
                td { class: "q", title: "{object.kind}", "{object.kind}" }
                td { class: "q", title: "{object.namespace}", "{object.namespace}" }
                td { class: "says",
                    {tag(object.unchecked.then_some(&unchecked))}
                    " {object.says}"
                }
                if acts {
                    td { class: "act", {except.clone()} }
                }
            }
        }
    });
    rsx! {
        table { class: "scn-t rul-t",
            thead {
                tr {
                    for (index , (class , title)) in head.into_iter().enumerate() {
                        th { key: "{index}", class: class, scope: "col", "{title}" }
                    }
                    if acts {
                        th { class: "act" }
                    }
                }
            }
            tbody { {rows} }
        }
    }
}

/// The objects under a check the app only shows.
fn objects_panel(view: &View, objects: &[ObjectRow], more: Option<&str>) -> Element {
    let rows: Vec<_> = objects.iter().map(|object| (object, None)).collect();
    let says = view.catalog().text(scan_keys::SAYS);
    rsx! {
        div { class: "scn-open whole", role: "listitem",
            {objects_table(view, says, &rows, false)}
            if let Some(more) = more {
                p { class: "scn-note", "{more}" }
            }
        }
    }
}

// ---------------------------------------------------------------- a rule opened

/// Whether the detail of `key` is the one of a rule.
pub(super) fn is_rule(view: &View, key: &ObjectKey) -> bool {
    crate::compliance::is_rule(key, &view.frame.kinds)
}

/// The mode of a rule, in the place of the status of its detail. `None`: it is not a rule, or
/// it was not read yet.
pub(super) fn badge(view: &View, key: &ObjectKey) -> Option<Element> {
    if !is_rule(view, key) {
        return None;
    }
    let card = card(
        view.catalog(),
        report(view)?,
        rule(view, key)?,
        view.frame.now,
    );
    Some(mode(&card.mode))
}

/// The actions of the detail of `key`: for a rule its two own come first, disabled with their
/// reason, and "Edit" says it when the engine refuses any change.
pub(super) fn offered(view: &View, key: &ObjectKey, held: Vec<Offered>) -> Vec<Offered> {
    let catalog = view.catalog();
    let Some((report, own)) = report(view)
        .zip(rule(view, key))
        .filter(|_| is_rule(view, key))
    else {
        return held;
    };
    // A release being prepared has no bar: neither has a rule one of its own then.
    if held.is_empty() {
        return held;
    }
    let host = |action: ObjectAction| {
        crate::actions::block(&view.frame, &view.data.protected, key, action)
            .map(|(code, params)| super::protected::reason_text(view, code, &params))
    };
    let mine = [
        (ObjectAction::PolicyMode, order::mode_block(own)),
        (ObjectAction::PolicyExcept, order::except_block(report, own)),
    ]
    .map(|(action, reason)| {
        let reason = reason.map(|reason| catalog.text(reason));
        (action, reason.or_else(|| host(action)))
    });
    let refused =
        (own.fixed == Some(ModeFixed::NotApplied)).then(|| catalog.text(keys::FIXED_NOT_APPLIED));
    let held = held.into_iter().map(|(action, reason)| {
        let own = refused.clone().filter(|_| action == ObjectAction::Edit);
        (action, own.or(reason))
    });
    mine.into_iter().chain(held).collect()
}

/// The overview of a rule. `None`: it is not one, or the page did not read it (the overview of
/// any object then).
pub(super) fn overview(view: &View, detail: &DetailView) -> Option<Element> {
    let key = &detail.key;
    if !is_rule(view, key) {
        return None;
    }
    let first = report(view).is_none_or(|report| report.read_at.is_none() && report.reading);
    if first {
        return Some(skeleton(view));
    }
    let rule = rule(view, key)?;
    let card = card(view.catalog(), report(view)?, rule, view.frame.now);
    let labels = super::detail::labels_part(view, &detail.metadata);
    Some(draw_card(view, rule, &card, labels))
}

/// The title of a part of the overview, with how many it has.
fn part(title: String, count: Option<String>, body: Element) -> Element {
    rsx! {
        div { class: "osec",
            div { class: "sec",
                span { role: "heading", "aria-level": "3", "{title}" }
                if let Some(count) = count {
                    span { class: "rul-c", "{count}" }
                }
            }
            {body}
        }
    }
}

fn draw_card(view: &View, rule: &PolicyRule, card: &Card, labels: Element) -> Element {
    let catalog = view.catalog();
    let objects = (!card.breakers.is_empty()).then(|| {
        let count = catalog.count(u64::from(card.total));
        let body = breakers(view, rule, card, &card.breakers);
        let more = card.more.as_ref();
        let body = rsx! {
            {body}
            if let Some(more) = more {
                p { class: "scn-note rul-more", "{more}" }
            }
        };
        part(catalog.text(keys::SEC_OBJECTS), Some(count), body)
    });
    let unchecked = (!card.unchecked.is_empty()).then(|| {
        let count = catalog.count(u64::try_from(card.unchecked.len()).unwrap_or(u64::MAX));
        let body = breakers(view, rule, card, &card.unchecked);
        part(catalog.text(keys::SEC_UNCHECKED), Some(count), body)
    });
    let parts = (card.parts.len() > 1).then(|| {
        let count = catalog.count(u64::try_from(card.parts.len()).unwrap_or(u64::MAX));
        let body = parts(&card.parts);
        part(catalog.text(keys::SEC_PARTS), Some(count), body)
    });
    let exceptions = card.exceptions.as_ref().map(|exceptions| {
        let count = (!exceptions.is_empty())
            .then(|| catalog.count(u64::try_from(exceptions.len()).unwrap_or(u64::MAX)));
        let body = draw_exceptions(view, rule, exceptions);
        part(catalog.text(keys::SEC_EXCEPTIONS), count, body)
    });
    let targets = part(catalog.text(keys::SEC_TARGETS), None, targets(card));
    let manager = card
        .manager
        .as_ref()
        .map(|own| part(catalog.text(keys::SEC_MANAGER), None, manager(own)));
    let one = !super::detail::two_columns(view);
    rsx! {
        p { class: "rul-lede", role: "status", "{card.lede}" }
        for (index , line) in card.skipped.iter().enumerate() {
            p { key: "{index}", class: "rul-says selectable", "{line}" }
        }
        if !card.says.is_empty() {
            p { class: "rul-says selectable", "{card.says}" }
        }
        div { class: if one { "ov one" } else { "ov" },
            div { class: "ov-main",
                {objects}
                {unchecked}
                {parts}
            }
            div { class: "ov-side",
                {exceptions}
                {targets}
                {manager}
                {labels}
            }
        }
    }
}

/// The table of `objects`, those that break a rule or those nobody could check.
fn breakers(view: &View, rule: &PolicyRule, card: &Card, objects: &[Breaker]) -> Element {
    let rows: Vec<(&ObjectRow, Option<Element>)> = objects
        .iter()
        .map(|Breaker { row, except }| {
            let except = except.as_ref();
            (
                row,
                except.map(|target| orders::except_button(view, &rule.key, target)),
            )
        })
        .collect();
    let acts = rows.iter().any(|(_, except)| except.is_some());
    objects_table(view, card.says_of.clone(), &rows, acts)
}

fn parts(parts: &[PartRow]) -> Element {
    let rows = parts.iter().enumerate().map(|(index, own)| {
        rsx! {
            tr { key: "{index}",
                th { scope: "row", title: "{own.name}", "{own.name}" }
                td { {mode(&own.mode)} }
                td { class: "says", "{own.says}" }
            }
        }
    });
    rsx! {
        table { class: "scn-t rul-t rul-parts",
            tbody { {rows} }
        }
    }
}

fn draw_exceptions(view: &View, rule: &PolicyRule, exceptions: &[ExceptionRow]) -> Element {
    let catalog = view.catalog();
    if exceptions.is_empty() {
        let none = catalog.text(keys::EXC_NONE);
        return rsx! {
            p { class: "rul-none", "{none}" }
        };
    }
    let remove = catalog.text(keys::EXC_REMOVE);
    let offline = super::offline_reason(view);
    let dimmed = offline.is_some();
    let no_reason = catalog.text(keys::EXC_NO_REASON);
    let rows = exceptions.iter().enumerate().map(|(index, own)| {
        let button = own.remove.as_ref().map(|removal| {
            let click_view = view.clone();
            let (rule, removal): (ObjectKey, Removal) = (rule.key.clone(), removal.clone());
            let label = remove.clone();
            let title = offline.clone();
            rsx! {
                button {
                    class: "rul-lnk",
                    r#type: "button",
                    title,
                    "aria-disabled": if dimmed { "true" },
                    onclick: move |_| {
                        if !dimmed {
                            orders::remove(&click_view, &rule, &removal);
                        }
                    },
                    "{label}"
                }
            }
        });
        rsx! {
            div { key: "{index}", class: "rul-exc",
                div { class: "top",
                    b { title: "{own.who}", "{own.who}" }
                    span { class: "q", "{own.place}" }
                    {button}
                }
                match &own.reason {
                    Some(reason) => rsx! {
                        p { class: "selectable", "{reason}" }
                    },
                    None => rsx! {
                        p { class: "q", "{no_reason}" }
                    },
                }
                if let Some(off) = &own.off {
                    p { class: "off", "{off}" }
                }
                for (index , note) in own.notes.iter().enumerate() {
                    p { key: "{index}", class: "q", "{note}" }
                }
            }
        }
    });
    rsx! {
        div { {rows} }
    }
}

fn targets(card: &Card) -> Element {
    let notes = card.overrides.iter().chain(&card.narrowed).enumerate();
    rsx! {
        dl { class: "okv",
            for (index , (label , value)) in card.targets.iter().enumerate() {
                div { key: "{index}", class: "okv-row",
                    dt { "{label}" }
                    dd { "{value}" }
                }
            }
        }
        for (index , note) in notes {
            p { key: "{index}", class: "rul-none", "{note}" }
        }
    }
}

fn manager(manager: &Manager) -> Element {
    rsx! {
        dl { class: "okv",
            div { class: "okv-row",
                dt { "{manager.tool}" }
                dd { "{manager.what}" }
            }
        }
    }
}
