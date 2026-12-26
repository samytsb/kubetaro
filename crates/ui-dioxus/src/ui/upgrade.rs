//! The page "Before an upgrade" (U1 to U9 of `docs/behaviour.md`): its tabs in the main bar,
//! its filter row with the target, the answer in one sentence, what was not read, then the
//! versions on a line and one row per thing to settle or to check. Its rules and its words
//! are in [`crate::upgrade`]; the button that opens it, on the list of the Nodes, is here too
//! ([`nodes_button`]).

use dioxus::html::geometry::PixelsVector2D;
use dioxus::prelude::*;
use kd_api::upgrade::{UpgradeAnswer, UpgradeReport};
use kd_catalog::lists::keys as list_keys;
use kd_catalog::upgrade::keys;

use super::icons::frame::FrameIcon;
use super::{View, icons};
use crate::clipboard;
use crate::keys::{Effect, focus_region};
use crate::state::{Region, UiState};
use crate::upgrade::{
    Ask, Axis, Enter, Fold, GapText, Inside, Line, Object, Page, Part, Row, Shown, Tone, UpgradeTab,
};

/// How many grey rows stand for the page before its first data.
const SKELETON_ROWS: usize = 6;

/// The id of the hidden text "Copy as Markdown" copies where the webview copies.
const MARKDOWN_ID: &str = "upg-markdown";

fn report(view: &View) -> Option<&UpgradeReport> {
    view.data.upgrade.as_deref()
}

fn answer(view: &View) -> Option<&UpgradeAnswer> {
    report(view)?.answer.as_ref()
}

/// The page for the state `ui`.
fn words(view: &View, ui: &UiState) -> Option<Page> {
    crate::upgrade::page(
        view.catalog(),
        &view.frame.kinds,
        report(view)?,
        &ui.upgrade,
        view.frame.now,
    )
}

/// What the keyboard moves through, while the page has the focus.
pub fn shown(view: &View) -> Option<Shown> {
    let ui = view.state.peek();
    let answer = answer(view)?;
    Some(Shown {
        stops: crate::upgrade::stops(&words(view, &ui)?),
        target: answer.target,
        targets: answer.targets.clone(),
    })
}

// ---------------------------------------------------------------- main bar

/// The tabs, in the main bar, each with how many things it has (`1` to `5`); none under a
/// detail.
pub fn tabs(view: &View) -> Option<Element> {
    if view.ui.list_covered() {
        return None;
    }
    let catalog = view.catalog();
    let label = catalog.text(keys::TABS);
    let items: Vec<Element> = UpgradeTab::ALL
        .into_iter()
        .enumerate()
        .map(|(index, tab)| {
            let name = catalog.text(tab.key());
            let digit = (index + 1).to_string();
            let title =
                catalog.text_with(list_keys::VIEW_TITLE, &[("view", &name), ("key", &digit)]);
            let count = answer(view)
                .map(|answer| tab.count(answer))
                .filter(|count| *count > 0)
                .map(|count| catalog.count(count as u64));
            let on = view.ui.upgrade.tab == tab;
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
                                crate::upgrade::set_tab(ui, tab);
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
    let mut scroll = view.handles.upgrade_scroll;
    let tab = view.ui.upgrade.tab;
    let focus_view = view.clone();
    let class = if view.ui.focus == Region::Table {
        "center upg on-slab has-focus"
    } else {
        "center upg on-slab"
    };
    let content = match words(view, &view.ui) {
        Some(page) => draw(view, &page),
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
            {filter_row(view)}
            {content}
        }
    }
}

/// Puts the page at its top for another tab, and where it was for the one it showed last (back
/// from the detail of an object).
fn place(view: &View, tab: UpgradeTab) {
    let last = *view.handles.upgrade_scroll.peek();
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
        div { class: "upg-wait skeleton", "aria-busy": "true", "aria-label": "{label}",
            for index in 0..SKELETON_ROWS {
                div { key: "{index}", class: "upg-row wait",
                    span { class: "sk-dot" }
                    span { class: "sk-bar w{index}" }
                    span { class: "sk-bar meta" }
                }
            }
        }
    }
}

// ---------------------------------------------------------------- the filter row

/// The target, the copy, and when the cluster was read.
fn filter_row(view: &View) -> Element {
    let mut bar = view.handles.filter_row;
    rsx! {
        div { class: "fbar", onmounted: move |event| bar.set(Some(event.data())),
            {target_control(view)}
            div { class: "fbar-right", {copy_button(view)} {read_at(view)} }
        }
    }
}

/// "Passer de 1.31 à | 1.32 | 1.33 | 1.34" (`p` goes to the next one).
fn target_control(view: &View) -> Option<Element> {
    let answer = answer(view)?;
    let catalog = view.catalog();
    let current = answer.current.to_string();
    let from = catalog.text_with(keys::FROM, &[("current", &current)]);
    let label = catalog.text(keys::TARGET);
    let title = catalog.text_with(list_keys::VIEW_TITLE, &[("view", &label), ("key", "p")]);
    let buttons: Vec<Element> = answer
        .targets
        .iter()
        .map(|target| {
            let target = *target;
            // The one the user picked, while its answer is on its way.
            let on = view.ui.upgrade.target.unwrap_or(answer.target) == target;
            let click_view = view.clone();
            rsx! {
                button {
                    key: "{target}",
                    class: if on { "on" } else { "" },
                    r#type: "button",
                    "aria-pressed": if on { "true" } else { "false" },
                    onclick: move |_| {
                        click_view
                            .update(move |ui| {
                                crate::upgrade::set_target(ui, target);
                                Vec::new()
                            })
                    },
                    "{target}"
                }
            }
        })
        .collect();
    Some(rsx! {
        span { class: "upg-to", "{from}" }
        div { class: "segm", role: "group", "aria-label": "{label}", title: "{title}",
            {buttons.into_iter()}
        }
    })
}

/// "Copier en Markdown", then that it is copied.
fn copy_button(view: &View) -> Option<Element> {
    answer(view)?;
    let label = view.catalog().text(keys::COPY);
    let copied = super::banner::copied_text(view, MARKDOWN_ID, &reading(view));
    let source = clipboard::COPIES_IN_WEBVIEW
        .then(|| markdown(view))
        .flatten();
    let click_view = view.clone();
    Some(rsx! {
        if let Some(copied) = copied {
            span { class: "copied", role: "status", "{copied}" }
        }
        button {
            class: "btn small upg-quiet",
            r#type: "button",
            onclick: move |_| click_view.update(|_| vec![Effect::CopyUpgrade]),
            {icons::copy(14)}
            "{label}"
            span { class: "kbd", "y" }
        }
        if let Some(source) = source {
            pre { id: MARKDOWN_ID, class: "vh", "aria-hidden": "true", "{source}" }
        }
    })
}

fn markdown(view: &View) -> Option<String> {
    crate::upgrade::markdown(
        view.catalog(),
        &view.frame.kinds,
        report(view)?,
        view.frame.context_name(),
        view.frame.now,
    )
}

/// Copies the page in Markdown, then says so.
pub fn copy(view: &View) {
    if clipboard::COPIES_IN_WEBVIEW {
        super::banner::copy_element_text(MARKDOWN_ID);
    } else if !markdown(view).is_some_and(|text| clipboard::copy_text(&text)) {
        return;
    }
    note_copy(view);
}

/// The page is in the clipboard: its button says so.
pub(super) fn note_copy(view: &View) {
    super::banner::note_copied(view, MARKDOWN_ID, &reading(view));
}

/// What the page shows, for its note ([`crate::state::CopiedText`]): when the cluster was read,
/// and what came after it, the counter of the calls and the manifests.
fn reading(view: &View) -> String {
    let manifests = answer(view).and_then(|answer| answer.releases.read.as_ref());
    let calls = answer(view).map(|answer| answer.apis.reading_calls);
    let read_at = report(view).map(|report| report.read_at);
    format!("{:?}", (read_at, calls, manifests.map(|read| read.at)))
}

/// "Lu à 14:06" and the button that reads the cluster again.
fn read_at(view: &View) -> Element {
    let catalog = view.catalog();
    let report = report(view);
    let reading = report.is_none_or(|report| report.reading);
    let text = match report.and_then(|report| report.read_at) {
        Some(at) if !reading => {
            let time = catalog.date_time(at, view.frame.now);
            catalog.text_with(kd_catalog::rights::keys::READ_AT, &[("time", &time)])
        }
        _ => catalog.text(keys::READING),
    };
    let label = catalog.text(keys::REFRESH);
    let title = catalog.text_with(list_keys::VIEW_TITLE, &[("view", &label), ("key", "r")]);
    let click_view = view.clone();
    rsx! {
        div { class: "upg-read", role: "status",
            span { "{text}" }
            button {
                class: "upg-again",
                r#type: "button",
                title: "{title}",
                "aria-label": "{label}",
                "aria-disabled": if reading { "true" },
                onclick: move |_| {
                    if !reading {
                        click_view.update(|_| crate::upgrade::refresh());
                    }
                },
                {icons::sync(15)}
            }
        }
    }
}

// ---------------------------------------------------------------- the answer

fn draw(view: &View, page: &Page) -> Element {
    let current = crate::upgrade::current_id(page, &view.ui.upgrade);
    let lines: Vec<Element> = page
        .lines
        .iter()
        .enumerate()
        .map(|(index, line)| draw_line(view, index, line, current.as_deref()))
        .collect();
    let sub = page.sub.join(" ");
    let limits = view.catalog().text(keys::LIMITS);
    let tab = view.ui.upgrade.tab;
    let place_view = view.clone();
    // Another tab is another list: it starts at the top of the page.
    let list = rsx! {
        div {
            key: "{tab:?}",
            class: "upg-list",
            role: "list",
            onmounted: move |_| place(&place_view, tab),
            {lines.into_iter()}
        }
    };
    rsx! {
        if let Some(lede) = &page.lede {
            p { class: "upg-lede", role: "status", "{lede}" }
        }
        if !sub.is_empty() {
            p { class: "upg-sub", "{sub}" }
        }
        {gaps(view, &page.gaps)}
        {list}
        if !page.limits.is_empty() {
            section { class: "upg-not",
                h2 { "{limits}" }
                for (index , limit) in page.limits.iter().enumerate() {
                    p { key: "{index}", "{limit}" }
                }
            }
        }
    }
}

/// What was not read, each with the command that says the same.
fn gaps(view: &View, gaps: &[GapText]) -> Element {
    let copy = view.catalog().text(kd_catalog::keys::ACTION_COPY);
    let rows: Vec<Element> = gaps
        .iter()
        .enumerate()
        .map(|(index, gap)| {
            let id = format!("upg-command-{index}");
            let command = gap.command.as_deref();
            let copied =
                command.and_then(|command| super::banner::copied_text(view, &id, command));
            let click_view = view.clone();
            let click_id = id.clone();
            let click_text = command.unwrap_or_default().to_string();
            rsx! {
                div { key: "{index}", class: "upg-gap",
                    div {
                        b { "{gap.what}" }
                        " {gap.why}"
                        if let Some(command) = &gap.command {
                            " "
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
    rsx! {
        if !rows.is_empty() {
            div { class: "upg-gaps", {rows.into_iter()} }
        }
    }
}

/// The parts of a text, each in its tone.
pub(super) fn parts(parts: &[Part]) -> Element {
    let drawn = parts.iter().enumerate().map(|(index, part)| {
        let text = &part.text;
        match part.tone {
            Tone::Plain => rsx! {
                span { key: "{index}", "{text}" }
            },
            Tone::Strong => rsx! {
                b { key: "{index}", "{text}" }
            },
            Tone::Mono => rsx! {
                span { key: "{index}", class: "mono", "{text}" }
            },
            Tone::Muted => rsx! {
                span { key: "{index}", class: "muted", "{text}" }
            },
        }
    });
    rsx! {
        {drawn}
    }
}

fn draw_line(view: &View, index: usize, line: &Line, current: Option<&str>) -> Element {
    match line {
        Line::Section { title, count, note } => {
            let count = (*count > 0).then(|| view.catalog().count(*count as u64));
            rsx! {
                h2 { key: "section-{index}", class: "upg-sec",
                    "{title}"
                    if let Some(count) = count {
                        span { class: "c", "{count}" }
                    }
                    if let Some(note) = note {
                        span { class: "r", "{note}" }
                    }
                }
            }
        }
        Line::Axis(line) => axis(view, index, line),
        Line::Api(text) => rsx! {
            div { key: "api-{index}", class: "upg-api", {parts(text)} }
        },
        Line::Row(line) => row(view, line, current),
        Line::Fold(line) => fold(view, line, current),
        Line::Said { fine, text } => {
            let title = crate::upgrade::joined(text);
            rsx! {
                div { key: "said-{index}", class: "upg-ok", role: "listitem",
                    span { class: "m", "aria-hidden": "true",
                        i { class: if *fine { "fine" } else { "" } }
                    }
                    span { class: "t", title: "{title}", {parts(text)} }
                }
            }
        }
        Line::Ask(line) => ask(view, index, line),
    }
}

/// The versions on a line: where the API server is and goes, the kubelets the target accepts,
/// the Nodes by version.
fn axis(view: &View, index: usize, axis: &Axis) -> Element {
    let catalog = view.catalog();
    let server = catalog.text(keys::API_SERVER);
    let kubelets = catalog.text(keys::KUBELETS);
    // The first column has the names of the lines.
    let column = |index: usize| index + 2;
    let count = axis.versions.len();
    let steps = axis.target.saturating_sub(axis.current) + 1;
    let (from, to) = axis.accepted;
    let end = column(axis.target) + 1;
    let accepted_end = column(to) + 1;
    let marks = (axis.current..=axis.target).map(|index| {
        let class = if index == axis.current {
            "api"
        } else {
            "api to"
        };
        rsx! {
            span { key: "at-{index}", class: "cell", grid_area: "2 / {column(index)}",
                i { class }
            }
        }
    });
    rsx! {
        div {
            key: "axis-{index}",
            class: "upg-axis",
            role: "listitem",
            grid_template_columns: "var(--upg-name) repeat({count}, minmax(0, 132px))",
            for (index , version) in axis.versions.iter().enumerate() {
                span {
                    key: "v-{index}",
                    class: if index == axis.current || index == axis.target { "v at" } else { "v" },
                    grid_area: "1 / {column(index)}",
                    "{version}"
                }
            }
            span { class: "l", grid_area: "2 / 1", title: "{axis.version}", "{server}" }
            span {
                class: "go",
                grid_area: "2 / {column(axis.current)} / auto / {end}",
                // From the middle of its first column to the middle of the last one.
                margin: "0 calc({50.0 / steps as f64:.3}% + 9px)",
            }
            {marks}
            span { class: "l", grid_area: "3 / 1", "{kubelets}" }
            span { class: "upg-win", grid_area: "3 / {column(from)} / auto / {accepted_end}" }
            for own in axis.nodes.iter().flatten() {
                span {
                    key: "n-{own.at}",
                    class: if own.accepted { "cell" } else { "cell bad" },
                    grid_area: "3 / {column(own.at)}",
                    if !own.accepted {
                        i {}
                    }
                    b { "{own.text}" }
                }
            }
            span { class: "k", grid_area: "4 / {column(from)} / auto / -1", "{axis.accepted_text}" }
        }
    }
}

/// Runs what Enter does on the row `id`, from a click.
fn click(view: &View, id: &str, enter: Enter) {
    let id = id.to_string();
    let kinds = std::sync::Arc::clone(&view.frame.kinds);
    view.update(move |ui| {
        let mut effects = Vec::new();
        if ui.focus != Region::Table {
            effects = focus_region(ui, Region::Table);
        }
        effects.extend(crate::upgrade::enter(ui, &id, enter, &kinds));
        effects
    });
}

/// Something to settle (a dot) or to check (a ring): what it is, why, its kind, its namespace
/// and its Node. A click opens its object, or shows them.
fn row(view: &View, row: &Row, current: Option<&str>) -> Element {
    let on = current == Some(row.id.as_str());
    let mut class = String::from("upg-row");
    for (is, name) in [(on, " on"), (row.enter == Enter::Nothing, " still")] {
        if is {
            class.push_str(name);
        }
    }
    let mount_key = row.id.clone();
    let mut mounted_rows = view.handles.issue_rows;
    let name = crate::upgrade::joined(&row.name);
    let why = crate::upgrade::joined(&row.why);
    let open = row.inside.as_ref().map(|inside| inside.open);
    let click_view = view.clone();
    let id = row.id.clone();
    let enter = row.enter.clone();
    let mark = if row.sure { "bad" } else { "watch" };
    let mark_text = (!row.sure).then(|| view.catalog().text(keys::MARKDOWN_CHECK));
    rsx! {
        div {
            key: "{row.id}",
            class: "{class}",
            role: "listitem",
            "aria-current": if on { "true" },
            "aria-expanded": open.map(|open| if open { "true" } else { "false" }),
            onmounted: move |event| {
                mounted_rows.write().insert(mount_key.clone(), event.data());
            },
            onclick: move |_| click(&click_view, &id, enter.clone()),
            span { class: "m", title: mark_text,
                i { class: mark }
            }
            span { class: "n", title: "{name}",
                {parts(&row.name)}
                if let Some(open) = open {
                    span { class: if open { "chev open" } else { "chev" }, {icons::chevron_right(12)} }
                }
            }
            span { title: "{why}", {parts(&row.why)} }
            span { class: "q", title: "{row.kind}", "{row.kind}" }
            span { class: "q", title: "{row.namespace}", "{row.namespace}" }
            span { class: "q", title: "{row.nodes_title}", "{row.nodes}" }
        }
        {inside(view, row.inside.as_ref(), current)}
    }
}

/// What a drain does, folded: a click shows the objects.
fn fold(view: &View, fold: &Fold, current: Option<&str>) -> Element {
    let on = current == Some(fold.id.as_str());
    let mut class = String::from("upg-fold");
    for (is, name) in [(fold.inside.open, " open"), (on, " on")] {
        if is {
            class.push_str(name);
        }
    }
    let mount_key = fold.id.clone();
    let mut mounted_rows = view.handles.issue_rows;
    let title = crate::upgrade::joined(&fold.text);
    let click_view = view.clone();
    let id = fold.id.clone();
    rsx! {
        div {
            key: "{fold.id}",
            class: "{class}",
            role: "listitem",
            "aria-current": if on { "true" },
            "aria-expanded": if fold.inside.open { "true" } else { "false" },
            onmounted: move |event| {
                mounted_rows.write().insert(mount_key.clone(), event.data());
            },
            onclick: move |_| click(&click_view, &id, Enter::Toggle),
            span { class: "m", {icons::chevron_right(13)} }
            span { class: "t", title: "{title}", {parts(&fold.text)} }
        }
        {inside(view, Some(&fold.inside), current)}
    }
}

/// The objects under a row, once it is unfolded.
fn inside(view: &View, inside: Option<&Inside>, current: Option<&str>) -> Option<Element> {
    let inside = inside.filter(|inside| inside.open)?;
    let rows = inside
        .objects
        .iter()
        .map(|own| object(view, own, current == Some(own.id.as_str())));
    Some(rsx! {
        {rows}
        if let Some(more) = &inside.more {
            div { class: "upg-more", "{more}" }
        }
    })
}

fn object(view: &View, object: &Object, on: bool) -> Element {
    let mount_key = object.id.clone();
    let mut mounted_rows = view.handles.issue_rows;
    let click_view = view.clone();
    let id = object.id.clone();
    let key = object.key.clone();
    rsx! {
        div {
            key: "{object.id}",
            class: if on { "upg-row in on" } else { "upg-row in" },
            role: "listitem",
            "aria-current": if on { "true" },
            onmounted: move |event| {
                mounted_rows.write().insert(mount_key.clone(), event.data());
            },
            onclick: move |_| click(&click_view, &id, Enter::Open(key.clone())),
            span {}
            span { class: "n", title: "{object.name}", "{object.name}" }
            span {}
            span { class: "q", title: "{object.kind}", "{object.kind}" }
            span { class: "q", title: "{object.namespace}", "{object.namespace}" }
            span {}
        }
    }
}

/// The Helm releases that were not read, and the button that reads their manifests: they are
/// in Secrets, so nothing reads them before a click.
fn ask(view: &View, index: usize, ask: &Ask) -> Element {
    let click_view = view.clone();
    let reading = ask.reading;
    rsx! {
        div { key: "ask-{index}", class: "upg-ask", role: "listitem",
            div {
                b { "{ask.title}" }
                " {ask.text}"
            }
            button {
                class: "btn small",
                r#type: "button",
                "aria-disabled": if reading { "true" },
                onclick: move |_| {
                    if !reading {
                        click_view.update(|_| crate::upgrade::read_manifests());
                    }
                },
                "{ask.button}"
            }
        }
    }
}

// ---------------------------------------------------------------- from the Nodes

/// "Avant une mise à jour", in the filter row of the Nodes.
pub fn nodes_button(view: &View) -> Element {
    let label = view.catalog().text(keys::TITLE);
    let click_view = view.clone();
    rsx! {
        button {
            class: "btn small upg-open",
            r#type: "button",
            onclick: move |_| click_view.update(crate::upgrade::open),
            {FrameIcon::Upgrade.draw(14)}
            "{label}"
        }
    }
}
