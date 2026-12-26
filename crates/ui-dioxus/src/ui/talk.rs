//! The page "Who can talk to whom" (E1 to E12 of `docs/behaviour.md`): its two tabs in the
//! main bar, its filter row with the popovers of its tokens, the answer in one sentence, the
//! way between the two ends, and the rules of each side with what each one asks for. What it
//! asks is in [`crate::talk`], its words in [`crate::talk::words`]; the links that lead to it
//! from a detail ([`related_link`]) and from the "Why?" of a Service ([`why_link`]) are here
//! too.

use dioxus::html::geometry::PixelsVector2D;
use dioxus::prelude::*;
use kd_api::ObjectKey;
use kd_api::resources::KindCategory;
use kd_api::talk::TalkReport;
use kd_catalog::lists::keys as list_keys;
use kd_catalog::rights::keys as rights_keys;
use kd_catalog::talk::keys;

use super::{View, icons};
use crate::keys::KeyInput;
use crate::state::Region;
use crate::talk::words::{
    Check, Checks, EndText, Fate, FateTone, Gate, Icon, Mark, Notice, Rule, Way,
};
use crate::talk::{Choice, Field, Line, Page, TalkTab};
use crate::ui::icons::frame::FrameIcon;

/// How many grey rows stand for the rules before the first answer.
const SKELETON_ROWS: usize = 6;

/// The DOM id of the list of the popovers: one is open at a time.
const MENU_ID: &str = "tlk-choices";

/// The report that answers the question of the page ([`crate::talk::shown`]).
fn report(view: &View) -> Option<&TalkReport> {
    crate::talk::shown(view.data.talk.as_deref(), &view.ui.talk)
}

/// The rules for the keyboard, while the page has the focus.
pub fn stops(view: &View) -> Vec<crate::talk::Stop> {
    let ui = view.state.peek();
    crate::talk::shown(view.data.talk.as_deref(), &ui.talk)
        .and_then(|report| crate::talk::page(view.catalog(), report, &ui.talk))
        .map(|page| crate::talk::stops(&page))
        .unwrap_or_default()
}

/// The rows of the open popover, from the state as it is now.
fn choices_now(view: &View) -> Vec<Choice> {
    let ui = view.state.peek();
    let Some(menu) = ui.talk.menu.as_ref() else {
        return Vec::new();
    };
    crate::talk::choices(view.catalog(), menu, &ui.talk, view.data.talk.as_deref())
}

/// A key while a popover of the page is open: it keeps them ([`crate::talk::menu_key`]);
/// returns whether one is open.
pub fn menu_key(view: &View, event: &KeyboardEvent, input: &KeyInput) -> bool {
    if view.state.peek().talk.menu.is_none() {
        return false;
    }
    // A popover whose page left the screen (a detail in its place) holds nothing.
    if view.state.peek().list_covered() {
        view.update(crate::talk::close_menu);
        return false;
    }
    let choices = choices_now(view);
    let mut handled = false;
    view.update(|ui| {
        let outcome = crate::talk::menu_key(ui, input, &choices);
        handled = outcome.handled;
        outcome.effects
    });
    if handled {
        event.prevent_default();
        event.stop_propagation();
    }
    true
}

/// Brings the row `index` of the open popover into view (best effort).
pub fn reveal_choice(view: &View, index: usize) {
    let item = view
        .handles
        .namespace_rows
        .read()
        .get(&choice_id(index))
        .cloned();
    let scroller = view.handles.namespace_list.peek().clone();
    let (Some(item), Some(scroller)) = (item, scroller) else {
        return;
    };
    spawn(async move {
        let _ = super::scroll_into_view(&item, &scroller).await;
    });
}

fn choice_id(index: usize) -> String {
    format!("{MENU_ID}-{index}")
}

// ---------------------------------------------------------------- main bar

/// The two questions, in the main bar (`1` and `2`); none under a detail.
pub fn tabs(view: &View) -> Option<Element> {
    if view.ui.list_covered() {
        return None;
    }
    let catalog = view.catalog();
    let label = catalog.text(keys::TABS);
    let items: Vec<Element> = TalkTab::ALL
        .into_iter()
        .enumerate()
        .map(|(index, tab)| {
            let name = catalog.text(tab.key());
            let digit = (index + 1).to_string();
            let title =
                catalog.text_with(list_keys::VIEW_TITLE, &[("view", &name), ("key", &digit)]);
            let on = view.ui.talk.tab == tab;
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
                                crate::talk::set_tab(ui, tab);
                                Vec::new()
                            })
                    },
                    span { class: "n", "{name}" }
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

/// The page: its filter row, then the answer, or what to pick first.
pub fn screen(view: &View) -> Element {
    let mut handle = view.handles.table;
    let focus_on_mount = view.ui.focus == Region::Table && !view.ui.picker.open;
    let mut scroll = view.handles.talk_scroll;
    let focus_view = view.clone();
    let class = if view.ui.focus == Region::Table {
        "center tlk on-slab has-focus"
    } else {
        "center tlk on-slab"
    };
    let query = view.ui.talk.query();
    let page =
        report(view).and_then(|report| crate::talk::page(view.catalog(), report, &view.ui.talk));
    let about = page.is_some().then(|| format!("{query:?}"));
    let content = match (&page, &about) {
        (Some(page), Some(about)) => answer(view, page, about),
        _ if query.is_whole() => skeleton(view),
        _ => {
            let text = view.catalog().text(match view.ui.talk.tab {
                TalkTab::Between => keys::START_BETWEEN,
                TalkTab::Around => keys::START_AROUND,
            });
            rsx! {
                div { class: "rgt-top",
                    p { class: "rgt-lede", role: "status", "{text}" }
                }
            }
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
                    if focus_on_mount {
                        let _ = element.set_focus(true).await;
                    }
                });
            },
            // Not reactive: only the next answer reads it ([`place_answer`]).
            onscroll: move |event| {
                if let Some(about) = &about {
                    scroll.set((about.clone(), event.scroll_top()));
                }
            },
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

/// Puts the page at the top of a new answer, and where it was for the one it showed last
/// (back from the detail of a policy).
fn place_answer(view: &View, about: &str) {
    let last = view.handles.talk_scroll.peek().clone();
    let top = if last.0 == about { last.1 } else { 0.0 };
    let Some(scroller) = view.handles.table.peek().clone() else {
        return;
    };
    spawn(async move {
        let _ = scroller
            .scroll(PixelsVector2D::new(0.0, top), ScrollBehavior::Instant)
            .await;
    });
}

/// Grey bars where the rules will be, before the first answer.
fn skeleton(view: &View) -> Element {
    let label = view.catalog().text(keys::READING);
    rsx! {
        div { class: "rgt-wait skeleton", "aria-busy": "true", "aria-label": "{label}",
            for index in 0..SKELETON_ROWS {
                div { key: "{index}", class: "tlk-row wait",
                    span { class: "sk-dot" }
                    span { class: "sk-bar w{index}" }
                }
            }
        }
    }
}

// ---------------------------------------------------------------- the filter row

/// What is asked, and when the policies were read.
fn filter_row(view: &View) -> Element {
    let catalog = view.catalog();
    let asked = match view.ui.talk.tab {
        TalkTab::Between => {
            let port = view.ui.talk.port.map(|port| port.to_string());
            let port = port.unwrap_or_else(|| catalog.text(keys::ANY_PORT));
            rsx! {
                {end_token(view, Field::From, keys::FROM)}
                {swap_button(view)}
                {end_token(view, Field::To, keys::TO)}
                {token(view, Field::Port, catalog.text(keys::PORT), port, Some("p"))}
            }
        }
        TalkTab::Around => end_token(view, Field::Who, keys::WHO),
    };
    let mut bar = view.handles.filter_row;
    rsx! {
        div { class: "fbar", onmounted: move |event| bar.set(Some(event.data())),
            {asked}
            {read_at(view)}
        }
    }
}

fn end_token(view: &View, field: Field, word: &str) -> Element {
    let catalog = view.catalog();
    let value = match view.ui.talk.end(field) {
        Some(end) => crate::talk::end_text(end),
        None => catalog.text(rights_keys::CHOOSE),
    };
    let key = (field != Field::From).then_some("/");
    token(view, field, catalog.text(word), value, key)
}

/// Swaps the two ends.
fn swap_button(view: &View) -> Element {
    let catalog = view.catalog();
    let label = catalog.text(keys::SWAP);
    let title = catalog.text_with(list_keys::VIEW_TITLE, &[("view", &label), ("key", "x")]);
    let click_view = view.clone();
    let icon = FrameIcon::Talk.draw(14);
    rsx! {
        button {
            class: "tlk-swap",
            r#type: "button",
            title: "{title}",
            "aria-label": "{label}",
            onclick: move |_| {
                click_view
                    .update(|ui| {
                        crate::talk::swap(ui);
                        Vec::new()
                    })
            },
            {icon}
        }
    }
}

/// "Read at 14:06" and the button that reads the policies again; nothing before a question is
/// whole.
fn read_at(view: &View) -> Element {
    if !view.ui.talk.query().is_whole() {
        return rsx! {};
    }
    let catalog = view.catalog();
    let report = view.data.talk.as_deref();
    let reading = report.is_none_or(|report| report.reading);
    let text = match report.and_then(|report| report.read_at) {
        Some(at) if !reading => {
            catalog.text_with(rights_keys::READ_AT, &[("time", &catalog.time(at))])
        }
        _ if reading => catalog.text(keys::READING),
        // Nothing had to be read.
        _ => String::new(),
    };
    let label = catalog.text(rights_keys::REFRESH);
    let title = catalog.text_with(list_keys::VIEW_TITLE, &[("view", &label), ("key", "r")]);
    let click_view = view.clone();
    rsx! {
        div { class: "rgt-read", role: "status",
            "{text}"
            button {
                class: "rgt-again",
                r#type: "button",
                title: "{title}",
                "aria-label": "{label}",
                "aria-disabled": if reading { "true" },
                onclick: move |_| {
                    if !reading {
                        click_view.update(|_| crate::talk::refresh());
                    }
                },
                {icons::sync(14)}
            }
        }
    }
}

/// A token that opens the popover of `field`.
fn token(
    view: &View,
    field: Field,
    word: String,
    value: String,
    key: Option<&'static str>,
) -> Element {
    let menu = view.ui.talk.menu.as_ref();
    let open = menu.is_some_and(|menu| menu.field == field);
    let menu = open.then(|| popover(view, &word));
    let title = match key {
        Some(key) => view
            .catalog()
            .text_with(list_keys::VIEW_TITLE, &[("view", &word), ("key", key)]),
        None => word.clone(),
    };
    let click_view = view.clone();
    rsx! {
        div { class: if open { "ns-pick rgt-pick open" } else { "ns-pick rgt-pick" },
            span { class: "tok ns",
                button {
                    class: "tok-open",
                    r#type: "button",
                    title: "{title}",
                    "aria-haspopup": "listbox",
                    "aria-expanded": if open { "true" } else { "false" },
                    onclick: move |_| {
                        click_view.update(move |ui| crate::talk::toggle_menu(ui, field))
                    },
                    span { class: "k", "{word}" }
                    span { class: "v", title: "{value}", "{value}" }
                    span { class: "x", {icons::chevron(12)} }
                }
            }
            {menu}
        }
    }
}

/// The open popover, as the one of the namespace token: a click outside closes it, its
/// search field takes the focus, the row of the keyboard is highlighted.
fn popover(view: &View, label: &str) -> Element {
    let Some(menu) = view.ui.talk.menu.as_ref() else {
        return rsx! {};
    };
    let placeholder = view.catalog().text(match menu.field {
        Field::From | Field::To => keys::FIND_ADDRESS,
        Field::Who => keys::FIND_END,
        Field::Port => keys::FIND_PORT,
    });
    let class = match menu.field {
        // It ends with its token: a small window has no room at the right of it.
        Field::Port => "ns-menu rgt-menu verbs end on-slab",
        _ => "ns-menu rgt-menu wide on-slab",
    };
    let rows = crate::talk::choices(
        view.catalog(),
        menu,
        &view.ui.talk,
        view.data.talk.as_deref(),
    );
    let cursor = menu.cursor.min(rows.len().saturating_sub(1));
    let query = menu.query.clone();
    let active = choice_id(cursor);
    let items: Vec<Element> = rows
        .into_iter()
        .enumerate()
        .map(|(index, choice)| choice_row(view, index, index == cursor, choice))
        .collect();
    let outside_view = view.clone();
    let input_view = view.clone();
    let mut list_handle = view.handles.namespace_list;
    rsx! {
        div {
            class: "menu-catcher",
            "aria-hidden": "true",
            onclick: move |_| outside_view.update(crate::talk::close_menu),
        }
        div {
            class: "{class}",
            // A press in the popover must not start a window drag.
            onmousedown: move |event| event.stop_propagation(),
            label { class: "ns-search",
                {icons::search(14)}
                input {
                    r#type: "text",
                    value: "{query}",
                    placeholder: "{placeholder}",
                    spellcheck: "false",
                    autocomplete: "off",
                    role: "combobox",
                    "aria-label": "{placeholder}",
                    "aria-controls": MENU_ID,
                    "aria-expanded": "true",
                    "aria-activedescendant": "{active}",
                    onmounted: move |event| {
                        let element = event.data();
                        spawn(async move {
                            let _ = element.set_focus(true).await;
                        });
                    },
                    oninput: move |event| {
                        let text = event.value();
                        input_view
                            .update(move |ui| {
                                crate::talk::set_menu_query(ui, text);
                                Vec::new()
                            })
                    },
                }
            }
            ul {
                id: MENU_ID,
                class: "chooser ns-list",
                role: "listbox",
                "aria-label": "{label}",
                onmounted: move |event| list_handle.set(Some(event.data())),
                {items.into_iter()}
            }
        }
    }
}

/// One row of a popover: what is in force has a check.
fn choice_row(view: &View, index: usize, keyboard: bool, choice: Choice) -> Element {
    let Choice {
        label,
        hint,
        checked,
        pick,
    } = choice;
    let id = choice_id(index);
    let mount_key = id.clone();
    let mut rows_handle = view.handles.namespace_rows;
    let hover_view = view.clone();
    let click_view = view.clone();
    let title = match &hint {
        Some(hint) => format!("{label}, {hint}"),
        None => label.clone(),
    };
    rsx! {
        li {
            // By its place: two workloads of different kinds may have one name.
            key: "{id}",
            id: "{id}",
            class: if keyboard { "option sel" } else { "option" },
            role: "option",
            title: "{title}",
            "aria-selected": if checked { "true" } else { "false" },
            onmounted: move |event| {
                rows_handle.write().insert(mount_key.clone(), event.data());
            },
            onmouseenter: move |_| {
                hover_view
                    .update(move |ui| {
                        if let Some(menu) = ui.talk.menu.as_mut() {
                            menu.cursor = index;
                        }
                        Vec::new()
                    })
            },
            onclick: move |_| {
                let pick = pick.clone();
                click_view.update(move |ui| crate::talk::pick(ui, pick))
            },
            span { class: "rgt-check",
                if checked {
                    {icons::check(12)}
                }
            }
            span { class: "name", "{label}" }
            if let Some(hint) = hint {
                span { class: "rgt-hint", "{hint}" }
            }
        }
    }
}

// ---------------------------------------------------------------- the answer

/// The sentence, the facts, what is missing, the way, the rules, then what the page does not
/// know.
fn answer(view: &View, page: &Page, about: &str) -> Element {
    let current = crate::talk::current_id(page, &view.ui.talk);
    let lines: Vec<Element> = page
        .lines
        .iter()
        .enumerate()
        .map(|(index, line)| draw_line(view, index, line, current.as_deref()))
        .collect();
    let way = page.way.as_ref().map(|way| draw_way(view, way));
    let notices = page
        .notices
        .iter()
        .enumerate()
        .map(|(index, notice)| draw_notice(index, notice));
    let place_view = view.clone();
    let place_about = about.to_string();
    // Another answer is another element: it starts at the top of the page.
    let top = rsx! {
        div {
            key: "{about}",
            class: "rgt-top",
            onmounted: move |_| place_answer(&place_view, &place_about),
            p { class: "rgt-lede", role: "status", "{page.lede}" }
            if !page.facts.is_empty() {
                div { class: "rgt-facts",
                    for (index , fact) in page.facts.iter().enumerate() {
                        span { key: "{index}", {super::access::parts(fact)} }
                    }
                }
            }
        }
    };
    rsx! {
        {top}
        {super::access::gaps(view, &page.gaps, "tlk-command")}
        {notices}
        if let Some(way) = way {
            {way}
        }
        div { class: "tlk-list", {lines.into_iter()} }
        div { class: "rgt-limits",
            for (index , limit) in page.limits.iter().enumerate() {
                p { key: "{index}", "{limit}" }
            }
        }
    }
}

/// The two ends, and what each lets through between them.
fn draw_way(view: &View, way: &Way) -> Element {
    rsx! {
        div { class: "tlk-way",
            {draw_end(view, &way.from)}
            {draw_gate(&way.out)}
            {draw_gate(&way.into)}
            {draw_end(view, &way.to)}
        }
    }
}

fn draw_end(view: &View, end: &EndText) -> Element {
    let icon = match end.kind {
        Some(kind) => FrameIcon::of_object(kind, &view.frame.kinds).draw(17),
        None => drawn(WORLD, 17),
    };
    rsx! {
        div { class: "tlk-end", title: "{end.name}, {end.about}",
            {icon}
            div {
                b { "{end.name}" }
                small { "{end.about}" }
            }
        }
    }
}

fn draw_gate(gate: &Gate) -> Element {
    let class = match gate.mark {
        Mark::Open | Mark::Aside => "tlk-gate",
        Mark::Shut => "tlk-gate shut",
        Mark::Unsure => "tlk-gate ask",
    };
    rsx! {
        div { class: class,
            div { class: "tlk-mark", {drawn(mark_paths(gate.mark), 13)} }
            b { "{gate.title}" }
            small { title: "{gate.text}", "{gate.text}" }
        }
    }
}

fn draw_notice(index: usize, notice: &Notice) -> Element {
    rsx! {
        div { key: "notice-{index}", class: "tlk-box",
            b { "{notice.title}" }
            "{notice.text}"
        }
    }
}

fn draw_line(view: &View, index: usize, line: &Line, current: Option<&str>) -> Element {
    match line {
        Line::Section(title, note) => rsx! {
            h2 { key: "section-{index}", class: "tlk-sec",
                "{title}"
                if !note.is_empty() {
                    span { "{note}" }
                }
            }
        },
        Line::Rule(rule) => draw_rule(view, rule, current == Some(rule.id.as_str())),
        Line::Checks(checks) => draw_checks(view, index, checks),
        Line::Said(mark, text) => {
            let class = match mark {
                Mark::Open => "tlk-line",
                Mark::Shut | Mark::Unsure => "tlk-line ask",
                Mark::Aside => "tlk-line grey",
            };
            rsx! {
                p { key: "said-{index}", class: class,
                    i {}
                    "{text}"
                }
            }
        }
        Line::Text(text) => rsx! {
            p { key: "text-{index}", class: "rgt-text", "{text}" }
        },
        Line::Notice(notice) => draw_notice(index, notice),
    }
}

/// A rule: whom it is about, its ports, what it does with the other end, and its policy, which
/// a click opens.
fn draw_rule(view: &View, rule: &Rule, on: bool) -> Element {
    let key = rule.id.clone();
    let mount_key = key.clone();
    let click_id = key.clone();
    let mut mounted_rows = view.handles.issue_rows;
    let icon = match rule.icon {
        Icon::Mark(mark) => drawn(mark_paths(mark), 14),
        Icon::Pods => FrameIcon::Pods.draw(15),
        Icon::Namespaces => FrameIcon::Namespaces.draw(15),
        Icon::Services => FrameIcon::Services.draw(15),
        Icon::World => drawn(WORLD, 15),
    };
    let who_title = crate::access::joined(&rule.who);
    let fate_title = crate::access::joined(&rule.fate.parts);
    let unfolds = rule.open.is_some();
    let more = rule.open.map(|open| unfold(view, &rule.id, open));
    let click_view = view.clone();
    let handles = view.handles;
    // The rule the user left from is in view when they come back to its answer.
    let come_back = on && view.ui.talk.selected.is_some();
    rsx! {
        div {
            key: "{key}",
            class: if on { "tlk-row on" } else { "tlk-row" },
            role: "listitem",
            "aria-current": if on { "true" },
            onmounted: move |event| {
                mounted_rows.write().insert(mount_key.clone(), event.data());
                if come_back {
                    super::reveal_issue(handles, &mount_key);
                }
            },
            onclick: move |_| {
                let id = click_id.clone();
                click_view.update(move |ui| crate::talk::click(ui, &id, unfolds))
            },
            span { class: "ic", {icon} }
            span { class: "who", title: "{who_title}", {super::access::parts(&rule.who)} }
            span {
                class: if rule.all_ports { "ports all" } else { "ports" },
                title: "{rule.ports}",
                "{rule.ports}"
            }
            {draw_fate(&rule.fate, &fate_title)}
            span { class: "by",
                {policy_link(view, rule)}
                {more}
            }
        }
    }
}

fn draw_fate(fate: &Fate, title: &str) -> Element {
    let class = match fate.tone {
        FateTone::Said => "fate",
        FateTone::Missing => "fate miss",
        FateTone::Quiet => "fate quiet",
        FateTone::Unsure => "fate ask",
    };
    rsx! {
        span { class: class, title: "{title}", {super::access::parts(&fate.parts)} }
    }
}

/// Shows or hides what a rule asks for.
fn unfold(view: &View, id: &str, open: bool) -> Element {
    let label = view.catalog().text(rights_keys::FOLD);
    let id = id.to_string();
    let click_view = view.clone();
    rsx! {
        button {
            class: if open { "rgt-more tlk-more open" } else { "rgt-more tlk-more" },
            r#type: "button",
            tabindex: "-1",
            title: "{label}",
            "aria-label": "{label}",
            "aria-expanded": if open { "true" } else { "false" },
            onclick: move |event| {
                event.stop_propagation();
                let id = id.clone();
                click_view
                    .update(move |ui| {
                        crate::talk::toggle(ui, &id);
                        Vec::new()
                    })
            },
            {icons::chevron_right(12)}
        }
    }
}

fn policy_link(view: &View, rule: &Rule) -> Element {
    let id = rule.id.clone();
    let key = rule.policy.clone();
    let kinds = std::sync::Arc::clone(&view.frame.kinds);
    let click_view = view.clone();
    let title = match &key.namespace {
        Some(namespace) => {
            format!(
                "{} / {}",
                crate::text::display_safe(namespace),
                rule.policy_name
            )
        }
        None => rule.policy_name.clone(),
    };
    rsx! {
        button {
            class: "rgt-link",
            r#type: "button",
            tabindex: "-1",
            title: "{title}",
            onclick: move |event| {
                event.stop_propagation();
                let (id, key) = (id.clone(), key.clone());
                let kinds = std::sync::Arc::clone(&kinds);
                click_view.update(move |ui| crate::talk::open_policy(ui, &id, key, &kinds))
            },
            "{rule.policy_name}"
        }
    }
}

/// What the rule above asks for, beside what the other end has.
fn draw_checks(view: &View, index: usize, checks: &Checks) -> Element {
    let catalog = view.catalog();
    let asks = catalog.text(keys::ASKS);
    let rows = checks
        .rows
        .iter()
        .enumerate()
        .map(|(index, check)| draw_check(view, index, check));
    rsx! {
        div { key: "checks-{index}", class: "tlk-cmp",
            table {
                thead {
                    tr {
                        th {}
                        th { scope: "col", "{asks}" }
                        th { scope: "col", "{checks.has}" }
                        th {}
                    }
                }
                tbody { {rows} }
            }
            for (index , hint) in checks.hints.iter().enumerate() {
                p { key: "{index}", "{hint}" }
            }
        }
    }
}

fn draw_check(view: &View, index: usize, check: &Check) -> Element {
    let (class, says) = match check.mark {
        Mark::Open | Mark::Aside => ("", keys::FITS),
        Mark::Shut => ("no", keys::DOES_NOT_FIT),
        Mark::Unsure => ("ask", keys::UNSURE),
    };
    let says = view.catalog().text(says);
    rsx! {
        tr { key: "{index}", class: class,
            th { scope: "row", "{check.what}" }
            td { title: "{check.wanted}", code { "{check.wanted}" } }
            td { title: "{check.found}",
                if check.is_said {
                    span { class: "said", "{check.found}" }
                } else {
                    code { "{check.found}" }
                }
            }
            td { title: "{says}", "aria-label": "{says}", {drawn(mark_paths(check.mark), 14)} }
        }
    }
}

// ---------------------------------------------------------------- the links that lead here

/// The first word of the line of [`related_link`]: "Network". `None` for an object that cannot
/// be an end of the page.
pub fn related_kind(view: &View, key: &ObjectKey) -> Option<String> {
    let network = kd_catalog::kinds::category_key(KindCategory::Network);
    crate::talk::is_end(key).then(|| view.catalog().text(network))
}

/// "Who may talk to it", the last line of the "Related" of the detail of a Pod, a workload or
/// a Service, its first word as wide as those above.
pub fn related_link(view: &View, key: &ObjectKey, kind: &str, kind_width: f64) -> Element {
    let text = view.catalog().text(keys::LINK);
    rsx! {
        div { class: "rel",
            span { class: "kd", width: "{kind_width}px", "{kind}" }
            {link(view, key, "rgt-link tlk-its", text)}
        }
    }
}

/// "See who may come in", after the line of the "Why?" of a Service that says a NetworkPolicy
/// limits what comes in to its Pods (rule W4).
pub fn why_link(view: &View, key: &ObjectKey) -> Element {
    let text = view.catalog().text(keys::LINK_WHY);
    link(view, key, "rgt-link tlk-why", text)
}

fn link(view: &View, key: &ObjectKey, class: &'static str, text: String) -> Element {
    let name = crate::text::display_safe(&key.name).into_owned();
    let title = view
        .catalog()
        .text_with(keys::LINK_TITLE, &[("name", &name)]);
    let key = key.clone();
    let click_view = view.clone();
    rsx! {
        button {
            class: class,
            r#type: "button",
            title: "{title}",
            onclick: move |event| {
                event.stop_propagation();
                let key = key.clone();
                click_view.update(move |ui| crate::talk::link_click(ui, key))
            },
            "{text}"
        }
    }
}

// ---------------------------------------------------------------- the icons

const OPEN: &[&str] = &["m5 12.5 4.5 4.5L19 7.5"];
const SHUT: &[&str] = &["M18 6 6 18", "m6 6 12 12"];
const UNSURE: &[&str] = &["M9 9a3 3 0 0 1 5.8 1c0 2-3 2.6-3 4", "M12 18h.01"];
const ASIDE: &[&str] = &["M6 12h12"];
const WORLD: &[&str] = &[
    "M2.5 12a9.5 9.5 0 1 0 19 0a9.5 9.5 0 1 0-19 0",
    "M12 2.5a14 14 0 0 0 0 19 14 14 0 0 0 0-19",
    "M2.5 12h19",
];

fn mark_paths(mark: Mark) -> &'static [&'static str] {
    match mark {
        Mark::Open => OPEN,
        Mark::Shut => SHUT,
        Mark::Unsure => UNSURE,
        Mark::Aside => ASIDE,
    }
}

/// An icon on the 24 grid of the icons of the frame.
fn drawn(paths: &'static [&'static str], size: u32) -> Element {
    rsx! {
        svg {
            class: "icon",
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            for (index , path) in paths.iter().enumerate() {
                path { key: "{index}", d: "{path}" }
            }
        }
    }
}
