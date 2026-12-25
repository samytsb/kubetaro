//! The page "Access rights" (Q1 to Q8 of `docs/behaviour.md`): its two tabs in the main
//! bar, its filter row with the popovers of its tokens, what the answer misses, the answer in
//! one sentence, and the table of the accounts or of the rights with the role and the binding
//! behind each. What it asks and its words are in [`crate::access`]; the link "Its rights" of
//! a ServiceAccount, in its detail ([`rights_link`]) and in the one of a Pod
//! ([`related_rights`]), is here too.

use dioxus::html::geometry::PixelsVector2D;
use dioxus::prelude::*;
use kd_api::access::{AccessReport, Account, AccountKind, RightGroup, SensitiveRight};
use kd_api::resources::ResourceId;
use kd_api::{Kind, ObjectKey};
use kd_catalog::lists::keys as list_keys;
use kd_catalog::rights::keys;

use super::{Handles, View, icons};
use crate::access::{
    AccessTab, Asked, Choice, Field, Fold, GapText, Icon, Line, Link, Page, Part, Row, Tone,
};
use crate::keys::KeyInput;
use crate::state::Region;
use crate::text::display_safe;
use crate::ui::icons::frame::FrameIcon;

/// How many grey rows stand for the table before its first data.
const SKELETON_ROWS: usize = 6;

/// The DOM id of the list of the popovers: one is open at a time.
const MENU_ID: &str = "rgt-choices";

/// The answer the tab shows ([`crate::access::shown`]).
fn report(view: &View) -> Option<&AccessReport> {
    crate::access::shown(view.data.access.as_deref(), view.ui.access.tab)
}

/// The rows for the keyboard, while the page has the focus.
pub fn stops(view: &View) -> Vec<crate::access::Stop> {
    let ui = view.state.peek();
    crate::access::shown(view.data.access.as_deref(), ui.access.tab)
        .and_then(|report| {
            crate::access::page(view.catalog(), &view.frame.kinds, report, &ui.access)
        })
        .map(|page| crate::access::stops(&page))
        .unwrap_or_default()
}

/// The rows of the open popover, from the state as it is now.
fn choices_now(view: &View) -> Vec<Choice> {
    let ui = view.state.peek();
    let Some(menu) = ui.access.menu.as_ref() else {
        return Vec::new();
    };
    crate::access::choices(
        view.catalog(),
        menu,
        &ui.access,
        view.data.access.as_deref(),
        &view.frame.kinds,
    )
}

/// A key while a popover of the page is open: it keeps them
/// ([`crate::access::menu_key`]); returns whether one is open.
pub fn menu_key(view: &View, event: &KeyboardEvent, input: &KeyInput) -> bool {
    {
        let ui = view.state.peek();
        if ui.access.menu.is_none() {
            return false;
        }
    }
    // A popover whose page left the screen (a detail in its place) holds nothing.
    if view.state.peek().list_covered() {
        view.update(crate::access::close_menu);
        return false;
    }
    let choices = choices_now(view);
    let mut handled = false;
    view.update(|ui| {
        let outcome = crate::access::menu_key(ui, input, &choices);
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
    let items: Vec<Element> = AccessTab::ALL
        .into_iter()
        .enumerate()
        .map(|(index, tab)| {
            let name = catalog.text(tab.key());
            let digit = (index + 1).to_string();
            let title =
                catalog.text_with(list_keys::VIEW_TITLE, &[("view", &name), ("key", &digit)]);
            let on = view.ui.access.tab == tab;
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
                                crate::access::set_tab(ui, tab);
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

/// The page: its filter row, then the answer.
pub fn screen(view: &View) -> Element {
    let mut handle = view.handles.table;
    let focus_on_mount = view.ui.focus == Region::Table && !view.ui.picker.open;
    let mut scroll = view.handles.access_scroll;
    let focus_view = view.clone();
    let class = if view.ui.focus == Region::Table {
        "center rgt on-slab has-focus"
    } else {
        "center rgt on-slab"
    };
    let page = report(view).and_then(|report| {
        let page = crate::access::page(view.catalog(), &view.frame.kinds, report, &view.ui.access);
        page.map(|page| (page, format!("{:?}", report.query)))
    });
    let content = match &page {
        Some((page, about)) => answer(view, page, about),
        None if crate::access::must_choose(view.data.access.as_deref(), &view.ui.access) => {
            let text = view.catalog().text(keys::CHOOSE_FIRST);
            rsx! {
                div { class: "rgt-top",
                    p { class: "rgt-lede", role: "status", "{text}" }
                }
            }
        }
        None => skeleton(view),
    };
    let about = page.map(|(_, about)| about);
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
/// (back from the detail of a role). The current row then brings itself into view
/// ([`reveal`]).
fn place_answer(view: &View, about: &str) {
    let last = view.handles.access_scroll.peek().clone();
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

/// Brings the row `key` into view at the nearest edge, below the filter row, which stays over
/// the page (best effort).
pub fn reveal(handles: Handles, key: &str) {
    let item = handles.issue_rows.read().get(key).cloned();
    let scroller = handles.table.peek().clone();
    let bar = handles.access_bar.peek().clone();
    let (Some(item), Some(scroller), Some(bar)) = (item, scroller, bar) else {
        return;
    };
    spawn(async move {
        let (Ok(row), Ok(area), Ok(bar), Ok(offset)) = (
            item.get_client_rect().await,
            scroller.get_client_rect().await,
            bar.get_client_rect().await,
            scroller.get_scroll_offset().await,
        ) else {
            return;
        };
        let clear = (area.min_y() + bar.height(), area.max_y());
        if let Some(top) =
            crate::chain::nearest_scroll_top((row.min_y(), row.max_y()), clear, offset.y)
        {
            let _ = scroller
                .scroll(PixelsVector2D::new(offset.x, top), ScrollBehavior::Instant)
                .await;
        }
    });
}

/// Grey bars where the rows will be, before the first answer.
fn skeleton(view: &View) -> Element {
    let label = view.catalog().text(keys::READING);
    rsx! {
        div { class: "rgt-wait skeleton", "aria-busy": "true", "aria-label": "{label}",
            for index in 0..SKELETON_ROWS {
                div { key: "{index}", class: "rgt-row wait",
                    span { class: "sk-dot" }
                    span { class: "sk-bar w{index}" }
                }
            }
        }
    }
}

// ---------------------------------------------------------------- the filter row

/// What is asked, and when the roles were read.
fn filter_row(view: &View) -> Element {
    let asked = match view.ui.access.tab {
        AccessTab::Who => who_tokens(view),
        AccessTab::Account => account_tokens(view),
    };
    let mut bar = view.handles.access_bar;
    rsx! {
        div { class: "fbar", onmounted: move |event| bar.set(Some(event.data())),
            {asked}
            {read_at(view)}
        }
    }
}

/// The namespace token of every list, the rights, and the verb and the resource of "Other…".
fn who_tokens(view: &View) -> Element {
    let catalog = view.catalog();
    let page = &view.ui.access;
    let other = (page.asked == Asked::Other).then(|| {
        let verb = display_safe(&page.verb).into_owned();
        let resource = display_safe(&page.resource).into_owned();
        rsx! {
            // Together on the second line when the first one has no room for both.
            div { class: "rgt-free",
                {token(view, Field::Verb, catalog.text(keys::VERB), verb, None)}
                {token(view, Field::Resource, catalog.text(keys::RESOURCE), resource, None)}
            }
        }
    });
    rsx! {
        {super::lists::namespace_token(view)}
        {rights_control(view)}
        {other}
    }
}

/// The ready rights and "Other…" (`n` goes to the next one).
fn rights_control(view: &View) -> Element {
    let catalog = view.catalog();
    let label = catalog.text(keys::QUESTIONS);
    let title = catalog.text_with(list_keys::VIEW_TITLE, &[("view", &label), ("key", "n")]);
    let buttons: Vec<Element> = Asked::ALL
        .into_iter()
        .map(|asked| {
            let on = view.ui.access.asked == asked;
            let text = catalog.text(asked.key());
            let click_view = view.clone();
            rsx! {
                button {
                    key: "{asked:?}",
                    class: if on { "on" } else { "" },
                    r#type: "button",
                    "aria-pressed": if on { "true" } else { "false" },
                    onclick: move |_| {
                        click_view
                            .update(move |ui| {
                                crate::access::ask(ui, asked);
                                Vec::new()
                            })
                    },
                    "{text}"
                }
            }
        })
        .collect();
    rsx! {
        div { class: "segm", role: "group", "aria-label": "{label}", title: "{title}",
            {buttons.into_iter()}
        }
    }
}

/// The account, and the groups of a user: the cluster does not know them.
fn account_tokens(view: &View) -> Element {
    let catalog = view.catalog();
    let page = &view.ui.access;
    let you = view
        .data
        .access
        .as_ref()
        .and_then(|report| report.you.as_ref());
    let (word, value) = match (&page.account, you) {
        (Some(account), _) => crate::access::account_text(catalog, account),
        (None, Some(you)) => (
            catalog.text(keys::YOU),
            crate::access::account_text(catalog, &you.account).1,
        ),
        (None, None) => (catalog.text(keys::ACCOUNT), catalog.text(keys::CHOOSE)),
    };
    let groups = page
        .account
        .as_ref()
        .filter(|account| account.kind == AccountKind::User)
        .map(|_| {
            let value = match page.groups.as_slice() {
                [] => catalog.text(keys::GROUPS_NONE),
                [one] => display_safe(one).into_owned(),
                many => {
                    let count = u64::try_from(many.len()).unwrap_or(u64::MAX);
                    catalog.text_count(keys::GROUPS_COUNT, count, &[])
                }
            };
            token(view, Field::Groups, catalog.text(keys::GROUPS), value, None)
        });
    rsx! {
        {token(view, Field::Account, word, value, Some("/"))}
        {groups}
    }
}

/// "Read at 14:06" and the button that reads the roles again.
fn read_at(view: &View) -> Element {
    let catalog = view.catalog();
    let report = view.data.access.as_deref();
    let reading = report.is_none_or(|report| report.reading);
    let text = match report.and_then(|report| report.read_at) {
        Some(at) if !reading => catalog.text_with(keys::READ_AT, &[("time", &catalog.time(at))]),
        _ => catalog.text(keys::READING),
    };
    let label = catalog.text(keys::REFRESH);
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
                disabled: reading,
                onclick: move |_| click_view.update(|_| crate::access::refresh()),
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
    let menu = view
        .ui
        .access
        .menu
        .as_ref()
        .filter(|menu| menu.field == field);
    let open = menu.is_some();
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
                        click_view.update(move |ui| crate::access::toggle_menu(ui, field))
                    },
                    span { class: "k", "{word}" }
                    span { class: "v", "{value}" }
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
    let Some(menu) = view.ui.access.menu.as_ref() else {
        return rsx! {};
    };
    let field = menu.field;
    let placeholder = view.catalog().text(match field {
        Field::Account => keys::FIND_ACCOUNT,
        Field::Groups => keys::FIND_GROUP,
        Field::Verb => keys::FIND_VERB,
        Field::Resource => keys::FIND_RESOURCE,
    });
    let rows = crate::access::choices(
        view.catalog(),
        menu,
        &view.ui.access,
        view.data.access.as_deref(),
        &view.frame.kinds,
    );
    let class = match field {
        Field::Account | Field::Groups => "ns-menu rgt-menu wide on-slab",
        Field::Verb => "ns-menu rgt-menu verbs on-slab",
        // It ends with its token: a small window has no room at the right of it.
        Field::Resource => "ns-menu rgt-menu end on-slab",
    };
    let cursor = menu.cursor.min(rows.len().saturating_sub(1));
    let query = menu.query.clone();
    let active = choice_id(cursor);
    let items: Vec<Element> = rows
        .into_iter()
        .enumerate()
        .map(|(index, choice)| choice_row(view, field, index, index == cursor, choice))
        .collect();
    let outside_view = view.clone();
    let input_view = view.clone();
    let mut list_handle = view.handles.namespace_list;
    rsx! {
        div {
            class: "menu-catcher",
            "aria-hidden": "true",
            onclick: move |_| outside_view.update(crate::access::close_menu),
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
                                crate::access::set_menu_query(ui, text);
                                Vec::new()
                            })
                    },
                }
            }
            ul {
                id: MENU_ID,
                class: "chooser ns-list",
                role: "listbox",
                "aria-multiselectable": if field == Field::Groups { "true" } else { "false" },
                "aria-label": "{label}",
                onmounted: move |event| list_handle.set(Some(event.data())),
                {items.into_iter()}
            }
        }
    }
}

/// One row of a popover: what is in force has a check, the groups each have a box.
fn choice_row(view: &View, field: Field, index: usize, keyboard: bool, choice: Choice) -> Element {
    let Choice {
        label,
        hint,
        checked,
        pick,
    } = choice;
    let many = field == Field::Groups;
    // An account reads as in the table; what is written as in a role is in mono.
    let name_class = match field {
        Field::Account | Field::Groups => "name",
        Field::Verb | Field::Resource => "name mono",
    };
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
            // By its place: two accounts of different kinds may have one name.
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
                        if let Some(menu) = ui.access.menu.as_mut() {
                            menu.cursor = index;
                        }
                        Vec::new()
                    })
            },
            onclick: move |_| {
                let pick = pick.clone();
                click_view.update(move |ui| crate::access::pick(ui, pick))
            },
            if many {
                span { class: if checked { "box on" } else { "box" },
                    if checked {
                        {icons::check(12)}
                    }
                }
            } else {
                span { class: "rgt-check",
                    if checked {
                        {icons::check(12)}
                    }
                }
            }
            span { class: name_class, "{label}" }
            if let Some(hint) = hint {
                span { class: "rgt-hint", "{hint}" }
            }
        }
    }
}

// ---------------------------------------------------------------- the answer

/// What is missing, the sentence, the facts, the table, then what the page does not know.
fn answer(view: &View, page: &Page, about: &str) -> Element {
    let catalog = view.catalog();
    let current = crate::access::current_id(page, &view.ui.access);
    let has_rows = page.lines.iter().any(|line| matches!(line, Line::Row(_)));
    let lines: Vec<Element> = page
        .lines
        .iter()
        .enumerate()
        .map(|(index, line)| draw_line(view, index, line, current.as_deref()))
        .collect();
    let columns = [
        page.first_column.clone(),
        catalog.text(keys::COL_VERBS),
        catalog.text(keys::COL_WHERE),
        catalog.text(keys::COL_ROLE),
        catalog.text(keys::COL_BINDING),
    ];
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
                        span { key: "{index}", {parts(fact)} }
                    }
                }
            }
        }
    };
    rsx! {
        {gaps(view, &page.gaps)}
        {top}
        if has_rows {
            div { class: "rgt-head", "aria-hidden": "true",
                span {}
                for (index , column) in columns.into_iter().enumerate() {
                    span { key: "{index}", "{column}" }
                }
            }
        }
        div { class: "rgt-list", role: "list", {lines.into_iter()} }
        div { class: "rgt-limits",
            for (index , limit) in page.limits.iter().enumerate() {
                p { key: "{index}", "{limit}" }
            }
        }
    }
}

/// Why the answer is not whole, each reason with the command that checks it.
fn gaps(view: &View, gaps: &[GapText]) -> Element {
    if gaps.is_empty() {
        return rsx! {};
    }
    let catalog = view.catalog();
    let title = catalog.text(keys::INCOMPLETE);
    let copy = catalog.text(kd_catalog::keys::ACTION_COPY);
    let rows: Vec<Element> = gaps
        .iter()
        .enumerate()
        .map(|(index, gap)| {
            let id = format!("rgt-command-{index}");
            let copied = super::banner::copied_text(view, &id);
            let click_view = view.clone();
            let click_id = id.clone();
            let text = &gap.text;
            rsx! {
                div { key: "{index}", class: "rgt-gap",
                    div {
                        p {
                            if index == 0 {
                                b { "{title}" }
                            }
                            "{text}"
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
                            onclick: move |_| super::banner::copy_command(&click_view, &click_id),
                            "{copy}"
                        }
                    }
                }
            }
        })
        .collect();
    rsx! {
        section { class: "rgt-gaps", "aria-label": "{title}",
            {rows.into_iter()}
        }
    }
}

/// The parts of a text, each in its tone.
fn parts(parts: &[Part]) -> Element {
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
        Line::Section(title, count) => {
            let count = view.catalog().count(*count);
            rsx! {
                h2 { key: "section-{index}", class: "rgt-sec",
                    "{title}"
                    span { class: "c", "{count}" }
                }
            }
        }
        Line::Row(line) => row(view, line, current == Some(line.id.as_str())),
        Line::Fold(line) => fold(view, line, current == Some(line.id.as_str())),
        Line::Text(text) => rsx! {
            p { key: "text-{index}", class: "rgt-text", "{text}" }
        },
        Line::Note(text) => rsx! {
            p { key: "note-{index}", class: "rgt-note", "{text}" }
        },
    }
}

/// An account with its right, or a right of the account. The role and the binding open their
/// detail; what more there is unfolds under it.
fn row(view: &View, row: &Row, on: bool) -> Element {
    let mut class = String::from("rgt-row");
    if row.parent.is_some() {
        class.push_str(" in");
    }
    if on {
        class.push_str(" on");
    }
    let key = row.id.clone();
    let mount_key = key.clone();
    let mut mounted_rows = view.handles.issue_rows;
    let name_title = crate::access::joined(&row.name);
    let place = &row.place;
    let place_title = place.title.clone().unwrap_or_else(|| place.text.clone());
    let click_view = view.clone();
    let clicked = row.clone();
    let more = row
        .open
        .map(|open| unfold(view, &row.id, open, row.others.as_deref()));
    let handles = view.handles;
    // The row the user left from is in view when they come back to its answer.
    let come_back = on && view.ui.access.selected.is_some();
    rsx! {
        div {
            key: "{key}",
            class: "{class}",
            role: "listitem",
            "aria-current": if on { "true" },
            onmounted: move |event| {
                mounted_rows.write().insert(mount_key.clone(), event.data());
                if come_back {
                    reveal(handles, &mount_key);
                }
            },
            onclick: move |_| {
                let clicked = clicked.clone();
                click_view.update(move |ui| crate::access::click(ui, &clicked))
            },
            span { class: "rgt-ic",
                if let Some(icon) = row.icon {
                    {draw_icon(icon)}
                }
            }
            span { class: "rgt-name", title: "{name_title}", {parts(&row.name)} }
            span { class: "rgt-verbs", title: "{row.verbs}", "{row.verbs}" }
            span {
                class: if place.everywhere { "rgt-where all" } else { "rgt-where" },
                title: "{place_title}",
                "{place.text}"
            }
            span { class: "rgt-by", {link(view, &row.id, &row.role)} }
            span { class: "rgt-by", {link(view, &row.id, &row.binding)} {more} }
        }
    }
}

/// "and 2 others" and its chevron: what is under the row.
fn unfold(view: &View, id: &str, open: bool, others: Option<&str>) -> Element {
    let label = view.catalog().text(keys::FOLD);
    let id = id.to_string();
    let click_view = view.clone();
    rsx! {
        button {
            class: if open { "rgt-more open" } else { "rgt-more" },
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
                        crate::access::toggle(ui, &id);
                        Vec::new()
                    })
            },
            if let Some(others) = others {
                span { "{others}" }
            }
            {icons::chevron_right(12)}
        }
    }
}

/// A role or a binding: a click opens its detail.
fn link(view: &View, row: &str, link: &Link) -> Element {
    let name = &link.name;
    let title = match link.kind {
        Some(kind) => format!("{kind} {name}"),
        None => name.clone(),
    };
    let opened = link
        .opens
        .as_ref()
        .map(|key| open_button(view, row, key, name, &title));
    rsx! {
        if let Some(kind) = link.kind {
            span { class: "k", "{kind}" }
        }
        if let Some(opened) = opened {
            {opened}
        } else {
            span { class: "rgt-gone", title: "{title}", "{name}" }
        }
    }
}

fn open_button(view: &View, row: &str, key: &ObjectKey, name: &str, title: &str) -> Element {
    let row = row.to_string();
    let key = key.clone();
    let kinds = std::sync::Arc::clone(&view.frame.kinds);
    let click_view = view.clone();
    rsx! {
        button {
            class: "rgt-link",
            r#type: "button",
            tabindex: "-1",
            title: "{title}",
            onclick: move |event| {
                event.stop_propagation();
                let (row, key) = (row.clone(), key.clone());
                let kinds = std::sync::Arc::clone(&kinds);
                click_view.update(move |ui| crate::access::link_click(ui, &row, key, &kinds))
            },
            "{name}"
        }
    }
}

/// A folded line: a click shows its rows.
fn fold(view: &View, fold: &Fold, on: bool) -> Element {
    let key = fold.id.clone();
    let mount_key = key.clone();
    let click_id = key.clone();
    let mut mounted_rows = view.handles.issue_rows;
    let click_view = view.clone();
    let mut class = String::from("rgt-fold");
    for (is, name) in [(fold.open, " open"), (on, " on")] {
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
            title: "{fold.title}{fold.text}",
            "aria-expanded": if fold.open { "true" } else { "false" },
            "aria-current": if on { "true" },
            onmounted: move |event| {
                mounted_rows.write().insert(mount_key.clone(), event.data());
            },
            onclick: move |_| {
                let id = click_id.clone();
                click_view
                    .update(move |ui| {
                        crate::access::toggle(ui, &id);
                        Vec::new()
                    })
            },
            span { class: "rgt-ic", {icons::chevron_right(13)} }
            span { class: "rgt-title",
                b { "{fold.title}" }
                "{fold.text}"
            }
        }
    }
}

// ---------------------------------------------------------------- the icons

const USER: &[&str] = &[
    "M19 21v-2a4 4 0 0 0-4-4H9a4 4 0 0 0-4 4v2",
    "M8 7a4 4 0 1 0 8 0a4 4 0 1 0-8 0",
];
const GROUP: &[&str] = &[
    "M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2",
    "M5 7a4 4 0 1 0 8 0a4 4 0 1 0-8 0",
    "M16 3.13a4 4 0 0 1 0 7.74M22 21v-2a4 4 0 0 0-3-3.87",
];
/// The account of a program.
const ROBOT: &[&str] = &[
    "M12 8V4H8",
    "M6 8h12a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2v-8a2 2 0 0 1 2-2z",
    "M2 14h2M20 14h2M15 13v2M9 13v2",
];
const KEY: &[&str] = &[
    "M2.5 15.5a5 5 0 1 0 10 0a5 5 0 1 0-10 0",
    "m21 2-9.6 9.6",
    "m15.5 7.5 3 3L22 7l-3-3",
];
const TERMINAL: &[&str] = &[
    "m7 10 3 2.5L7 15M13 15h4",
    "M4.5 4h15A2.5 2.5 0 0 1 22 6.5v11a2.5 2.5 0 0 1-2.5 2.5h-15A2.5 2.5 0 0 1 2 17.5v-11A2.5 2.5 0 0 1 4.5 4z",
];
const POD: &[&str] = &[
    "M21 16V8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73l7 4a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16z",
];
/// Every other sensitive right: a shield.
const SHIELD: &[&str] = &[
    "M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z",
];
const TRASH: &[&str] = &[
    "M3 6h18",
    "M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6",
    "M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2",
];
const PEN: &[&str] = &["M17 3a2.85 2.83 0 1 1 4 4L7.5 20.5 2 22l1.5-5.5Z"];
const EYE: &[&str] = &[
    "M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7-10-7-10-7",
    "M9 12a3 3 0 1 0 6 0a3 3 0 1 0-6 0",
];
const DOTS: &[&str] = &[
    "M4 12a1 1 0 1 0 2 0a1 1 0 1 0-2 0M11 12a1 1 0 1 0 2 0a1 1 0 1 0-2 0M18 12a1 1 0 1 0 2 0a1 1 0 1 0-2 0",
];

/// The icon of a row, on the 24 grid of the icons of the frame.
fn draw_icon(icon: Icon) -> Element {
    let paths = match icon {
        Icon::Account(AccountKind::User) => USER,
        Icon::Account(AccountKind::Group) => GROUP,
        Icon::Account(AccountKind::ServiceAccount) => ROBOT,
        Icon::Right(RightGroup::Sensitive(right)) => match right {
            SensitiveRight::ReadSecrets | SensitiveRight::CreateTokens => KEY,
            SensitiveRight::OpenShell => TERMINAL,
            SensitiveRight::CreatePods => POD,
            _ => SHIELD,
        },
        Icon::Right(RightGroup::Delete) => TRASH,
        Icon::Right(RightGroup::Change) => PEN,
        Icon::Right(RightGroup::Read) => EYE,
        Icon::Right(RightGroup::Other) => DOTS,
    };
    rsx! {
        svg {
            class: "icon",
            width: "15",
            height: "15",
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

// ---------------------------------------------------------------- the link of a detail

/// The account an object is: a ServiceAccount only.
fn account_of(key: &ObjectKey) -> Option<Account> {
    let namespace = key.namespace.as_deref()?;
    (key.kind == Kind::Resource(ResourceId::of("", "serviceaccounts")))
        .then(|| Account::service_account(namespace, &key.name))
}

/// "Its rights", on top of the detail of a ServiceAccount: opens the page on what it can do.
pub fn rights_link(view: &View, key: &ObjectKey) -> Option<Element> {
    let label = view.catalog().text(keys::OF_OBJECT);
    let icon = FrameIcon::Rights.draw(14);
    rights_button(
        view,
        key,
        "full-why rgt-its",
        rsx! {
            {icon}
            span { "{label}" }
        },
    )
}

/// The same after the name of a ServiceAccount among the related objects of a detail (the one
/// a Pod runs as), with its text so that the line keeps its room.
pub fn related_rights(view: &View, key: &ObjectKey) -> Option<(String, Element)> {
    let label = view.catalog().text(keys::OF_OBJECT);
    let text = label.clone();
    rights_button(view, key, "rst rgt-link rgt-its", rsx! { "{text}" }).map(|link| (label, link))
}

fn rights_button(
    view: &View,
    key: &ObjectKey,
    class: &'static str,
    content: Element,
) -> Option<Element> {
    let account = account_of(key)?;
    let name = display_safe(&account.name);
    let title = view
        .catalog()
        .text_with(keys::OF_OBJECT_TITLE, &[("name", &name)]);
    let click_view = view.clone();
    Some(rsx! {
        button {
            class,
            r#type: "button",
            title: "{title}",
            onclick: move |_| {
                let account = account.clone();
                click_view.update(move |ui| crate::access::rights_click(ui, account))
            },
            {content}
        }
    })
}
