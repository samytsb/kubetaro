//! The page "Compare" (S1 to S10 of `docs/behaviour.md`): the names of the two sides over their
//! columns, each with its menu, then one row per object that is not the same. Before another
//! cluster is read, the page asks here. Its rules and its words are in [`crate::compare`]; the
//! button that opens it, on the list of the Namespaces, is here too ([`namespaces_button`]).

use dioxus::html::geometry::PixelsVector2D;
use dioxus::prelude::*;
use kd_api::compare::{CompareGroup, CompareReport, ComparedPlace, Side};
use kd_api::view::is_namespace_name;
use kd_catalog::compare::keys;

use super::icons::frame::FrameIcon;
use super::upgrade::parts;
use super::{View, icons, with_key};
use crate::clipboard;
use crate::compare::{
    Cell, Center, Choice, Cluster, Detail, Door, Fold, GapText, Inside, Line, Lone, Offer, Page,
    Panel, Pick, Question, Row, Shown, SideMenu, SideName, World,
};
use crate::keys::{Effect, KeyInput, KeyName, focus_region};
use crate::live::Banner;
use crate::shortcuts::Stroke;
use crate::state::{Region, UiState};
use crate::text::display_safe;
use crate::upgrade::{Enter, joined};

/// How many grey rows stand for the page before its first data.
const SKELETON_ROWS: usize = 6;

/// The id of the hidden text "Copy as Markdown" copies where the webview copies.
const MARKDOWN_ID: &str = "cmp-markdown";

/// The id of the login command of the other cluster.
const COMMAND_ID: &str = "cmp-login-command";

/// The id of the list of the menu.
const MENU_ID: &str = "cmp-menu";

/// The id of the namespace to read on the other cluster.
const NAMESPACE_ID: &str = "cmp-namespace";

/// What the page is about in the state `ui`: its two sides, and the report about them.
struct Sides<'a> {
    left: String,
    right: Option<ComparedPlace>,
    report: Option<&'a CompareReport>,
}

impl Sides<'_> {
    fn of<'a>(view: &'a View, ui: &UiState) -> Sides<'a> {
        let left = crate::compare::left(ui, view.frame.open_context());
        let right = ui.compare.right.clone();
        let report = view.data.compare.as_deref();
        Sides {
            report: crate::compare::about(report, &left, right.as_ref()),
            left,
            right,
        }
    }

    fn world<'a>(&'a self, view: &'a View) -> World<'a> {
        World {
            contexts: &view.frame.contexts,
            left: &self.left,
            right: self.right.as_ref(),
            now: view.frame.now,
        }
    }
}

fn center(view: &View, ui: &UiState) -> Center {
    let sides = Sides::of(view, ui);
    let world = sides.world(view);
    crate::compare::center(view.catalog(), &world, sides.report, &ui.compare)
}

/// What the keyboard moves through, while the page has the focus.
pub fn shown(view: &View) -> Shown {
    let ui = view.state.peek();
    let center = center(view, &ui);
    Shown {
        asks: matches!(center.panel, Some(Panel::Ask(_))),
        failed: matches!(center.panel, Some(Panel::Failed(_))),
        answered: center.page.is_some(),
        stops: center
            .page
            .as_ref()
            .map(crate::compare::stops)
            .unwrap_or_default(),
    }
}

// ---------------------------------------------------------------- the page

/// The page: its filter row once there is an answer, its two sides, then what they have.
pub fn screen(view: &View) -> Element {
    let mut handle = view.handles.table;
    let focus_on_mount = view.ui.focus == Region::Table && !view.ui.picker.open;
    let mut scroll = view.handles.compare_scroll;
    let sides = Sides::of(view, &view.ui);
    let about = format!("{}/{:?}", sides.left, sides.right);
    let scrolled = about.clone();
    let focus_view = view.clone();
    let class = if view.ui.focus == Region::Table {
        "center cmp on-slab has-focus"
    } else {
        "center cmp on-slab"
    };
    let Center { panel, page } = center(view, &view.ui);
    let bar = page.as_ref().map(|page| filter_row(view, page));
    let page = page.map(|page| answer(view, &page, about, &sides));
    let names = page.is_none().then(|| side_row(view, &sides, false));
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
            // Not reactive: only the next mount of an answer reads it ([`place`]).
            onscroll: move |event| scroll.set((scrolled.clone(), event.scroll_top())),
            onfocus: move |_| {
                focus_view
                    .update(|ui| {
                        ui.focus = Region::Table;
                        Vec::new()
                    })
            },
            {bar}
            {names}
            if let Some(panel) = &panel {
                {draw_panel(view, panel, page.is_some())}
            }
            {page}
        }
    }
}

/// Puts the page at its top for two other sides, and where it was for the last ones (back from
/// the detail of an object).
fn place(view: &View, about: &str) {
    let last = view.handles.compare_scroll.peek().clone();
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

/// Grey bars where the rows will be, before the first answer.
fn skeleton(view: &View) -> Element {
    let label = view.catalog().text(keys::READING);
    rsx! {
        div { class: "cmp-wait skeleton", "aria-busy": "true", "aria-label": "{label}",
            for index in 0..SKELETON_ROWS {
                div { key: "{index}", class: "cmp-bar",
                    span { class: "sk-dot" }
                    span { class: "sk-bar w{index}" }
                    span { class: "sk-bar meta" }
                }
            }
        }
    }
}

// ---------------------------------------------------------------- the filter row

/// The groups, the copy, and when the two sides were read.
fn filter_row(view: &View, page: &Page) -> Element {
    let mut bar = view.handles.filter_row;
    let show = view.catalog().text(keys::SHOW);
    let chips = page
        .groups
        .iter()
        .map(|(group, count)| chip(view, *group, *count));
    rsx! {
        div { class: "fbar", onmounted: move |event| bar.set(Some(event.data())),
            if !page.groups.is_empty() {
                span { class: "cmp-show", "{show}" }
                div { class: "cmp-groups", {chips} }
            }
            div { class: "fbar-right", {copy_button(view)} {read_at(view)} }
        }
    }
}

/// A group of differences, with how many objects have one. A click hides it, or shows it.
fn chip(view: &View, group: CompareGroup, count: usize) -> Element {
    let catalog = view.catalog();
    let name = catalog.text(crate::compare::group_key(group));
    let on = !view.ui.compare.hidden.contains(&group);
    let title = if on {
        keys::HIDE_GROUP
    } else {
        keys::SHOW_GROUP
    };
    let title = catalog.text_with(title, &[("group", &name)]);
    let count = catalog.count(count as u64);
    let click_view = view.clone();
    rsx! {
        button {
            key: "{group.id()}",
            class: if on { "cmp-chip" } else { "cmp-chip off" },
            r#type: "button",
            title: "{title}",
            "aria-pressed": if on { "true" } else { "false" },
            onclick: move |_| {
                click_view.update(move |ui| crate::compare::toggle_group(ui, group))
            },
            if !on {
                {icons::eye_off(13)}
            }
            "{name}"
            span { class: "c", "{count}" }
        }
    }
}

/// "Copier en Markdown", then that it is copied.
fn copy_button(view: &View) -> Element {
    let label = view.catalog().text(keys::COPY);
    let copied = super::banner::copied_text(view, MARKDOWN_ID, &reading(view));
    let source = clipboard::COPIES_IN_WEBVIEW
        .then(|| markdown(view))
        .flatten();
    let click_view = view.clone();
    rsx! {
        if let Some(copied) = copied {
            span { class: "copied", role: "status", "{copied}" }
        }
        button {
            class: "btn small cmp-quiet",
            r#type: "button",
            title: "{label}",
            "aria-label": "{label}",
            onclick: move |_| click_view.update(|_| vec![Effect::CopyCompare]),
            {icons::copy(14)}
            span { class: "cmp-label", "{label}" }
            span { class: "kbd", "y" }
        }
        if let Some(source) = source {
            pre { id: MARKDOWN_ID, class: "copy-source selectable", "aria-hidden": "true", "{source}" }
        }
    }
}

fn markdown(view: &View) -> Option<String> {
    let ui = view.state.peek();
    let sides = Sides::of(view, &ui);
    let world = sides.world(view);
    crate::compare::markdown(view.catalog(), &world, sides.report, &ui.compare)
}

/// Copies the page in Markdown, then says so.
pub fn copy(view: &View) {
    if let Some(text) = markdown(view) {
        super::banner::copy_text(view, MARKDOWN_ID, &text, note_copy);
    }
}

/// The page is in the clipboard: its button says so.
pub(super) fn note_copy(view: &View) {
    super::banner::note_copied(view, MARKDOWN_ID, &reading(view));
}

/// What the page shows, for its note ([`crate::state::CopiedText`]): when it was read.
fn reading(view: &View) -> String {
    let sides = Sides::of(view, &view.ui);
    format!("{:?}", sides.report.and_then(|report| report.read_at))
}

/// "Lu à 14:06" and the button that reads both sides again.
fn read_at(view: &View) -> Element {
    let catalog = view.catalog();
    let sides = Sides::of(view, &view.ui);
    let reading = sides.report.is_none_or(|report| report.reading);
    let text = match sides.report.and_then(|report| report.read_at) {
        Some(at) if !reading => {
            let time = catalog.date_time(at, view.frame.now);
            catalog.text_with(kd_catalog::rights::keys::READ_AT, &[("time", &time)])
        }
        _ => catalog.text(keys::READING),
    };
    let label = catalog.text(keys::REFRESH);
    let title = with_key(&label, "r");
    let click_view = view.clone();
    rsx! {
        div { class: "cmp-read", role: "status",
            span { "{text}" }
            button {
                class: "cmp-again",
                r#type: "button",
                title: "{title}",
                "aria-label": "{label}",
                "aria-disabled": if reading { "true" },
                onclick: move |_| {
                    if !reading {
                        click_view.update(|_| crate::compare::refresh());
                    }
                },
                {icons::sync(15)}
            }
        }
    }
}

// ---------------------------------------------------------------- the two sides

/// The names of the two sides, over their columns: they stay there while the rows scroll. Under
/// a filter row they have the titles of the first columns too.
fn side_row(view: &View, sides: &Sides<'_>, titles: bool) -> Element {
    let catalog = view.catalog();
    let world = sides.world(view);
    let [left, right] = crate::compare::side_names(catalog, &world, sides.report);
    let object = catalog.text(keys::COL_OBJECT);
    let what = catalog.text(keys::COL_WHAT);
    let mut over = view.handles.compare_sides;
    rsx! {
        div {
            class: if titles { "cmp-sides cmp-grid" } else { "cmp-sides cmp-grid alone" },
            onmounted: move |event| over.set(Some(event.data())),
            span {}
            span { class: "h",
                if titles {
                    "{object}"
                }
            }
            span { class: "h",
                if titles {
                    "{what}"
                }
            }
            {side(view, Side::Left, &left)}
            {side(view, Side::Right, &right)}
        }
    }
}

/// The name of a side, and the menu that changes it (`1` and `2`).
fn side(view: &View, side: Side, name: &SideName) -> Element {
    let (label, key) = match side {
        Side::Left => (keys::SIDE_LEFT, "1"),
        Side::Right => (keys::SIDE_RIGHT, "2"),
    };
    let label = view.catalog().text(label);
    let title = with_key(&label, key);
    let menu = view.ui.compare.menu.as_ref();
    let menu = menu.filter(|menu| menu.side == side);
    let class = match (side, menu.is_some()) {
        (Side::Left, false) => "cmp-side",
        (Side::Left, true) => "cmp-side open",
        (Side::Right, false) => "cmp-side end",
        (Side::Right, true) => "cmp-side end open",
    };
    let click_view = view.clone();
    let full = format!("{title}\n{}\n{}", name.big, name.small);
    rsx! {
        div { class: class,
            button {
                r#type: "button",
                title: "{full}",
                "aria-label": "{label}, {name.big}, {name.small}",
                "aria-haspopup": "listbox",
                "aria-expanded": if menu.is_some() { "true" } else { "false" },
                onclick: move |_| {
                    click_view.update(move |ui| crate::compare::toggle_menu(ui, side))
                },
                span { class: "t",
                    span { class: "big", "{name.big}" }
                    span { class: "small", "{name.small}" }
                }
                span { class: "chev", {FrameIcon::Open.draw(14)} }
            }
            if let Some(menu) = menu {
                {popover(view, menu, &label)}
            }
        }
    }
}

/// What a side can be, from the state as it is now.
fn offer(view: &View) -> Offer {
    let safe = |text: &str| display_safe(text).into_owned();
    let open = view.frame.open_context();
    let clusters = view.frame.contexts.iter().filter(|own| !own.current);
    Offer {
        open: open.map(|open| safe(&open.short_name)).unwrap_or_default(),
        namespaces: crate::lists::namespace_choices(&view.frame, &view.ui.namespace),
        all: view.frame.kinds.namespaces.is_some(),
        clusters: clusters
            .map(|own| Cluster {
                context: own.name.clone(),
                label: safe(&own.short_name),
                hint: super::picker::auth_label(view, &own.auth),
                supported: own.auth.is_supported(),
            })
            .collect(),
    }
}

/// The rows of the open menu.
fn choices_now(view: &View, ui: &UiState) -> Vec<Choice> {
    let Some(menu) = ui.compare.menu.as_ref() else {
        return Vec::new();
    };
    let left = crate::compare::left(ui, view.frame.open_context());
    let right = ui.compare.right.as_ref();
    crate::compare::choices(view.catalog(), menu, &left, right, &offer(view))
}

fn choice_id(index: usize) -> String {
    format!("{MENU_ID}-{index}")
}

/// Scrolls the menu so that its row `index` is visible.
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

/// A key while the menu of a side is open: it keeps them ([`crate::compare::menu_key`]);
/// returns whether one is open.
pub fn menu_key(view: &View, event: &KeyboardEvent, input: &KeyInput) -> bool {
    if view.state.peek().compare.menu.is_none() {
        return false;
    }
    // A menu whose page left the screen (a detail in its place) holds nothing.
    if view.state.peek().list_covered() {
        view.update(crate::compare::close_menu);
        return false;
    }
    let choices = choices_now(view, &view.state.peek());
    let open = view.frame.open_context().cloned();
    let mut handled = false;
    view.update(|ui| {
        let outcome = crate::compare::menu_key(ui, input, &choices, open.as_ref());
        handled = outcome.handled;
        outcome.effects
    });
    if handled {
        event.prevent_default();
        event.stop_propagation();
    }
    true
}

/// The menu of a side, as the one of the namespace token: a click outside closes it, its
/// search field takes the focus, the row of the keyboard is highlighted.
fn popover(view: &View, menu: &SideMenu, label: &str) -> Element {
    let catalog = view.catalog();
    let (placeholder, foot) = match menu.side {
        Side::Left => (keys::FIND_LEFT, None),
        Side::Right => (keys::FIND_RIGHT, Some(catalog.text(keys::MENU_FOOT))),
    };
    let placeholder = catalog.text(placeholder);
    let rows = choices_now(view, &view.ui);
    let none = rows.is_empty().then(|| catalog.text(keys::MENU_NONE));
    let cursor = menu.cursor.min(rows.len().saturating_sub(1));
    let query = menu.query.clone();
    let active = choice_id(cursor);
    let items: Vec<Element> = rows
        .into_iter()
        .enumerate()
        .flat_map(|(index, mut choice)| {
            let title = choice.group.take().map(|group| {
                rsx! {
                    li { key: "group-{index}", class: "g", role: "presentation", "{group}" }
                }
            });
            let row = choice_row(view, index, index == cursor, choice);
            title.into_iter().chain(std::iter::once(row))
        })
        .collect();
    let outside_view = view.clone();
    let input_view = view.clone();
    let handles = view.handles;
    let mut list_handle = handles.namespace_list;
    rsx! {
        div {
            class: "menu-catcher",
            "aria-hidden": "true",
            onclick: move |_| outside_view.update(crate::compare::close_menu),
        }
        div {
            class: "ns-menu cmp-menu on-slab",
            // A press in the menu must not start a window drag.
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
                    onmounted: move |event| super::protected::focus_on_mount(handles, &event),
                    oninput: move |event| {
                        let text = event.value();
                        input_view
                            .update(move |ui| {
                                crate::compare::set_query(ui, text);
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
            if let Some(none) = none {
                p { class: "ns-none", "{none}" }
            }
            if let Some(foot) = foot {
                p { class: "foot", "{foot}" }
            }
        }
    }
}

/// One row of the menu.
fn choice_row(view: &View, index: usize, keyboard: bool, choice: Choice) -> Element {
    let Choice {
        label,
        hint,
        checked,
        pick,
        group: _,
    } = choice;
    let id = choice_id(index);
    let mount_key = id.clone();
    let mut rows_handle = view.handles.namespace_rows;
    let hover_view = view.clone();
    let click_view = view.clone();
    let open = view.frame.open_context().cloned();
    let title = match &hint {
        Some(hint) => format!("{label}, {hint}"),
        None => label.clone(),
    };
    let class = match (keyboard, &pick) {
        (true, Pick::Nothing) => "option sel fixed",
        (false, Pick::Nothing) => "option fixed",
        (true, _) => "option sel",
        (false, _) => "option",
    };
    rsx! {
        li {
            // By its place: a namespace and a context may have one name.
            key: "{id}",
            id: "{id}",
            class: class,
            role: "option",
            title: "{title}",
            "aria-selected": if checked { "true" } else { "false" },
            "aria-disabled": if pick == Pick::Nothing { "true" },
            onmounted: move |event| {
                rows_handle.write().insert(mount_key.clone(), event.data());
            },
            onmouseenter: move |_| {
                hover_view
                    .update(move |ui| {
                        if let Some(menu) = ui.compare.menu.as_mut() {
                            menu.cursor = index;
                        }
                        Vec::new()
                    })
            },
            onclick: move |_| {
                let pick = pick.clone();
                let open = open.clone();
                click_view.update(move |ui| crate::compare::pick(ui, pick, open.as_ref()))
            },
            span { class: "rgt-check",
                if checked {
                    {icons::check(12)}
                }
            }
            span { class: "name", "{label}" }
            if let Some(hint) = hint {
                span { class: "hint", "{hint}" }
            }
        }
    }
}

// ---------------------------------------------------------------- in place of the answer

/// `over`: the last answer stays under it.
fn draw_panel(view: &View, panel: &Panel, over: bool) -> Element {
    match panel {
        Panel::Wait => skeleton(view),
        Panel::Choose(title, text) => {
            let choose = view.catalog().text(keys::SIDE_CHOOSE);
            let click_view = view.clone();
            rsx! {
                section { class: "cmp-ask",
                    h2 { "{title}" }
                    p { "{text}" }
                    div { class: "acts",
                        button {
                            class: "btn primary",
                            r#type: "button",
                            onclick: move |_| {
                                click_view
                                    .update(|ui| crate::compare::toggle_menu(ui, Side::Right))
                            },
                            "{choose}"
                            span { class: "kbd", "2" }
                        }
                    }
                }
            }
        }
        Panel::Ask(question) => ask(view, question),
        Panel::Busy(banner) => state(view, banner, false, over),
        Panel::Failed(banner) => state(view, banner, true, over),
        Panel::Absent(names) => {
            let nothing = view.catalog().text(keys::NOTHING_COMPARED);
            rsx! {
                section { class: "cmp-ask", role: "status",
                    for (index , name) in names.iter().enumerate() {
                        h2 { key: "{index}", "{name}" }
                    }
                    p { "{nothing}" }
                }
            }
        }
    }
}

/// The question before another cluster is read: what will be contacted, which namespace, which
/// program will run. Enter reads it, Escape goes back.
fn ask(view: &View, question: &Question) -> Element {
    let catalog = view.catalog();
    let cluster = catalog.text(keys::ASK_CLUSTER);
    let namespace = catalog.text(keys::ASK_NAMESPACE);
    let access = catalog.text(keys::ASK_ACCESS);
    let read = catalog.text(keys::ASK_READ);
    let keycap = view.cap(Stroke::Enter);
    let cancel = catalog.text(kd_catalog::keys::ACTION_CANCEL);
    let compare = &view.ui.compare;
    let typed = match (&compare.typed, &compare.right) {
        (Some(typed), _) => typed.clone(),
        (None, Some(right)) => right.namespace.clone(),
        (None, None) => String::new(),
    };
    let ready = is_namespace_name(&crate::compare::namespace_asked(compare));
    let input_view = view.clone();
    let focus_view = view.clone();
    let enter_view = view.clone();
    let read_view = view.clone();
    let cancel_view = view.clone();
    let handles = view.handles;
    let mut field = handles.compare_field;
    rsx! {
        section { class: "cmp-ask", "aria-label": "{question.title}",
            h2 { "{question.title}" }
            if let Some(note) = &question.note {
                p {
                    class: "note",
                    role: "status",
                    onmounted: move |_| correct(handles),
                    "{note}"
                }
            }
            p { "{question.text}" }
            div { class: "field",
                span { "{cluster}" }
                span { class: "own",
                    b { "{question.cluster}" }
                    " "
                    span { class: "host", title: "{question.server}", "{question.server}" }
                }
                label { r#for: NAMESPACE_ID, "{namespace}" }
                input {
                    id: NAMESPACE_ID,
                    r#type: "text",
                    value: "{typed}",
                    spellcheck: "false",
                    autocomplete: "off",
                    "autocapitalize": "off",
                    "autocorrect": "off",
                    "aria-invalid": if ready { "false" } else { "true" },
                    onmounted: move |event| {
                        field.set(Some(event.data()));
                        super::protected::focus_on_mount(handles, &event);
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
                        input_view
                            .update(move |ui| {
                                ui.compare.typed = Some(text);
                                Vec::new()
                            })
                    },
                    onkeydown: move |event: KeyboardEvent| {
                        let input = KeyInput::from_dioxus(
                            &event.key(),
                            event.code(),
                            event.modifiers(),
                        );
                        // The window has its chords, Escape and Tab; the rest is typed.
                        if input.command || input.is(&KeyName::Escape) || input.is(&KeyName::Tab) {
                            return;
                        }
                        event.stop_propagation();
                        if input.is(&KeyName::Enter) {
                            event.prevent_default();
                            enter_view.update(crate::compare::read);
                        }
                    },
                }
                span { "{access}" }
                span { class: "own", {parts(&question.access)} }
            }
            div { class: "acts",
                button {
                    class: "btn primary",
                    r#type: "button",
                    disabled: !ready,
                    onclick: move |_| read_view.update(crate::compare::read),
                    "{read}"
                    span { class: "kbd", "{keycap}" }
                }
                button {
                    class: "btn",
                    r#type: "button",
                    onclick: move |_| cancel_view.update(crate::compare::cancel),
                    "{cancel}"
                }
            }
        }
    }
}

/// The name of the namespace is to correct: its field has the keyboard, there already or drawn
/// with the question.
pub(super) fn correct(handles: super::Handles) {
    if let Some(field) = handles.compare_field.peek().clone() {
        super::take_focus(handles, field);
    }
}

/// Where the connection to the other cluster stands: what the plugin asks for, or why it
/// failed, with the command that logs in again.
fn state(view: &View, banner: &Banner, failed: bool, over: bool) -> Element {
    let catalog = view.catalog();
    let command = banner.command.as_ref().map(|command| command.mono.as_str());
    let copied = command.and_then(|command| super::banner::copied_text(view, COMMAND_ID, command));
    let copy_text = command.unwrap_or_default().to_string();
    let go = failed.then(|| catalog.text(kd_catalog::keys::ACTION_RETRY));
    // Going back to another namespace would take away the answer under a failure.
    let back = (!failed || !over).then(|| catalog.text(kd_catalog::keys::ACTION_CANCEL));
    let copy = banner
        .command
        .is_some()
        .then(|| catalog.text(kd_catalog::keys::ACTION_COPY_COMMAND));
    let again_view = view.clone();
    let copy_view = view.clone();
    let back_view = view.clone();
    rsx! {
        section {
            class: "banner {banner.tone.class()} cmp-state",
            role: if failed { "alert" } else { "status" },
            {super::banner::body(banner, COMMAND_ID)}
            div { class: "banner-actions",
                if let Some(go) = go {
                    button {
                        class: "btn",
                        r#type: "button",
                        onclick: move |_| again_view.update(crate::compare::read),
                        "{go}"
                    }
                }
                if let Some(copy) = copy {
                    button {
                        class: "btn",
                        r#type: "button",
                        onclick: move |_| super::banner::copy_command(&copy_view, COMMAND_ID, &copy_text),
                        "{copy}"
                    }
                }
                if let Some(back) = back {
                    button {
                        class: "btn",
                        r#type: "button",
                        onclick: move |_| {
                            back_view
                                .update(move |ui| {
                                    if failed {
                                        crate::compare::cancel(ui)
                                    } else {
                                        crate::compare::stop()
                                    }
                                })
                        },
                        "{back}"
                    }
                }
                if let Some(copied) = copied {
                    span { class: "copied", role: "status", "{copied}" }
                }
            }
        }
    }
}

// ---------------------------------------------------------------- the answer

fn answer(view: &View, page: &Page, about: String, sides: &Sides<'_>) -> Element {
    let current = crate::compare::current_id(page, &view.ui.compare);
    let lines: Vec<Element> = page
        .lines
        .iter()
        .enumerate()
        .map(|(index, line)| draw_line(view, index, line, current.as_deref()))
        .collect();
    let limits = view.catalog().text(keys::LIMITS);
    let place_view = view.clone();
    let key = about.clone();
    // Two other sides are another list: it starts at the top of the page.
    let list = rsx! {
        div {
            key: "{key}",
            class: "cmp-list",
            role: "list",
            onmounted: move |_| place(&place_view, &about),
            {lines.into_iter()}
        }
    };
    rsx! {
        p { class: "cmp-lede", role: "status", "{page.lede}" }
        p { class: "cmp-sub", "{page.sub}" }
        {gaps(view, &page.gaps)}
        {side_row(view, sides, true)}
        {list}
        section { class: "cmp-not",
            h2 { "{limits}" }
            for (index , limit) in page.limits.iter().enumerate() {
                p { key: "{index}", "{limit}" }
            }
        }
    }
}

/// What was not read, each with the commands that say the same.
fn gaps(view: &View, gaps: &[GapText]) -> Element {
    let copy = view.catalog().text(kd_catalog::keys::ACTION_COPY);
    let rows: Vec<Element> = gaps
        .iter()
        .enumerate()
        .map(|(index, gap)| {
            let id = format!("cmp-command-{index}");
            let commands = gap.commands.join("\n");
            let copied = super::banner::copied_text(view, &id, &commands);
            let click_view = view.clone();
            let click_id = id.clone();
            let click_text = commands.clone();
            rsx! {
                div { key: "{index}", class: "cmp-gap",
                    div {
                        b { "{gap.what}" }
                        " {gap.why}"
                        if !commands.is_empty() {
                            " "
                            code { id: "{id}", class: "selectable", "{commands}" }
                        }
                    }
                    if let Some(copied) = copied {
                        span { class: "copied", role: "status", "{copied}" }
                    }
                    if !commands.is_empty() {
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
            div { class: "cmp-gaps", {rows.into_iter()} }
        }
    }
}

fn draw_line(view: &View, index: usize, line: &Line, current: Option<&str>) -> Element {
    match line {
        Line::Section(title, count) => {
            let count = view.catalog().count(*count as u64);
            rsx! {
                h2 { key: "section-{index}", class: "cmp-sec",
                    "{title}"
                    span { class: "c", "{count}" }
                }
            }
        }
        Line::Row(line) => row(view, line, current),
        Line::Lone(line) => lone(view, line, current),
        Line::Fold(line) => fold(view, line, current),
        Line::More(text) => rsx! {
            div { key: "more-{index}", class: "cmp-more", "{text}" }
        },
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
        effects.extend(crate::compare::enter(ui, &id, enter, &kinds));
        effects
    });
}

/// What the two sides have.
fn cells(cells: &[Cell; 2]) -> Element {
    let drawn = cells.iter().enumerate().map(|(index, cell)| {
        let class = match (cell.muted, cell.mono) {
            (true, _) => "cmp-v none",
            (false, true) => "cmp-v mono",
            (false, false) => "cmp-v",
        };
        let title = joined(&cell.parts);
        rsx! {
            span { key: "{index}", class: class, title: "{title}", {parts(&cell.parts)} }
        }
    });
    rsx! {
        {drawn}
    }
}

/// An object that is not the same: its first difference and how many others. A click unfolds
/// them all.
fn row(view: &View, row: &Row, current: Option<&str>) -> Element {
    let on = current == Some(row.id.as_str());
    let mut class = String::from("cmp-row cmp-grid");
    for (is, name) in [(row.inside.is_some(), " open"), (on, " on")] {
        if is {
            class.push_str(name);
        }
    }
    let mount_key = row.id.clone();
    let mut mounted_rows = view.handles.issue_rows;
    let click_view = view.clone();
    let id = row.id.clone();
    let what = joined(&row.what);
    let title = match &row.tag {
        Some(tag) => format!("{} {}, {tag}", row.name, row.kind),
        None => format!("{} {}", row.name, row.kind),
    };
    rsx! {
        div {
            key: "{row.id}",
            class: "{class}",
            role: "listitem",
            "aria-current": if on { "true" },
            "aria-expanded": if row.inside.is_some() { "true" } else { "false" },
            onmounted: move |event| {
                mounted_rows.write().insert(mount_key.clone(), event.data());
            },
            onclick: move |_| click(&click_view, &id, Enter::Toggle),
            span { class: "cmp-chev", {icons::chevron_right(13)} }
            span { class: "cmp-name", title: "{title}",
                b { "{row.name}" }
                " "
                span { class: "k", "{row.kind}" }
                if let Some(tag) = &row.tag {
                    " "
                    span { class: "cmp-tag", "{tag}" }
                }
            }
            span { class: "cmp-what", title: "{what}", {parts(&row.what)} }
            {cells(&row.cells)}
        }
        if let Some(inside) = &row.inside {
            {unfolded(view, inside, current)}
        }
    }
}

/// Every difference of an object, under the same two names.
fn unfolded(view: &View, inside: &Inside, current: Option<&str>) -> Element {
    let lines = inside.lines.iter().enumerate().map(|(index, line)| {
        let Detail { label, cells: own } = line;
        let title = joined(label);
        rsx! {
            div { key: "{index}", class: "cmp-line cmp-grid", role: "listitem",
                span {}
                span { class: "l", title: "{title}", {parts(label)} }
                {cells(own)}
            }
        }
    });
    let doors = inside.doors.iter().map(|own| door(view, own, current));
    rsx! {
        div { class: "cmp-open", role: "list",
            {lines}
            div { class: "cmp-acts cmp-grid",
                span {}
                span { class: "l", "{inside.counts}" }
                {doors}
            }
        }
    }
}

/// The way to the object of a side.
fn door(view: &View, door: &Door, current: Option<&str>) -> Element {
    match door {
        Door::Closed(text) => rsx! {
            span { key: "{text}", class: "cmp-v none", "{text}" }
        },
        Door::Open(id, text, key) => {
            let on = current == Some(id.as_str());
            let mount_key = id.clone();
            let mut mounted_rows = view.handles.issue_rows;
            let click_view = view.clone();
            let click_id = id.clone();
            let key = key.clone();
            rsx! {
                button {
                    key: "{id}",
                    class: if on { "btn small on" } else { "btn small" },
                    r#type: "button",
                    title: "{text}",
                    "aria-current": if on { "true" },
                    onmounted: move |event| {
                        mounted_rows.write().insert(mount_key.clone(), event.data());
                    },
                    onclick: move |_| click(&click_view, &click_id, Enter::Open(key.clone())),
                    "{text}"
                }
            }
        }
    }
}

/// An object of one side only. A click opens it when its cluster is the open one.
fn lone(view: &View, line: &Lone, current: Option<&str>) -> Element {
    let on = current == Some(line.id.as_str());
    let mut class = String::from("cmp-row cmp-grid");
    for (is, name) in [(line.enter == Enter::Nothing, " still"), (on, " on")] {
        if is {
            class.push_str(name);
        }
    }
    let mount_key = line.id.clone();
    let mut mounted_rows = view.handles.issue_rows;
    let click_view = view.clone();
    let id = line.id.clone();
    let enter = line.enter.clone();
    rsx! {
        div {
            key: "{line.id}",
            class: "{class}",
            role: "listitem",
            "aria-current": if on { "true" },
            onmounted: move |event| {
                mounted_rows.write().insert(mount_key.clone(), event.data());
            },
            onclick: move |_| click(&click_view, &id, enter.clone()),
            span {}
            span { class: "cmp-name", title: "{line.name} {line.kind}",
                b { "{line.name}" }
                " "
                span { class: "k", "{line.kind}" }
            }
            span {}
            {cells(&line.cells)}
        }
    }
}

/// A folded list: a click shows the names.
fn fold(view: &View, fold: &Fold, current: Option<&str>) -> Element {
    let on = current == Some(fold.id.as_str());
    let mut class = String::from("cmp-fold");
    for (is, name) in [(fold.open, " open"), (on, " on")] {
        if is {
            class.push_str(name);
        }
    }
    let mount_key = fold.id.clone();
    let mut mounted_rows = view.handles.issue_rows;
    let click_view = view.clone();
    let id = fold.id.clone();
    let rows = fold.rows.iter().enumerate().filter(|_| fold.open);
    let rows = rows.map(|(index, (name, rest))| {
        rsx! {
            div { key: "{fold.id}-{index}", class: "cmp-in", role: "listitem",
                b { "{name}" }
                span { "{rest}" }
            }
        }
    });
    rsx! {
        div {
            key: "{fold.id}",
            class: "{class}",
            role: "listitem",
            "aria-current": if on { "true" },
            "aria-expanded": if fold.open { "true" } else { "false" },
            onmounted: move |event| {
                mounted_rows.write().insert(mount_key.clone(), event.data());
            },
            onclick: move |_| click(&click_view, &id, Enter::Toggle),
            span { class: "cmp-chev", {icons::chevron_right(13)} }
            span { class: "t", title: "{fold.title}, {fold.about}",
                b { "{fold.title}" }
                " "
                span { class: "m", "{fold.about}" }
            }
        }
        {rows}
    }
}

// ---------------------------------------------------------------- from the Namespaces

/// "Comparer", in the filter row of the Namespaces.
pub fn namespaces_button(view: &View) -> Element {
    let label = view.catalog().text(keys::TITLE);
    let click_view = view.clone();
    rsx! {
        button {
            class: "btn small cmp-way",
            r#type: "button",
            onclick: move |_| click_view.update(crate::compare::open),
            {FrameIcon::Compare.draw(14)}
            "{label}"
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;

    use dioxus::dioxus_core::ScopeId;
    use kd_api::Command;
    use kd_api::compare::{CompareRequest, OtherCluster};
    use kd_catalog::Catalog;

    use super::*;
    use crate::fixture::compare::{
        OTHER, approval, asked, compare_fixture, compare_ui, other, place,
    };
    use crate::source::{Fixture, HostData, Source};
    use crate::state::Screen;
    use crate::ui::{App, AppContext, Handles, WashTracker};

    /// The window on the page, over fixed data that records what it sends.
    struct Window {
        dom: VirtualDom,
        app: AppContext,
        fixture: Arc<Fixture>,
        read: usize,
    }

    impl Window {
        fn open(ui: UiState) -> Window {
            let fixture = Arc::new(compare_fixture(None));
            let app = AppContext {
                source: Source::Fixture(Arc::clone(&fixture)),
                catalog: Catalog::french_utc(),
                preferences: None,
                initial: ui,
                downloads: None,
            };
            let mut dom = VirtualDom::new(App).with_root_context(app.clone());
            dom.rebuild_in_place();
            Window {
                dom,
                app,
                fixture,
                read: 0,
            }
        }

        /// Acts on the window as its handlers do, with the view of this moment. Returns what it
        /// asked for the page.
        fn act(&mut self, action: impl FnOnce(&View)) -> Vec<CompareRequest> {
            let state: Signal<UiState> = self.dom.in_scope(ScopeId::APP, consume_context);
            let data: Signal<HostData> = self.dom.in_scope(ScopeId::APP, consume_context);
            self.dom.in_scope(ScopeId::APP, || {
                let view = View {
                    frame: self.app.source.frame(),
                    ui: state.peek().clone(),
                    data: data.peek().clone(),
                    host_data: data,
                    app: self.app.clone(),
                    state,
                    handles: Handles::new(),
                    wash: Rc::new(RefCell::new(WashTracker::default())),
                };
                action(&view);
            });
            self.dom.mark_dirty(ScopeId::APP);
            let _ = self.dom.render_immediate_to_vec();
            self.asked()
        }

        /// A key of the window, as `.app` reads it.
        fn press(&mut self, key: KeyInput) -> Vec<CompareRequest> {
            self.act(|view| {
                let _ = crate::ui::key_down(view, &key);
            })
        }

        /// The host said `report`.
        fn told(&mut self, report: CompareReport) -> Vec<CompareRequest> {
            self.act(|view| {
                let mut data = view.host_data;
                data.with_mut(|data| data.compare = Some(Box::new(report)));
                view.update(|_| Vec::new());
            })
        }

        /// What was asked since the last time. An approval of the open cluster never is.
        fn asked(&mut self) -> Vec<CompareRequest> {
            let sent = self.fixture.sent_commands();
            let new = sent[self.read..]
                .iter()
                .filter_map(|(_, command)| match command {
                    Command::Compare { request } => Some(request.clone()),
                    Command::Connection { .. } => panic!("the open connection was answered"),
                    _ => None,
                });
            let new = new.collect();
            self.read = sent.len();
            new
        }

        fn html(&self) -> String {
            dioxus_ssr::render(&self.dom)
        }
    }

    fn enter() -> KeyInput {
        KeyInput {
            key: KeyName::Enter,
            ..KeyInput::char("")
        }
    }

    fn asks(right: ComparedPlace) -> CompareRequest {
        CompareRequest::Ask {
            left: "shop".to_string(),
            right,
        }
    }

    #[test]
    fn the_window_reads_another_cluster_only_on_enter_and_leaves_it() {
        let mut window = Window::open(compare_ui());
        let first = window.act(|view| view.update(|_| Vec::new()));
        assert_eq!(first, [asks(place(None, "shop-staging"))]);

        // The menu names the other cluster: the host only looks it up.
        assert_eq!(window.press(KeyInput::char("2")), []);
        assert!(window.html().contains("cmp-menu"));
        let picked = window.act(|view| {
            let open = view.frame.open_context().cloned();
            let pick = Pick::Context(OTHER.to_string());
            view.update(|ui| crate::compare::pick(ui, pick, open.as_ref()));
        });
        assert_eq!(picked, [asks(place(Some(OTHER), "shop"))]);
        assert_eq!(window.told(asked(Some(false))), []);

        let namespace = "shop".to_string();
        assert_eq!(window.press(enter()), [CompareRequest::Read { namespace }]);

        // Its plugin waits: Enter approves nothing, the button does.
        let waiting = other(OtherCluster::Approval(approval()));
        assert_eq!(window.told(waiting.clone()), []);
        assert!(window.html().contains("alertdialog"));
        let fingerprint = approval().fingerprint;
        let print = fingerprint.clone();
        let approved =
            window.act(|view| super::super::dialogs::answer_approval(view, &print, true));
        assert_eq!(approved, [CompareRequest::Approve { fingerprint }]);
        assert!(!window.html().contains("alertdialog"));

        // Leaving the page while it is read gives it up.
        let mut reading = other(OtherCluster::Reading);
        reading.reading = true;
        assert_eq!(window.told(reading), []);
        let left = window.act(|view| {
            view.update(|ui| crate::keys::go_to(ui, Screen::Overview));
        });
        assert_eq!(left, [CompareRequest::Leave]);
        let back = window.act(|view| view.update(crate::compare::open));
        assert_eq!(back, [asks(place(Some(OTHER), "shop"))]);
        assert!(window.html().contains("cmp-ask"), "it is asked again");
    }

    #[test]
    fn a_refused_plugin_is_refused_for_the_page_only() {
        let waiting = other(OtherCluster::Approval(approval()));
        let mut ui = compare_ui();
        ui.compare.right = Some(waiting.right.clone());
        let mut window = Window::open(ui);
        window.told(waiting);
        let fingerprint = approval().fingerprint;
        let print = fingerprint.clone();
        let refused =
            window.act(|view| super::super::dialogs::answer_approval(view, &print, false));
        assert_eq!(refused, [CompareRequest::Reject { fingerprint }]);
    }
}
