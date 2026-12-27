//! The page "All my clusters" (Z1 to Z12 of `docs/behaviour.md`): one row per context the user
//! put there, or the choice of the contexts. Its rules and its words are in
//! [`crate::clusters`]; the line that opens it, at the top of the list of the contexts, is here
//! too ([`wall`]).

use dioxus::prelude::*;
use kd_catalog::clusters::keys;
use kd_catalog::keys as common;

use super::banner::is_web_url;
use super::icons::frame::FrameIcon;
use super::{View, icons};
use crate::clusters::{
    Act, Ask, Choosing, Enter, Mark, Noted, Page, Problem, Row, Said, Told, World, choice_id,
    row_id,
};
use crate::keys::{Effect, focus_region};
use crate::live::Banner;
use crate::shortcuts::Stroke;
use crate::state::{Region, Screen, UiState};
use crate::text::display_safe;

/// Shows what the readings learn, for as long as the window lives.
pub fn follow(mut state: Signal<UiState>) {
    let Some(news) = crate::clusters::news() else {
        return;
    };
    spawn(async move {
        loop {
            news.changed().await;
            let states = news.states();
            if state.peek().clusters.states != states {
                state.with_mut(|ui| crate::clusters::follow(&mut ui.clusters, states));
            }
        }
    });
}

/// After each change: leaving the page stops what it reads, and before any context is open
/// every other way leads to the list of the contexts.
pub fn after_change(mut state: Signal<UiState>) {
    let (away, busy) = {
        let ui = state.peek();
        (ui.screen != Screen::Clusters, ui.clusters.busy())
    };
    if !away {
        return;
    }
    if busy && let Some(news) = crate::clusters::news() {
        news.readings().stop();
    }
    if state.peek().picker.pinned && !state.peek().picker.open {
        state.with_mut(crate::clusters::hold_the_contexts);
    }
}

/// Does what the page asks of its readings.
pub fn run(view: &View, ask: Ask) {
    match &ask {
        Ask::Open(name) => {
            super::pick_context(view, name);
            return;
        }
        Ask::Keep(names) => {
            if let Some(writer) = &view.app.preferences {
                // On a thread of its own, the other preferences stay.
                let _ = writer.set_clusters(names);
            }
        }
        _ => {}
    }
    let Some(news) = crate::clusters::news() else {
        return;
    };
    let readings = news.readings();
    match ask {
        Ask::Read(contexts) => {
            if let Some(config) = view.app.source.live_config() {
                readings.read(config, contexts);
            }
        }
        Ask::Approve(fingerprint) => readings.approve(fingerprint),
        Ask::Skip(context) => readings.skip(context),
        Ask::Stop => readings.stop(),
        Ask::Keep(names) => readings.keep(names),
        Ask::Open(_) => {}
    }
}

/// What the page shows in the state `ui`, for a key or a click.
pub fn noted(view: &View, ui: &UiState) -> Noted {
    let world = World::of(&view.frame, &view.data);
    Noted::of(view.catalog(), &world, &ui.clusters)
}

/// A change that needs what is on screen.
fn change(view: &View, change: impl FnOnce(&mut UiState) -> Vec<Effect>) {
    let noted = noted(view, &view.state.peek());
    view.update(move |ui| {
        ui.clusters.noted = noted;
        let mut effects = Vec::new();
        if ui.focus != Region::Table {
            effects = focus_region(ui, Region::Table);
        }
        effects.extend(change(ui));
        ui.clusters.noted = Noted::default();
        effects
    });
}

/// Runs what Enter does on the row `id`, from a click.
fn click(view: &View, id: &str, enter: Enter) {
    change(view, |ui| crate::clusters::enter(ui, id, enter));
}

/// The page.
pub fn screen(view: &View) -> Element {
    let mut handle = view.handles.table;
    let find = view.handles.cluster_find;
    let focus_on_mount = view.ui.focus == Region::Table && !view.ui.picker.open;
    let chooses = crate::clusters::chooses(&view.ui.clusters);
    let focus_view = view.clone();
    let class = if view.ui.focus == Region::Table {
        "center clu on-slab has-focus"
    } else {
        "center clu on-slab"
    };
    let content = if chooses { choice(view) } else { rows(view) };
    rsx! {
        main {
            class: class,
            tabindex: "-1",
            onmounted: move |event| {
                let element = event.data();
                handle.set(Some(element.clone()));
                spawn(async move {
                    if focus_on_mount && !chooses {
                        let _ = element.set_focus(true).await;
                    }
                });
            },
            onfocus: move |_| {
                focus_view
                    .update(|ui| {
                        ui.focus = Region::Table;
                        Vec::new()
                    });
                // The choice is made from its field.
                if chooses && let Some(field) = find.peek().clone() {
                    spawn(async move {
                        let _ = field.set_focus(true).await;
                    });
                }
            },
            {content}
        }
    }
}

// ---------------------------------------------------------------- the rows

fn rows(view: &View) -> Element {
    let world = World::of(&view.frame, &view.data);
    let page = crate::clusters::page(view.catalog(), &world, &view.ui.clusters);
    let current = crate::clusters::current_id(&page, &view.ui.clusters);
    let bar = bar(view, &page);
    let rows = page
        .rows
        .iter()
        .enumerate()
        .map(|(index, own)| row(view, index, own, current.as_deref()));
    let busy = page.busy;
    rsx! {
        {bar}
        p { class: "clu-lede", role: "status", "{page.lede}" }
        p { class: "clu-sub", "{page.sub}" }
        div { class: "clu-rows", role: "list", "aria-busy": if busy { "true" },
            {rows}
        }
    }
}

/// The choice of the clusters, when they were read, and the button that reads them.
fn bar(view: &View, page: &Page) -> Element {
    let catalog = view.catalog();
    let mut handle = view.handles.filter_row;
    let choose = catalog.text(keys::CHOOSE);
    let count = catalog.count(page.rows.len() as u64);
    let choose_view = view.clone();
    let (label, run) = if page.busy {
        (catalog.text(keys::STOP), None)
    } else {
        (catalog.text(keys::READ_ALL), Some(page.readable.clone()))
    };
    let reads = run.is_some();
    let disabled = run.as_ref().is_some_and(Vec::is_empty);
    let run_view = view.clone();
    let when = page.when.clone();
    rsx! {
        div { class: "fbar", onmounted: move |event| handle.set(Some(event.data())),
            button {
                class: "btn small clu-quiet",
                r#type: "button",
                onclick: move |_| change(&choose_view, crate::clusters::choose),
                {FrameIcon::Clusters.draw(14)}
                "{choose}"
                span { class: "c", "{count}" }
            }
            div { class: "fbar-right",
                span { class: "clu-when", role: "status", "{when}" }
                button {
                    class: if reads { "btn small primary" } else { "btn small" },
                    r#type: "button",
                    disabled: disabled,
                    onclick: move |_| {
                        let run = run.clone();
                        change(
                            &run_view,
                            |ui| match run {
                                Some(contexts) => crate::clusters::read(ui, contexts),
                                None => vec![Effect::Clusters(Ask::Stop)],
                            },
                        );
                    },
                    "{label}"
                    if reads {
                        span { class: "kbd", "r" }
                    }
                }
            }
        }
    }
}

fn mark(mark: Mark) -> Element {
    match mark {
        Mark::Critical => rsx! {
            span { class: "sev crit", "aria-hidden": "true" }
        },
        Mark::Attention => rsx! {
            span { class: "sev warn", "aria-hidden": "true" }
        },
        Mark::Good => rsx! {
            span { class: "clu-ok", "aria-hidden": "true", {icons::check_circle(15)} }
        },
        Mark::Unknown => rsx! {
            span { class: "clu-none", "aria-hidden": "true" }
        },
    }
}

fn row(view: &View, index: usize, row: &Row, current: Option<&str>) -> Element {
    let catalog = view.catalog();
    let id = row_id(&row.name);
    let on = current == Some(id.as_str());
    let mut class = String::from("clu-row");
    let told = row.told.as_ref();
    let idle = told.is_none_or(|told| told.worst.is_empty() && told.gap.is_none());
    for (is, name) in [(on, " on"), (row.old, " old"), (idle, " idle")] {
        if is {
            class.push_str(name);
        }
    }
    let twins = crate::picker::look_alikes(&view.frame.contexts);
    let twin = twins.contains(row.name.as_str());
    let name = super::picker::name_element(&row.name, twin);
    let title = super::picker::name_text(&row.name, twin);
    let tag = twin.then(|| super::picker::look_alike_tag(catalog));
    let open = row.open.then(|| catalog.text(common::CONTEXT_OPEN_CHIP));
    let about = row
        .about
        .as_deref()
        .map(|about| display_safe(about).into_owned());
    let nodes = row.nodes.clone();
    let mount_key = id.clone();
    let mut mounted_rows = view.handles.issue_rows;
    let select_view = view.clone();
    let select_id = id.clone();
    let told = told.map(|own| told_lines(view, row, own, current));
    let said = row
        .said
        .iter()
        .enumerate()
        .map(|(line, own)| said_line(view, &format!("clu-cmd-{index}-{line}"), line, own));
    let (skip, act) = match row.act {
        Some(Act::Skip) => (row.act, None),
        act => (None, act),
    };
    let skip = skip.map(|act| button(view, row, act));
    let act = act.map(|act| button(view, row, act));
    let again = row.again.then(|| again(view, row));
    rsx! {
        div {
            key: "{id}",
            class: "{class}",
            role: "listitem",
            "aria-current": if on { "true" },
            onmounted: move |event| {
                mounted_rows.write().insert(mount_key.clone(), event.data());
            },
            onclick: move |_| {
                let id = select_id.clone();
                change(
                    &select_view,
                    |ui| {
                        ui.clusters.selected = Some(id);
                        Vec::new()
                    },
                );
            },
            {mark(row.mark)}
            div { class: "clu-who",
                div { class: "clu-name", title: "{title}",
                    span { class: "n", {name} }
                    {tag}
                    if let Some(open) = open {
                        span { class: "clu-tag", "{open}" }
                    }
                }
                div { class: "clu-about",
                    if let Some(about) = &about {
                        span { "{about}" }
                    }
                    if let Some((text, bad)) = &nodes {
                        if about.is_some() {
                            " · "
                        }
                        span { class: if *bad { "w" }, "{text}" }
                    }
                }
            }
            div { class: "clu-what",
                {told}
                {said}
                if let Some(skip) = skip {
                    div { class: "clu-acts", {skip} }
                }
            }
            div { class: "clu-read",
                if let Some((when, _)) = &row.when {
                    span { class: "big", "{when}" }
                }
                {again}
            }
            div { class: "clu-act", {act} }
        }
    }
}

/// The problems of a cluster: how many, the worst ones, what was not read.
fn told_lines(view: &View, row: &Row, told: &Told, current: Option<&str>) -> Element {
    let worst = told
        .worst
        .iter()
        .map(|own| problem(view, row, own, current));
    rsx! {
        div { class: "clu-count",
            "{told.first}"
            if let Some(second) = &told.second {
                span { class: "m", " {second}" }
            }
        }
        if !told.worst.is_empty() {
            div { class: "clu-ps", role: "list", {worst} }
        }
        if let Some(more) = &told.more {
            div { class: "clu-more", "{more}" }
        }
        if let Some((title, gap)) = &told.gap {
            p { class: "clu-gap",
                b { "{title}" }
                " {gap}"
            }
        }
    }
}

/// A problem. A click opens its cluster on it.
fn problem(view: &View, row: &Row, problem: &Problem, current: Option<&str>) -> Element {
    let on = current == Some(problem.id.as_str());
    let cluster = display_safe(&row.name);
    let hint = view
        .catalog()
        .text_with(keys::OPEN_PROBLEM, &[("cluster", &cluster)]);
    let label = format!("{} {}", problem.title, problem.namespace);
    let mount_key = problem.id.clone();
    let mut mounted_rows = view.handles.issue_rows;
    let click_view = view.clone();
    let id = problem.id.clone();
    let enter = Enter::Problem(row.name.clone(), problem.issue.clone());
    rsx! {
        div {
            key: "{problem.id}",
            class: if on { "clu-p on" } else { "clu-p" },
            role: "listitem",
            "aria-current": if on { "true" },
            title: "{label}\n{hint}",
            onmounted: move |event| {
                mounted_rows.write().insert(mount_key.clone(), event.data());
            },
            onclick: move |event| {
                event.stop_propagation();
                click(&click_view, &id, enter.clone());
            },
            if problem.critical {
                span { class: "sev crit", "aria-hidden": "true" }
            } else {
                span { class: "sev warn", "aria-hidden": "true" }
            }
            span { class: "t", "{problem.title}" }
            span { class: "ns", "{problem.namespace}" }
            span { class: "age", "{problem.age}" }
        }
    }
}

/// The button of a row.
fn button(view: &View, row: &Row, act: Act) -> Element {
    let catalog = view.catalog();
    let label = catalog.text(act.key());
    let cluster = display_safe(&row.name);
    let title = if act == Act::Open {
        catalog.text_with(keys::OPEN_TITLE, &[("cluster", &cluster)])
    } else {
        format!("{label} · {cluster}")
    };
    let click_view = view.clone();
    let id = row_id(&row.name);
    let enter = Enter::Act(row.name.clone(), act);
    rsx! {
        button {
            class: "btn small",
            r#type: "button",
            title: "{title}",
            onclick: move |event| {
                event.stop_propagation();
                click(&click_view, &id, enter.clone());
            },
            "{label}"
        }
    }
}

/// Reads the cluster again while its button opens it.
fn again(view: &View, row: &Row) -> Element {
    let label = view.catalog().text(keys::AGAIN);
    let click_view = view.clone();
    let id = row_id(&row.name);
    let enter = Enter::Act(row.name.clone(), Act::Again);
    rsx! {
        button {
            class: "clu-again",
            r#type: "button",
            title: "{label}",
            "aria-label": "{label}",
            onclick: move |event| {
                event.stop_propagation();
                click(&click_view, &id, enter.clone());
            },
            {icons::sync(14)}
        }
    }
}

fn said_line(view: &View, command_id: &str, line: usize, said: &Said) -> Element {
    match said {
        Said::Quiet(text) => rsx! {
            p { key: "{line}", class: "m", "{text}" }
        },
        Said::Plain(text) => rsx! {
            p { key: "{line}", "{text}" }
        },
        Said::Busy(text) => rsx! {
            p { key: "{line}", "aria-busy": "true",
                "{text}"
                span { class: "clu-dots", "aria-hidden": "true",
                    i {}
                    i {}
                    i {}
                }
            }
        },
        Said::Banner(banner) => rsx! {
            div { key: "{line}", {login(view, command_id, banner)} }
        },
    }
}

/// A login that waits for the user, or why a cluster could not be read, with what to do.
fn login(view: &View, command_id: &str, banner: &Banner) -> Element {
    let command = banner.command.as_ref().map(|command| command.mono.as_str());
    let copied = command.and_then(|command| super::banner::copied_text(view, command_id, command));
    let copy = view.catalog().text(common::ACTION_COPY_COMMAND);
    let copy_view = view.clone();
    let copy_id = command_id.to_string();
    let copy_text = command.unwrap_or_default().to_string();
    rsx! {
        p { class: "clu-said",
            b { "{banner.title}" }
            if let Some(detail) = &banner.detail {
                " {detail}"
            }
        }
        if let Some(code) = &banner.device_code {
            p { class: "device-code",
                "{code.before}"
                code { class: "selectable", "{code.mono}" }
                "{code.after}"
            }
        }
        if let Some((url, label)) = &banner.url {
            p { class: "clu-url",
                if is_web_url(url) {
                    a { href: "{url}", rel: "noreferrer", "{label}" }
                } else {
                    span { class: "mono selectable", "{label}" }
                }
            }
        }
        if let Some(command) = &banner.command {
            p { class: "clu-cmd",
                "{command.before}"
                code { id: "{command_id}", class: "selectable", "{command.mono}" }
                "{command.after}"
                button {
                    class: "btn small",
                    r#type: "button",
                    onclick: move |event| {
                        event.stop_propagation();
                        super::banner::copy_command(&copy_view, &copy_id, &copy_text);
                    },
                    "{copy}"
                }
                if let Some(copied) = copied {
                    span { class: "m", role: "status", "{copied}" }
                }
            }
        }
        if let Some(hint) = &banner.hint {
            p { class: "m selectable", "{hint}" }
        }
        if let Some((title, lines)) = &banner.output {
            div { class: "clu-out",
                span { "{title}" }
                pre { class: "mono selectable",
                    for (index , line) in lines.iter().enumerate() {
                        span { key: "{index}", "{line}\n" }
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------- the choice

fn choice(view: &View) -> Element {
    let catalog = view.catalog();
    let page = &view.ui.clusters;
    let none = Choosing::default();
    let own = page.choosing.as_ref().unwrap_or(&none);
    let contexts = &view.frame.contexts;
    let shown = crate::clusters::choices(contexts, &own.query);
    let cursor = own.cursor.min(shown.len().saturating_sub(1));
    let names = shown.iter().filter(|entry| entry.auth.is_supported());
    let all =
        names.clone().count() > 0 && names.clone().all(|entry| own.ticked.contains(&entry.name));
    let all_label = catalog.text(if all { keys::PICK_NONE } else { keys::PICK_ALL });
    let title = catalog.text(keys::PICK_TITLE);
    let text = catalog.text(keys::PICK_TEXT);
    let placeholder = catalog.text(keys::PICK_FIND);
    let count = catalog.text_count(keys::PICK_COUNT, contexts.len() as u64, &[]);
    let nothing = shown.is_empty().then(|| {
        catalog.text(if contexts.is_empty() {
            keys::PICK_EMPTY
        } else {
            keys::PICK_NO_MATCH
        })
    });
    let ticked = own.ticked.len();
    let first = page.chosen.is_empty();
    let keycap = view.cap(Stroke::CommandEnter);
    let done = if ticked == 0 && !first {
        catalog.text(keys::PICK_CLEAR)
    } else {
        catalog.text_count(keys::PICK_DONE, ticked as u64, &[])
    };
    let cancel = catalog.text(common::ACTION_CANCEL);
    let query = own.query.clone();
    let active = (!shown.is_empty()).then(|| choice_id(cursor));
    let twins = crate::picker::look_alikes(contexts);
    let options = shown.iter().enumerate().map(|(index, entry)| {
        let twin = twins.contains(entry.name.as_str());
        let ticked = own.ticked.contains(&entry.name);
        option(view, index, entry, index == cursor, ticked, twin)
    });
    let mut field = view.handles.cluster_find;
    let mut bar = view.handles.filter_row;
    let focus_on_mount = view.ui.focus == Region::Table && !view.ui.picker.open;
    let (find_view, focus_view) = (view.clone(), view.clone());
    let (all_view, done_view, cancel_view) = (view.clone(), view.clone(), view.clone());
    rsx! {
        section {
            class: "clu-pick",
            "aria-labelledby": "clu-pick-title",
            // The page has no filter row here.
            onmounted: move |_| bar.set(None),
            // The field keeps the keyboard.
            onmousedown: move |event| event.prevent_default(),
            h2 { id: "clu-pick-title", "{title}" }
            p { "{text}" }
            div { class: "clu-box",
                label {
                    class: "clu-find",
                    onmousedown: move |event| event.stop_propagation(),
                    {icons::search(15)}
                    input {
                        r#type: "text",
                        value: "{query}",
                        placeholder: "{placeholder}",
                        spellcheck: "false",
                        autocomplete: "off",
                        role: "combobox",
                        "aria-label": "{placeholder}",
                        "aria-expanded": "true",
                        "aria-controls": "clu-choices",
                        "aria-activedescendant": active,
                        onmounted: move |event| {
                            let element = event.data();
                            field.set(Some(element.clone()));
                            spawn(async move {
                                if focus_on_mount {
                                    let _ = element.set_focus(true).await;
                                }
                            });
                        },
                        onfocus: move |_| {
                            focus_view
                                .update(|ui| {
                                    ui.focus = Region::Table;
                                    Vec::new()
                                })
                        },
                        oninput: move |event| {
                            let text = event.value();
                            find_view
                                .update(move |ui| {
                                    crate::clusters::set_query(ui, text);
                                    Vec::new()
                                })
                        },
                    }
                    button {
                        class: "clu-all",
                        r#type: "button",
                        // It stands in the label of the field, whose words it would take.
                        "aria-label": "{all_label}",
                        onmousedown: move |event| event.prevent_default(),
                        onclick: move |event| {
                            event.prevent_default();
                            let contexts = all_view.frame.contexts.clone();
                            all_view
                                .update(move |ui| {
                                    crate::clusters::tick_all(ui, &contexts);
                                    Vec::new()
                                })
                        },
                        "{all_label}"
                    }
                }
                div {
                    id: "clu-choices",
                    class: "clu-opts",
                    role: "listbox",
                    "aria-multiselectable": "true",
                    {options}
                    if let Some(nothing) = nothing {
                        p { class: "m", "{nothing}" }
                    }
                }
            }
            div { class: "clu-foot",
                button {
                    class: "btn primary",
                    r#type: "button",
                    disabled: ticked == 0 && first,
                    onclick: move |_| {
                        let contexts = done_view.frame.contexts.clone();
                        done_view.update(move |ui| crate::clusters::put(ui, &contexts));
                    },
                    "{done}"
                    span { class: "kbd", "{keycap}" }
                }
                if !first {
                    button {
                        class: "btn",
                        r#type: "button",
                        onclick: move |_| cancel_view.update(crate::clusters::give_up),
                        "{cancel}"
                    }
                }
                span { class: "m", "{count}" }
            }
        }
    }
}

fn option(
    view: &View,
    index: usize,
    entry: &kd_shell::ContextEntry,
    on: bool,
    ticked: bool,
    twin: bool,
) -> Element {
    let supported = entry.auth.is_supported();
    let mut class = String::from("clu-opt");
    for (is, name) in [(on, " on"), (!supported, " off")] {
        if is {
            class.push_str(name);
        }
    }
    let id = choice_id(index);
    let name = super::picker::name_element(&entry.name, twin);
    let title = super::picker::name_text(&entry.name, twin);
    let tag = twin.then(|| super::picker::look_alike_tag(view.catalog()));
    let host = display_safe(&entry.server).into_owned();
    let auth = super::picker::auth_label(view, &entry.auth);
    let mount_key = id.clone();
    let mut mounted_rows = view.handles.issue_rows;
    let click_view = view.clone();
    let own = entry.clone();
    rsx! {
        div {
            key: "{entry.name}",
            id: "{id}",
            class: "{class}",
            role: "option",
            "aria-selected": if ticked { "true" } else { "false" },
            "aria-disabled": if !supported { "true" },
            onmounted: move |event| {
                mounted_rows.write().insert(mount_key.clone(), event.data());
            },
            onclick: move |_| {
                let own = own.clone();
                click_view
                    .update(move |ui| {
                        crate::clusters::tick(ui, &own);
                        if let Some(choosing) = &mut ui.clusters.choosing {
                            choosing.cursor = index;
                        }
                        Vec::new()
                    })
            },
            span { class: if ticked { "clu-ck y" } else { "clu-ck" }, "aria-hidden": "true",
                if ticked {
                    {icons::check(12)}
                }
            }
            span { class: "who",
                b { title: "{title}", {name} }
                {tag}
                span { class: "h", "{host}" }
            }
            span { class: "a", "{auth}" }
        }
    }
}

// ---------------------------------------------------------------- the way in

/// The id of the line of the page in the list of the contexts.
pub const WALL_ID: &str = "picker-wall";

/// The line at the top of the list of the contexts: the page, what it holds, its keys.
pub fn wall(view: &View) -> Option<Element> {
    if !crate::picker::has_wall(&view.ui.picker, &view.frame.contexts) {
        return None;
    }
    let title = view.catalog().text(keys::TITLE);
    let hint = crate::clusters::wall_hint(view.catalog(), view.frame.now, &view.ui.clusters);
    let on = view.ui.picker.on_wall;
    let click_view = view.clone();
    let over_view = view.clone();
    Some(rsx! {
        div {
            id: WALL_ID,
            class: if on { "clu-wall on" } else { "clu-wall" },
            role: "option",
            "aria-selected": if on { "true" } else { "false" },
            onmousedown: move |event| event.prevent_default(),
            onmousemove: move |_| {
                if !over_view.state.peek().picker.on_wall {
                    over_view
                        .update(|ui| {
                            crate::picker::highlight_wall(ui);
                            Vec::new()
                        });
                }
            },
            onclick: move |_| click_view.update(crate::clusters::open),
            {FrameIcon::Clusters.draw(16)}
            span { class: "n", "{title}" }
            span { class: "m", "{hint}" }
            span { class: "kbd", "G" }
            span { class: "kbd", "A" }
        }
    })
}
