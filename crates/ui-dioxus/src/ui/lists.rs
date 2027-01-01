//! The bars of a list (Triage, frame A2): the saved-view tabs of the main bar (with
//! their counts) and the filter row under it (the tokens, the filter field with its
//! `/` keycap, the "Colonnes" button and its popover, the frozen-order pill and the sort
//! label). The namespace token is one element for every list ([`namespace_token`], with
//! its popover): the Issues screen draws it with its own search field in its filter row
//! ([`issues_bar`]). The rules are in [`crate::lists`] and [`crate::columns`].

use dioxus::prelude::*;
use kd_api::view::{ListView, NamespaceFilter, SortSpec, TableId, TableSnapshot, ViewCounts};
use kd_api::{Command, Kind};
use kd_catalog::Catalog;
use kd_catalog::keys;
use kd_catalog::lists::{keys as list_keys, view_key};

use super::{View, icons};
use crate::keys::{Effect, FocusTarget};
use crate::lists::{has_tabs, set_namespace, set_view, shown_views};
use crate::shortcuts::Stroke;
use crate::state::{Region, Screen, UiState};

/// [`crate::live::unread`] on `view`.
pub(super) fn unread<R: Clone>(view: &View, kind: Kind, table: &TableSnapshot<R>) -> bool {
    crate::live::unread(&view.frame, view.data.issues.as_deref(), kind, table)
}

/// The counts of a list with a page of its own, once some of it could be read.
fn read_counts<R: Clone>(view: &View, kind: Kind, table: &TableSnapshot<R>) -> Option<ViewCounts> {
    (!unread(view, kind, table)).then_some(table.view_counts)
}

/// The counts of the views of the list shown, and the view the core applied: from the
/// view of its table (the generic table only while it shows the kind of the screen).
fn counts(view: &View) -> Option<ViewCounts> {
    match view.ui.screen {
        Screen::Issues
        | Screen::Changes
        | Screen::Access
        | Screen::Sizing
        | Screen::Scans
        | Screen::Compliance
        | Screen::Talk
        | Screen::Upgrade
        | Screen::Compare
        | Screen::Clusters
        | Screen::Overview
        | Screen::PortForwards => None,
        Screen::Pods => read_counts(view, Kind::Pod, &view.frame.pods),
        Screen::ExternalSecrets => {
            read_counts(view, Kind::ExternalSecret, &view.frame.external_secrets)
        }
        Screen::Kind(id) => {
            let kind_view = &view.frame.kind_view;
            (kind_view.kind == Some(id) && !kind_view.unread())
                .then_some(kind_view.table.view_counts)
        }
    }
}

/// The saved-view tabs of the list shown, for its main bar: "All", then each view with
/// its count (`--text-3`, 12 px), when it is known; the active one on the white 5 % wash
/// with a `--line` ring. None on the dashboard, under a detail, or for a list with only
/// "All".
pub fn view_tabs(view: &View) -> Option<Element> {
    if view.ui.list_covered() {
        return None;
    }
    let views = shown_views(&view.ui, &view.frame.kind_view);
    if !has_tabs(&views) {
        return None;
    }
    let counts = counts(view);
    let catalog = view.catalog();
    let table = view.ui.active_table();
    let active = view.ui.table(table).view;
    let label = catalog.text(list_keys::VIEWS);
    let tabs: Vec<Element> = views
        .iter()
        .enumerate()
        .map(|(index, list_view)| {
            let list_view = *list_view;
            let name = catalog.text(view_key(list_view));
            let digit = (index < 4).then(|| (index + 1).to_string());
            let title = digit.map(|digit| {
                catalog.text_with(list_keys::VIEW_TITLE, &[("view", &name), ("key", &digit)])
            });
            let count = counts
                .filter(|_| list_view != ListView::All)
                .map(|counts| catalog.count(u64::from(counts.get(list_view))));
            let on = list_view == active;
            let class = if on { "vtab on" } else { "vtab" };
            let click_view = view.clone();
            rsx! {
                button {
                    key: "{list_view:?}",
                    class: class,
                    r#type: "button",
                    role: "tab",
                    title: title,
                    "aria-selected": if on { "true" } else { "false" },
                    onclick: move |_| click_view.update(move |ui| set_view(ui, table, list_view)),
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
            {tabs.into_iter()}
        }
    })
}

/// What the filter row of a list needs to know.
pub struct FilterRow {
    /// The table.
    pub table: TableId,
    /// The kind has namespaces (the namespace token).
    pub namespaced: bool,
    /// The view the core applied (its "Status" token when it is not "All").
    pub view: ListView,
    /// "Sorted by severity", or the sort of a column.
    pub sort_label: String,
    /// Its tooltip: the whole order ("Sorted by severity, namespace, name").
    pub sort_title: String,
    /// The sort is the default one (a click on the label does nothing then).
    pub sort: SortSpec,
    /// "n updates · R to reorder" while the order is frozen with updates pending.
    pub pending: Option<String>,
}

/// The id of the list of the popover of the namespace token; its rows are
/// `{NAMESPACE_MENU_ID}-{index}`.
const NAMESPACE_MENU_ID: &str = "ns-menu";

/// What the namespace token says of the namespaces picked: the one namespace, or "3
/// namespaces"; `None` for every namespace.
pub fn namespace_value(catalog: &Catalog, namespace: &NamespaceFilter) -> Option<String> {
    if let Some(one) = namespace.single() {
        return Some(crate::text::display_safe(one).into_owned());
    }
    (!namespace.is_all()).then(|| {
        let count = u64::try_from(namespace.len()).unwrap_or(u64::MAX);
        catalog.text_count(list_keys::TOKEN_NAMESPACES, count, &[])
    })
}

/// The namespace token ("Namespace tous ▾", the one namespace picked or "3
/// namespaces", × once a namespace is picked): the same element on every list, for the
/// namespaces of every list ([`crate::state::UiState::namespace`]). A click opens its
/// popover ([`namespace_menu`]), or closes it; × goes back to every namespace. Every
/// pick goes through [`crate::lists::set_namespace`].
pub fn namespace_token(view: &View) -> Element {
    let catalog = view.catalog();
    let namespace_word = catalog.text(list_keys::TOKEN_NAMESPACE);
    let keycap = view.cap(Stroke::CommandShift("N"));
    let choose = catalog.text_with(list_keys::TOKEN_CHOOSE_NAMESPACE, &[("keys", &keycap)]);
    let picked = &view.ui.namespace;
    let all = picked.is_all();
    let namespace_value =
        namespace_value(catalog, picked).unwrap_or_else(|| catalog.text(list_keys::TOKEN_ANY));
    let namespace_remove = catalog.text_with(
        list_keys::TOKEN_REMOVE,
        &[("filter", &format!("{namespace_word} {namespace_value}"))],
    );
    let open = view.ui.namespace_menu.is_some();
    let menu = open.then(|| namespace_menu(view, &namespace_word));
    let toggle_view = view.clone();
    let clear_namespace_view = view.clone();
    rsx! {
        div { class: if open { "ns-pick open" } else { "ns-pick" },
            span { class: if all { "tok ns" } else { "tok ns set" },
                button {
                    class: "tok-open",
                    r#type: "button",
                    title: "{choose}",
                    "aria-haspopup": "listbox",
                    "aria-expanded": if open { "true" } else { "false" },
                    onclick: move |_| {
                        toggle_view
                            .update(|ui| {
                                if ui.namespace_menu.is_some() {
                                    crate::lists::close_namespace_menu(ui)
                                } else {
                                    crate::lists::open_namespace_menu(ui)
                                }
                            })
                    },
                    span { class: "k", "{namespace_word}" }
                    span { class: "v", "{namespace_value}" }
                    // The × takes its place.
                    if all {
                        span { class: "x", {icons::chevron(12)} }
                    }
                }
                if !all {
                    button {
                        class: "x clear",
                        r#type: "button",
                        title: "{namespace_remove}",
                        "aria-label": "{namespace_remove}",
                        onclick: move |_| {
                            clear_namespace_view
                                .update(|ui| clear_filter(ui, ui.active_table(), Clear::Namespaces))
                        },
                        {icons::close(11)}
                    }
                }
            }
            {menu}
        }
    }
}

/// The open popover of the namespace token: a click catcher over the window (a click
/// outside closes it), the search field (it takes the focus), then "Tous les
/// namespaces" and one checkbox per namespace ([`crate::lists::namespace_menu_rows`]),
/// the keyboard row highlighted (the active descendant of the field). A click toggles a
/// row at once; the popover stays open.
fn namespace_menu(view: &View, label: &str) -> Element {
    let Some(menu) = view.ui.namespace_menu.as_ref() else {
        return rsx! {};
    };
    let catalog = view.catalog();
    let picked = &view.ui.namespace;
    let choices = crate::lists::namespace_choices(&view.frame, picked);
    let rows = crate::lists::namespace_menu_rows(menu, &choices);
    let cursor = menu.cursor.min(rows.len().saturating_sub(1));
    let query = menu.query.clone();
    let placeholder = catalog.text(list_keys::TOKEN_SEARCH_NAMESPACES);
    let all_label = catalog.text(kd_catalog::kinds::keys::ALL_NAMESPACES);
    let no_match =
        (rows.len() == 1 && !query.is_empty()).then(|| catalog.text(list_keys::TOKEN_NO_NAMESPACE));
    let active = format!("{NAMESPACE_MENU_ID}-{cursor}");
    // The keyed rows, each its own `li`.
    let items: Vec<Element> = rows
        .into_iter()
        .enumerate()
        .map(|(index, row)| namespace_row(view, index, index == cursor, row, &all_label))
        .collect();
    let outside_view = view.clone();
    let input_view = view.clone();
    let handles = view.handles;
    let mut list_handle = handles.namespace_list;
    rsx! {
        div {
            class: "menu-catcher",
            "aria-hidden": "true",
            onclick: move |_| outside_view.update(crate::lists::close_namespace_menu),
        }
        div {
            class: "ns-menu on-slab",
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
                    "aria-controls": NAMESPACE_MENU_ID,
                    "aria-expanded": "true",
                    "aria-activedescendant": "{active}",
                    onmounted: move |event| super::protected::focus_on_mount(handles, &event),
                    oninput: move |event| {
                        let text = event.value();
                        let choices = crate::lists::namespace_choices(
                            &input_view.frame,
                            &input_view.state.peek().namespace,
                        );
                        input_view
                            .update(move |ui| {
                                crate::lists::set_namespace_query(ui, text, &choices);
                                Vec::new()
                            })
                    },
                }
            }
            ul {
                id: NAMESPACE_MENU_ID,
                class: "chooser ns-list",
                role: "listbox",
                "aria-multiselectable": "true",
                "aria-label": "{label}",
                onmounted: move |event| list_handle.set(Some(event.data())),
                {items.into_iter()}
            }
            if let Some(no_match) = no_match {
                p { class: "ns-none", "{no_match}" }
            }
        }
    }
}

/// One row of the popover of the namespace token: its checkbox and its name ("Tous les
/// namespaces" for `None`); the pointer moves the keyboard row, a click toggles it.
fn namespace_row(
    view: &View,
    index: usize,
    keyboard: bool,
    row: Option<String>,
    all_label: &str,
) -> Element {
    let checked = match &row {
        None => view.ui.namespace.is_all(),
        Some(namespace) => view.ui.namespace.contains(namespace),
    };
    let key = row.clone().unwrap_or_else(|| ALL_ROW_KEY.to_string());
    let name = match &row {
        Some(namespace) => crate::text::display_safe(namespace).into_owned(),
        None => all_label.to_string(),
    };
    let class = if keyboard { "option sel" } else { "option" };
    let name_class = if row.is_some() { "name mono" } else { "name" };
    let hover_view = view.clone();
    let click_view = view.clone();
    let mut rows_handle = view.handles.namespace_rows;
    let mount_key = key.clone();
    rsx! {
        li {
            key: "{key}",
            id: "{NAMESPACE_MENU_ID}-{index}",
            class: class,
            role: "option",
            "aria-selected": if checked { "true" } else { "false" },
            onmounted: move |event| {
                rows_handle.write().insert(mount_key.clone(), event.data());
            },
            onmouseenter: move |_| {
                hover_view
                    .update(move |ui| {
                        if let Some(menu) = ui.namespace_menu.as_mut() {
                            menu.cursor = index;
                        }
                        Vec::new()
                    })
            },
            onclick: move |_| {
                let row = row.clone();
                click_view
                    .update(move |ui| {
                        if let Some(menu) = ui.namespace_menu.as_mut() {
                            menu.cursor = index;
                        }
                        crate::lists::toggle_namespace_row(ui, row.as_deref())
                    })
            },
            span { class: if checked { "box on" } else { "box" },
                if checked {
                    {icons::check(12)}
                }
            }
            span { class: name_class, "{name}" }
        }
    }
}

/// The key of the row "Tous les namespaces" of the popover (never a namespace name).
pub(crate) const ALL_ROW_KEY: &str = "*";

/// The filter row of the Issues screen: the namespace token, so that the namespace
/// that narrows it shows, and its search field ("Filter by name, namespace, cause…",
/// `/`; [`crate::issues::narrowed`]).
pub fn issues_bar(view: &View) -> Element {
    let placeholder = view
        .catalog()
        .text(kd_catalog::issues::keys::FILTER_PLACEHOLDER);
    let draft = view.ui.issues.search.clone();
    let table = view.ui.active_table();
    let mut bar = view.handles.filter_row;
    rsx! {
        div { class: "fbar", onmounted: move |event| bar.set(Some(event.data())),
            {namespace_token(view)}
            {search_field(view, table, draft, placeholder, set_issues_search)}
        }
    }
}

/// The search of the Issues screen typed: it narrows the list after the change
/// ([`crate::ui::narrow_issues`]); nothing is sent.
fn set_issues_search(ui: &mut UiState, _table: TableId, text: String) -> Vec<Effect> {
    ui.issues.search = text;
    Vec::new()
}

/// The filter of a list typed: the core filters its rows ([`kd_api::search`]).
fn set_table_filter(ui: &mut UiState, table: TableId, text: String) -> Vec<Effect> {
    ui.table_mut(table).filter_draft = text.clone();
    ui.keep_limits();
    vec![Effect::Send {
        table,
        command: crate::lists::filter_command(table, text, ui.language),
    }]
}

/// The search field of a filter row, with its `/` keycap: `draft` in it, `typed` called
/// with each new text. Its focus is the `filter_focused` of `table`.
fn search_field(
    view: &View,
    table: TableId,
    draft: String,
    placeholder: String,
    typed: fn(&mut UiState, TableId, String) -> Vec<Effect>,
) -> Element {
    let focused = view.ui.focus == Region::Table && view.ui.table(table).filter_focused;
    let filter_class = if focused { "finput focus" } else { "finput" };
    let mut filter_handle = view.handles.filter;
    let input_view = view.clone();
    let focus_view = view.clone();
    let blur_view = view.clone();
    rsx! {
        label { class: filter_class,
            {icons::search(14)}
            // The field is as wide as its placeholder (the sizer under it), so the `/`
            // keycap follows the text; it gives up width with an ellipsis.
            span { class: "fsize",
                span { class: "sizer", "aria-hidden": "true", "{placeholder}" }
                input {
                    r#type: "text",
                    value: "{draft}",
                    placeholder: "{placeholder}",
                    "aria-label": "{placeholder}",
                    spellcheck: "false",
                    autocomplete: "off",
                    onmounted: move |event| filter_handle.set(Some(event.data())),
                    oninput: move |event| {
                        let text = event.value();
                        input_view.update(move |ui| typed(ui, table, text))
                    },
                    onfocus: move |_| {
                        focus_view
                            .update(|ui| {
                                ui.focus = Region::Table;
                                ui.table_mut(table).filter_focused = true;
                                // An open row menu takes every key: typing in the
                                // field closes it, as a click anywhere else does.
                                ui.row_menu = None;
                                Vec::new()
                            })
                    },
                    onblur: move |_| {
                        blur_view
                            .update(|ui| {
                                ui.table_mut(table).filter_focused = false;
                                Vec::new()
                            })
                    },
                }
            }
            span { class: "kbd", "/" }
        }
    }
}

/// The filter row (mockup `.fbar`, 44 px): the namespace token ([`namespace_token`]),
/// the "Status" token of a saved view (× goes back to "All"), the filter field ("Filter:
/// name, status, app=web…" and its `/` keycap; the rules of the search are in
/// [`kd_api::search`]), the "Columns" button ([`columns_button`]), then on the right the
/// frozen-order pill and the sort label (a click goes back to the default sort). Nothing
/// filters the list without a token or the field showing it.
pub fn filter_row(view: &View, row: FilterRow) -> Element {
    let catalog = view.catalog();
    let table = row.table;
    let placeholder = catalog.text(keys::TABLE_FILTER_PLACEHOLDER);
    let draft = view.ui.table(table).filter_draft.clone();
    let remove = |filter: &str| catalog.text_with(list_keys::TOKEN_REMOVE, &[("filter", filter)]);
    let status_word = catalog.text(list_keys::TOKEN_STATUS);
    let status = (row.view != ListView::All).then(|| {
        let name = catalog.text(view_key(row.view));
        let title = remove(&format!("{status_word} {name}"));
        (name, title)
    });
    let sort_view = view.clone();
    let reorder_view = view.clone();
    let clear_view_view = view.clone();
    let sort = row.sort;
    let namespace = row.namespaced.then(|| namespace_token(view));
    rsx! {
        div { class: "fbar",
            {namespace}
            if let Some((name, title)) = status {
                span { class: "tok status",
                    span { class: "k", "{status_word}" }
                    span { class: "v", "{name}" }
                    button {
                        class: "x clear",
                        r#type: "button",
                        title: "{title}",
                        "aria-label": "{title}",
                        onclick: move |_| {
                            clear_view_view.update(move |ui| clear_filter(ui, table, Clear::View))
                        },
                        {icons::close(11)}
                    }
                }
            }
            {search_field(view, table, draft, placeholder, set_table_filter)}
            {columns_button(view)}
            div { class: "fbar-right",
                if view.ui.screen == Screen::Kind(crate::overview::kinds::nodes()) {
                    {super::upgrade::nodes_button(view)}
                }
                if view.ui.screen == Screen::Kind(crate::overview::kinds::namespaces()) {
                    {super::compare::namespaces_button(view)}
                }
                if view.ui.screen == Screen::Kind(crate::volume_usage::claims()) {
                    {super::volume_usage::list_word(view)}
                }
                if let Some(pending) = row.pending {
                    span {
                        class: "frozen",
                        role: "status",
                        title: "{pending}",
                        onclick: move |_| {
                            reorder_view
                                .update(|_| {
                                    vec![Effect::Send {
                                        table,
                                        command: Command::Reorder { table },
                                    }]
                                })
                        },
                        i {}
                        span { class: "t", "{pending}" }
                    }
                }
                button {
                    class: "sortlbl",
                    r#type: "button",
                    title: "{row.sort_title}",
                    onclick: move |_| {
                        sort_view
                            .update(move |_| {
                                if sort == SortSpec::default() {
                                    return Vec::new();
                                }
                                vec![Effect::Send {
                                    table,
                                    command: Command::SetSort {
                                        table,
                                        sort: SortSpec::default(),
                                    },
                                }]
                            })
                    },
                    "{row.sort_label}"
                }
            }
        }
    }
}

/// The id of the list of the column chooser; its rows are `{COLUMNS_MENU_ID}-{index}`.
const COLUMNS_MENU_ID: &str = "cols-menu";

/// "Colonnes c": the button of the column chooser of the list shown
/// ([`crate::columns`]), a quiet ringed button like the tokens. A click opens its
/// popover ([`columns_menu`]), or closes it.
fn columns_button(view: &View) -> Element {
    let catalog = view.catalog();
    let label = catalog.text(list_keys::COLUMNS);
    let title = catalog.text(list_keys::COLUMNS_TITLE);
    let open = view.ui.columns.menu.is_some();
    let menu = open.then(|| columns_menu(view, &label));
    let toggle_view = view.clone();
    rsx! {
        div { class: if open { "cols-pick open" } else { "cols-pick" },
            button {
                class: "cols-toggle",
                r#type: "button",
                title: "{title}",
                "aria-haspopup": "listbox",
                "aria-expanded": if open { "true" } else { "false" },
                onclick: move |_| {
                    toggle_view
                        .update(|ui| {
                            if ui.columns.menu.is_some() {
                                crate::columns::close_menu(ui)
                            } else {
                                crate::columns::open_menu(ui)
                            }
                        })
                },
                "{label}"
                span { class: "kbd", "c" }
            }
            {menu}
        }
    }
}

/// The open column chooser: a click catcher over the window (a click outside closes
/// it), then "Colonnes par défaut" and one checkbox per column, the name first (always
/// checked, it cannot be hidden), the keyboard row highlighted. A click toggles a row at
/// once; the popover stays open.
fn columns_menu(view: &View, label: &str) -> Element {
    let Some(cursor) = view.ui.columns.menu else {
        return rsx! {};
    };
    let catalog = view.catalog();
    let screen = view.ui.screen;
    let volumes = view.data.volumes.as_ref();
    let shown = crate::columns::shown_list(&view.ui, &view.frame, volumes);
    let rows = crate::columns::menu_rows(shown);
    let cursor = cursor.min(rows.len().saturating_sub(1));
    let active = format!("{COLUMNS_MENU_ID}-{cursor}");
    let items: Vec<Element> = rows
        .into_iter()
        .enumerate()
        .map(|(index, row)| {
            let (key, name, checked, fixed) = match &row {
                crate::columns::MenuRow::Default => (
                    "*".to_string(),
                    catalog.text(list_keys::COLUMNS_DEFAULT),
                    view.ui.columns.is_default(screen),
                    false,
                ),
                crate::columns::MenuRow::Name => (
                    "name".to_string(),
                    crate::columns::name_label(catalog, screen, &view.frame.kind_view),
                    true,
                    true,
                ),
                crate::columns::MenuRow::Column(column) => (
                    format!("{:?}", column.id),
                    crate::columns::label(catalog, &column.id),
                    view.ui.columns.shown(screen, column),
                    false,
                ),
            };
            columns_row(
                view,
                index,
                index == cursor,
                row,
                ColumnsRowText {
                    key,
                    name,
                    checked,
                    fixed,
                },
            )
        })
        .collect();
    let outside_view = view.clone();
    rsx! {
        div {
            class: "menu-catcher",
            "aria-hidden": "true",
            onclick: move |_| outside_view.update(crate::columns::close_menu),
        }
        div {
            class: "ns-menu cols-menu on-slab",
            // A press in the popover must not start a window drag.
            onmousedown: move |event| event.stop_propagation(),
            ul {
                id: COLUMNS_MENU_ID,
                class: "chooser ns-list",
                role: "listbox",
                "aria-multiselectable": "true",
                "aria-label": "{label}",
                "aria-activedescendant": "{active}",
                {items.into_iter()}
            }
        }
    }
}

/// What a row of the column chooser shows.
struct ColumnsRowText {
    /// Its key in the keyed list.
    key: String,
    /// Its label.
    name: String,
    /// Its checkbox is on.
    checked: bool,
    /// The name: always checked, a click does nothing.
    fixed: bool,
}

/// One row of the column chooser: its checkbox and its label; the pointer moves the
/// keyboard row, a click toggles it.
fn columns_row(
    view: &View,
    index: usize,
    keyboard: bool,
    row: crate::columns::MenuRow,
    text: ColumnsRowText,
) -> Element {
    let ColumnsRowText {
        key,
        name,
        checked,
        fixed,
    } = text;
    let class = match (keyboard, fixed) {
        (true, true) => "option sel fixed",
        (true, false) => "option sel",
        (false, true) => "option fixed",
        (false, false) => "option",
    };
    let title = fixed.then(|| view.catalog().text(list_keys::COLUMNS_ALWAYS));
    let hover_view = view.clone();
    let click_view = view.clone();
    rsx! {
        li {
            key: "{key}",
            id: "{COLUMNS_MENU_ID}-{index}",
            class: class,
            role: "option",
            title: title,
            "aria-selected": if checked { "true" } else { "false" },
            "aria-disabled": if fixed { "true" } else { "false" },
            onmouseenter: move |_| {
                hover_view
                    .update(move |ui| {
                        if ui.columns.menu.is_some() {
                            ui.columns.menu = Some(index);
                        }
                        Vec::new()
                    })
            },
            onclick: move |_| {
                let row = row.clone();
                click_view
                    .update(move |ui| {
                        if ui.columns.menu.is_some() {
                            ui.columns.menu = Some(index);
                        }
                        crate::columns::pick_row(ui, &row)
                    })
            },
            span { class: if checked { "box on" } else { "box" },
                if checked {
                    {icons::check(12)}
                }
            }
            span { class: "name", "{name}" }
        }
    }
}

/// What an empty list says in the place of its rows (DESIGN.md, "Empty list"): a title,
/// one sentence when it adds something, and the button that takes away what hides the
/// rows.
pub struct EmptyList {
    /// "No results for “api”", "Nothing in “Failing”", "No Pods in the watched namespaces".
    pub title: String,
    /// One sentence under it.
    pub note: Option<String>,
    /// What "Clear the filter" takes away; without it there is no button.
    pub clear: Option<Clear>,
}

/// What "Clear the filter" of an empty list takes away: the one the title names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clear {
    /// The text of the filter field.
    Text,
    /// The saved view: back to "All".
    View,
    /// The namespaces picked: back to every namespace.
    Namespaces,
}

impl EmptyList {
    /// A list that holds no object at all: nothing hides one.
    pub fn nothing(nothing: String) -> Self {
        Self {
            title: nothing,
            note: None,
            clear: None,
        }
    }

    /// Why a list that may hold rows shows none: its filter text, else its saved view, else
    /// its namespaces, else it holds nothing (`nothing`).
    pub fn of(
        view: &View,
        filter: &str,
        list_view: ListView,
        namespace: &NamespaceFilter,
        nothing: String,
    ) -> Self {
        let catalog = view.catalog();
        let (title, note, clear) = if !filter.is_empty() {
            let note = catalog.text(keys::EMPTY_FILTER_WHERE);
            let title = catalog.filter_no_result(filter);
            (title, Some(note), Some(Clear::Text))
        } else if let Some(title) = empty_view_text(view, list_view) {
            (title, None, Some(Clear::View))
        } else if let Some(title) = empty_namespace_text(catalog, namespace) {
            (title, None, Some(Clear::Namespaces))
        } else {
            return Self::nothing(nothing);
        };
        Self { title, note, clear }
    }
}

/// How many rows a list draws while its first rows are read.
const GHOST_ROWS: usize = 8;

/// The rows to come of a list still read, without a word: the line over the table says
/// what is read and how far. They breathe (DESIGN.md, "Empty list").
pub fn ghost_rows() -> Element {
    rsx! {
        div { class: "ghosts", "aria-hidden": "true",
            for index in 0..GHOST_ROWS {
                div { key: "{index}", class: "ghost",
                    i {}
                    b {}
                    b {}
                    b {}
                }
            }
        }
    }
}

/// "Clear the filter" pressed on the empty list of `table`, or the × of a token: `clear` goes
/// away, the rest stays. The rows get the focus: the button pressed goes away too.
fn clear_filter(ui: &mut UiState, table: TableId, clear: Clear) -> Vec<Effect> {
    let mut effects = match clear {
        Clear::Text => set_table_filter(ui, table, String::new()),
        Clear::View => set_view(ui, table, ListView::All),
        Clear::Namespaces => set_namespace(ui, NamespaceFilter::all()),
    };
    effects.push(Effect::Focus(FocusTarget::Table));
    effects
}

/// Draws an empty list, as the one row and cell of its grid: a screen reader is given
/// nothing else of a grid. The button does what the × of the token, or Escape in the field,
/// does.
pub fn empty_list(view: &View, table: TableId, empty: EmptyList) -> Element {
    let EmptyList { title, note, clear } = empty;
    let button = clear.map(|clear| {
        let label = view.catalog().text(keys::EMPTY_FILTER_CLEAR);
        let click_view = view.clone();
        rsx! {
            button {
                class: "btn",
                r#type: "button",
                onclick: move |_| click_view.update(move |ui| clear_filter(ui, table, clear)),
                "{label}"
            }
        }
    });
    rsx! {
        div { role: "row",
            div { role: "gridcell",
                div { class: "empty", role: "status",
                    p { class: "empty-title", "{title}" }
                    if let Some(note) = note {
                        p { class: "empty-note", "{note}" }
                    }
                    {button}
                }
            }
        }
    }
}

/// The empty state of a list whose saved view holds no row: "Nothing in “Failing”".
pub fn empty_view_text(view: &View, list_view: ListView) -> Option<String> {
    (list_view != ListView::All).then(|| {
        let catalog = view.catalog();
        catalog.text_with(
            list_keys::VIEW_EMPTY,
            &[("view", &catalog.text(view_key(list_view)))],
        )
    })
}

/// The empty state of a list limited to namespaces that hold none of its rows: "Rien
/// dans le namespace web", or "Rien dans les namespaces choisis"; `None` on every
/// namespace.
pub fn empty_namespace_text(catalog: &Catalog, namespace: &NamespaceFilter) -> Option<String> {
    if let Some(one) = namespace.single() {
        let one = crate::text::display_safe(one);
        return Some(catalog.text_with(keys::TABLE_EMPTY_NAMESPACE, &[("namespace", &one)]));
    }
    (!namespace.is_all()).then(|| catalog.text(keys::TABLE_EMPTY_NAMESPACES))
}

/// Whether a kind has namespaces (a Pod and an ExternalSecret do; a generic kind
/// says so in the kind list).
pub fn namespaced(view: &View, kind: Kind) -> bool {
    match kind {
        Kind::Resource(id) => view.frame.kinds.get(id).is_some_and(|kind| kind.namespaced),
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;

    use dioxus::dioxus_core::ScopeId;
    use kd_api::chain::ChainDocument;
    use kd_api::resources::{KindCategory, KindList, KindView, ResourceId, ResourceKind};
    use kd_api::rows::PodRow;
    use kd_api::view::{TableSnapshot, ViewMarks};
    use kd_api::{DetailView, ObjectKey};
    use kd_catalog::Catalog;

    use super::*;
    use crate::fixture;
    use crate::source::Source;
    use crate::state::UiState;
    use crate::ui::{AppContext, Handles, WashTracker};

    /// What the test changes between two renders: the published views, the chain and
    /// the detail the host sent.
    #[derive(Clone)]
    struct Shown {
        pods: Rc<RefCell<TableSnapshot<PodRow>>>,
        kinds: Rc<RefCell<KindList>>,
        kind_view: Rc<RefCell<KindView>>,
        chain: Rc<RefCell<Option<ChainDocument>>>,
        detail: Rc<RefCell<Option<DetailView>>>,
    }

    /// A change of the UI state.
    type StateChange = Box<dyn Fn(&mut UiState)>;

    /// What the test changes in the UI state between two renders.
    #[derive(Clone)]
    struct Change(Rc<RefCell<Option<StateChange>>>);

    /// Draws a list as the window does: its view tabs, its page (filter row and
    /// table) and its drawer, on what [`Shown`] holds, after the change in [`Change`].
    #[component]
    fn Harness() -> Element {
        let app = use_context::<AppContext>();
        let shown = use_context::<Shown>();
        let change = use_context::<Change>();
        let mut state = use_signal(|| app.initial.clone());
        if let Some(change) = change.0.borrow_mut().take() {
            state.with_mut(|ui| change(ui));
        }
        let handles = use_hook(Handles::new);
        let wash = use_hook(|| Rc::new(RefCell::new(WashTracker::default())));
        let mut data = app.source.initial_data();
        data.chain = shown.chain.borrow().clone().map(Box::new);
        data.detail = shown.detail.borrow().clone().map(Box::new);
        let host_data = use_signal(|| data.clone());
        let mut frame = app.source.frame();
        frame.pods = Arc::new(shown.pods.borrow().clone());
        frame.kinds = Arc::new(shown.kinds.borrow().clone());
        frame.kind_view = Arc::new(shown.kind_view.borrow().clone());
        let view = View {
            frame,
            ui: state(),
            data,
            host_data,
            app,
            state,
            handles,
            wash,
        };
        // As the window does: a detail in the place of the list.
        let page = match view.ui.screen {
            _ if view.ui.list_covered() => crate::ui::detail::render(&view),
            Screen::Kind(kind) => crate::ui::kinds::table::list_page(&view, kind),
            _ => crate::ui::tables::pods_screen(&view),
        };
        rsx! {
            div {
                {view_tabs(&view)}
                {page}
            }
        }
    }

    fn deployments() -> ResourceKind {
        let id = ResourceId::of("apps", "deployments");
        ResourceKind {
            id,
            kind: Kind::Resource(id),
            name: "Deployment".to_string(),
            group: "apps".to_string(),
            version: "v1".to_string(),
            plural: "deployments".to_string(),
            namespaced: true,
            can_list: true,
            can_watch: true,
            category: KindCategory::Workloads,
            dedicated_page: false,
        }
    }

    /// A harness on the Pods of screen 2 (nothing selected), in `ui`.
    fn harness(ui: UiState) -> (VirtualDom, Shown, Change) {
        let mut pods = fixture::screen_two_pods();
        pods.selected = None;
        let context = AppContext {
            source: Source::fixture(fixture::screen_two()),
            catalog: Catalog::french_utc(),
            preferences: None,
            initial: ui,
            downloads: None,
        };
        let shown = Shown {
            pods: Rc::new(RefCell::new(pods)),
            kinds: Rc::new(RefCell::new(KindList::default())),
            kind_view: Rc::new(RefCell::new(KindView::closed())),
            chain: Rc::new(RefCell::new(None)),
            detail: Rc::new(RefCell::new(None)),
        };
        let change = Change(Rc::new(RefCell::new(None)));
        let mut dom = VirtualDom::new(Harness)
            .with_root_context(context)
            .with_root_context(shown.clone())
            .with_root_context(change.clone());
        let _ = dom.rebuild_to_vec();
        (dom, shown, change)
    }

    /// Renders the harness again in place (a diff, as in the webview).
    fn rerender(dom: &mut VirtualDom) -> String {
        dom.mark_dirty(ScopeId::APP);
        let _ = dom.render_immediate_to_vec();
        dioxus_ssr::render(dom)
    }

    fn set(change: &Change, apply: impl Fn(&mut UiState) + 'static) {
        *change.0.borrow_mut() = Some(Box::new(apply));
    }

    /// The tabs follow the counts the core publishes, and the active one the view
    /// picked, diffed in place; the tabs of a generic table appear with the views its
    /// kind announces (none before: a list with only "All" has no tabs).
    #[test]
    fn the_view_tabs_follow_their_counts_and_appear_in_place() {
        let (mut dom, shown, change) = harness(UiState::default());
        let first = rerender(&mut dom);
        assert!(first.contains("<span class=\"n\">En échec</span><span class=\"c\">0</span>"));
        let mut counts = ViewCounts::default();
        for marks in [
            ViewMarks::of(&[ListView::Failing, ListView::Restarting]),
            ViewMarks::of(&[ListView::Failing]),
            ViewMarks::of(&[ListView::Pending]),
        ] {
            counts.add(marks);
        }
        shown.pods.borrow_mut().view_counts = counts;
        set(&change, |ui| ui.pods.view = ListView::Failing);
        let counted = rerender(&mut dom);
        assert!(counted.contains("<span class=\"n\">En échec</span><span class=\"c\">2</span>"));
        assert!(counted.contains("<span class=\"n\">En attente</span><span class=\"c\">1</span>"));
        assert!(counted.contains("<span class=\"n\">Redémarrés</span><span class=\"c\">1</span>"));
        let active = counted.find("class=\"vtab on\"").expect("an active tab");
        assert!(counted[active..active + 300].contains(">En échec<"));

        // A generic kind: no tab while its kind announces no view, then its views.
        let kind = deployments();
        let id = kind.id;
        *shown.kinds.borrow_mut() = KindList {
            kinds: vec![kind],
            ..KindList::default()
        };
        {
            let mut kind_view = shown.kind_view.borrow_mut();
            kind_view.kind = Some(id);
        }
        set(&change, move |ui| ui.show_screen(Screen::Kind(id)));
        let none = rerender(&mut dom);
        assert!(!none.contains("class=\"vtabs\""), "only All: no tabs");
        {
            let mut kind_view = shown.kind_view.borrow_mut();
            kind_view.views = vec![ListView::Unavailable, ListView::Progressing];
            kind_view
                .table
                .view_counts
                .add(ViewMarks::of(&[ListView::Unavailable]));
        }
        let appeared = rerender(&mut dom);
        assert!(appeared.contains("class=\"vtabs\""));
        assert!(
            appeared.contains("<span class=\"n\">Indisponibles</span><span class=\"c\">1</span>")
        );
        assert!(appeared.contains("<span class=\"n\">En cours</span><span class=\"c\">0</span>"));
        // And it goes away again, in place.
        shown.kind_view.borrow_mut().views.clear();
        assert!(!rerender(&mut dom).contains("class=\"vtabs\""));
    }

    /// The token row: the namespace token is always there; a namespace picked adds its
    /// ×, a saved view adds its "Statut" token, and both go away, diffed in place. The
    /// namespaces are those of every list: a generic kind shows the same token, with the
    /// same choices in its popover.
    #[test]
    fn the_token_row_adds_and_removes_tokens_in_place() {
        let (mut dom, shown, change) = harness(UiState::default());
        let plain = rerender(&mut dom);
        assert_eq!(
            plain.matches("class=\"tok ").count(),
            1,
            "the namespace token"
        );
        assert!(!plain.contains("class=\"x clear\""));
        shown.pods.borrow_mut().view = ListView::Failing;
        set(&change, |ui| {
            ui.namespace = NamespaceFilter::one("checkout")
        });
        let filtered = rerender(&mut dom);
        assert!(filtered.contains("class=\"tok ns set\""));
        assert!(filtered.contains("<span class=\"v\">checkout</span>"));
        assert!(
            filtered.contains("<span class=\"k\">Statut</span><span class=\"v\">En échec</span>")
        );
        assert_eq!(filtered.matches("class=\"x clear\"").count(), 2);
        shown.pods.borrow_mut().view = ListView::All;
        let one = rerender(&mut dom);
        assert!(!one.contains("class=\"tok status\""));
        assert_eq!(one.matches("class=\"x clear\"").count(), 1);

        // A generic kind: the same namespace, and its popover offers the namespaces of
        // the rows of every list while the host does not list the namespaces.
        let kind = deployments();
        let id = kind.id;
        *shown.kinds.borrow_mut() = KindList {
            kinds: vec![kind],
            ..KindList::default()
        };
        {
            let mut kind_view = shown.kind_view.borrow_mut();
            kind_view.kind = Some(id);
            kind_view.namespace = NamespaceFilter::one("checkout");
            kind_view.namespaces = vec!["zeta".to_string()];
        }
        set(&change, move |ui| {
            ui.show_screen(Screen::Kind(id));
            crate::lists::open_namespace_menu(ui);
        });
        let generic = rerender(&mut dom);
        assert!(generic.contains("class=\"tok ns set\""));
        assert!(generic.contains("<span class=\"v\">checkout</span>"));
        assert!(generic.contains(">zeta<"), "the choices of every list");
        assert!(generic.contains(">checkout<"));

        // The host lists the namespaces of the cluster: they are the choices (and the
        // one picked); a second one picked, in place, the rows do not move.
        shown.kinds.borrow_mut().namespaces =
            Some(vec!["alpha".to_string(), "checkout".to_string()]);
        set(&change, |ui| {
            ui.namespace = NamespaceFilter::from_names(["alpha", "checkout"]);
        });
        let listed = rerender(&mut dom);
        assert!(listed.contains(">alpha<") && !listed.contains(">zeta<"));
        assert!(listed.contains("<span class=\"v\">2 namespaces</span>"));
        assert_eq!(listed.matches("class=\"box on\"").count(), 2);
        let checkout = listed.find(">checkout<").expect("checkout");
        let alpha = listed.find(">alpha<").expect("alpha");
        assert!(
            checkout < alpha,
            "the namespace chosen at the opening first"
        );

        set(&change, |ui| {
            ui.namespace = NamespaceFilter::all();
            ui.namespace_menu = None;
        });
        let back = rerender(&mut dom);
        assert!(!back.contains("class=\"x clear\""));
        assert!(back.contains("class=\"tok ns\""));
        assert!(!back.contains("class=\"ns-menu on-slab\""));
    }

    /// The list of an object that a link opened may take seconds, or never hold it: what the user
    /// types or picks over it meanwhile is not cleared for its row.
    #[test]
    fn what_the_user_limits_while_a_row_is_awaited_stays() {
        let gone = ObjectKey::namespaced(Kind::Pod, "payments", "gone-0");
        let mut pods = fixture::screen_two_pods();
        pods.rows = Default::default();
        pods.unfiltered_count = 62;
        pods.filter = "api".to_string();
        let shown = crate::source::Fixture {
            pods: Arc::new(pods),
            ..fixture::screen_two()
        };
        let frame = Source::fixture(shown).frame();
        let limits: [fn(&mut UiState) -> Vec<Effect>; 3] = [
            |ui| set_table_filter(ui, TableId::Pods, "api".to_string()),
            |ui| set_view(ui, TableId::Pods, ListView::Pending),
            |ui| crate::lists::toggle_namespace_row(ui, Some("web")),
        ];
        for (index, limit) in limits.into_iter().enumerate() {
            let mut ui = UiState::default();
            let (list, tab) = (Some(Screen::Pods), kd_api::detail::DetailTab::Overview);
            let _ = crate::drawer::open_object(&mut ui, list, gone.clone(), tab);
            let _ = crate::keys::close_detail(&mut ui);
            assert!(!limit(&mut ui).is_empty());
            let effects = crate::palette::resolve_in_frame(&mut ui, &frame);
            assert_eq!(effects, [], "limit {index}");
        }
    }

    /// The button of an empty list takes away what its title names, and nothing else.
    #[test]
    fn clear_the_filter_takes_away_the_one_that_hides_the_rows() {
        let filtered = || {
            let mut ui = UiState::default();
            ui.pods.filter_draft = "api".to_string();
            ui.pods.view = ListView::Pending;
            ui.namespace = NamespaceFilter::from_names(["web"]);
            ui
        };
        let left = |clear: Clear| {
            let mut ui = filtered();
            let effects = clear_filter(&mut ui, TableId::Pods, clear);
            // The button that was pressed goes away with what it clears.
            assert_eq!(effects.last(), Some(&Effect::Focus(FocusTarget::Table)));
            let table = &ui.pods;
            let (text, view) = (table.filter_draft.is_empty(), table.view);
            (text, view == ListView::All, ui.namespace.is_all())
        };
        assert_eq!(left(Clear::Text), (true, false, false));
        assert_eq!(left(Clear::View), (false, true, false));
        assert_eq!(left(Clear::Namespaces), (false, false, true));
    }

    /// The drawer follows the selection from one object to another and swaps its
    /// Overview for its Why tab and back, diffed in place (its containers, its banner and
    /// its chain are keyed lists).
    #[test]
    fn the_drawer_follows_the_selection_and_switches_tabs_in_place() {
        let pod = ObjectKey::namespaced(Kind::Pod, "checkout", fixture::SELECTED_POD);
        let mut ui = UiState::default();
        let _ = crate::keys::open_drawer(
            &mut ui,
            kd_api::view::TableId::Pods,
            pod.clone(),
            kd_api::detail::DetailTab::Overview,
        );
        let (mut dom, shown, change) = harness(ui);
        let content = rerender(&mut dom);
        assert!(content.contains("class=\"drawer on-slab\""), "{content}");
        assert!(
            !content.contains("class=\"row"),
            "the detail is in the place of the list: {content}"
        );
        assert!(content.contains(&format!("title=\"{}\"", pod.name)));
        assert!(!content.contains("pbanner"), "no chain known: no banner");

        // Its detail, then its chain (the user pressed `w` once): the banner reads it.
        let mut detail = fixture::pod_detail();
        detail.key = pod.clone();
        *shown.detail.borrow_mut() = Some(detail);
        let mut chain = fixture::s1_pod_chain();
        chain.start = pod.clone();
        *shown.chain.borrow_mut() = Some(chain);
        let start = pod.clone();
        set(&change, move |ui| {
            ui.chain.start = Some(start.clone());
            ui.chain.request_sent = true;
        });
        let banner = rerender(&mut dom);
        assert!(banner.contains("class=\"pbanner dbanner\""), "{banner}");

        // `w`: the Why tab (the Pod fails, as the window notes from its detail), then
        // back.
        set(&change, |ui| {
            if let Some(detail) = ui.detail.as_mut() {
                detail.failing = true;
            }
            let _ = crate::keys::browse_tab(
                ui,
                kd_api::view::TableId::Pods,
                kd_api::detail::DetailTab::Why,
            );
        });
        let why = rerender(&mut dom);
        assert!(why.contains("class=\"chain inline\""), "{why}");
        set(&change, |ui| {
            let _ = crate::keys::browse_tab(
                ui,
                kd_api::view::TableId::Pods,
                kd_api::detail::DetailTab::Overview,
            );
        });
        let back = rerender(&mut dom);
        assert!(back.contains("pbanner dbanner") && !back.contains("chain inline"));

        // Another row: its own name, no banner of the other one.
        let other = ObjectKey::namespaced(Kind::Pod, "batch", "report-29384710-abcde");
        let other_key = other.clone();
        set(&change, move |ui| {
            let _ = crate::drawer::follow(ui, kd_api::view::TableId::Pods, &other_key);
        });
        let moved = rerender(&mut dom);
        assert!(moved.contains(&format!("title=\"{}\"", other.name)));
        assert!(!moved.contains("pbanner"));

        // Escape: the list again, in the place of the detail.
        set(&change, |ui| {
            let _ = crate::keys::close_detail(ui);
        });
        let list = rerender(&mut dom);
        assert!(list.contains("class=\"row grid") && !list.contains("class=\"drawer"));
    }
}
