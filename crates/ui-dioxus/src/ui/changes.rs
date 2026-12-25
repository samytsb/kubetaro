//! The page "What changed" (J1 to J7 of `docs/behaviour.md`): its tabs in the main bar, its
//! filter row, one row per thing that happened on a thin line of time, the times nobody
//! watched, and where the history starts. The rules and the words are in
//! [`crate::changes`]; the link "What changed just before" of a failure is here too
//! ([`before_link`]).

use dioxus::html::geometry::PixelsVector2D;
use dioxus::prelude::*;
use kd_api::changes::{Change, ChangeFocus, ChangeGap, ChangeList, ChangeRange, ChangeWhat};
use kd_catalog::changes::keys;
use kd_catalog::lists::keys as list_keys;

use super::{View, icons};
use crate::changes::{Item, Part, TABS, Tone};
use crate::keys::focus_region;
use crate::state::Region;
use crate::text::display_safe;
use crate::ui::icons::frame::FrameIcon;

/// How many grey rows stand for the list before its first data.
const SKELETON_ROWS: usize = 6;

/// The list the page shows ([`crate::changes::shown`]).
fn list(view: &View) -> Option<&ChangeList> {
    crate::changes::shown(view.data.changes.as_deref(), &view.ui.changes)
}

/// The rows for the keyboard, while the page has the focus.
pub fn stops(view: &View) -> Vec<crate::changes::Stop> {
    let ui = view.state.peek();
    crate::changes::stops(view.data.changes.as_deref(), &ui.changes)
}

// ---------------------------------------------------------------- main bar

/// The tabs of the main bar, each with its count (`1` to `5`); none around a failure, nor
/// under a detail.
pub fn tabs(view: &View) -> Option<Element> {
    if view.ui.changes.focus.is_some() || view.ui.list_covered() {
        return None;
    }
    let catalog = view.catalog();
    let label = catalog.text(keys::TABS);
    let list = list(view);
    let items: Vec<Element> = TABS
        .into_iter()
        .zip([
            keys::TAB_ALL,
            keys::TAB_VERSIONS,
            keys::TAB_ARGO,
            keys::TAB_PODS,
            keys::TAB_CONFIGURATION,
        ])
        .enumerate()
        .map(|(index, (tab, key))| {
            let name = catalog.text(key);
            let digit = (index + 1).to_string();
            let title =
                catalog.text_with(list_keys::VIEW_TITLE, &[("view", &name), ("key", &digit)]);
            let count = list
                .map(|list| catalog.count(crate::changes::tab_changes(list, tab).count() as u64));
            let on = view.ui.changes.tab == tab;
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
                                crate::changes::set_tab(ui, tab);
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

/// The page: its filter row, then the rows by day.
pub fn screen(view: &View) -> Element {
    let mut handle = view.handles.table;
    let focus_on_mount = view.ui.focus == Region::Table && !view.ui.picker.open;
    // Back from a detail or another screen, the list is where it was; around a failure it
    // starts at its top.
    let whole = view.ui.changes.focus.is_none();
    let mut scroll = view.handles.changes_scroll;
    let restore_top = if whole { *scroll.peek() } else { 0.0 };
    let focus_view = view.clone();
    let class = if view.ui.focus == Region::Table {
        "center chg on-slab has-focus"
    } else {
        "center chg on-slab"
    };
    let content = match list(view) {
        Some(list) => rows(view, list),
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
            onscroll: move |event| {
                if whole {
                    scroll.set(event.scroll_top());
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

/// The namespace token of every list and the period, or the failure the page is around.
fn filter_row(view: &View) -> Element {
    let mut bar = view.handles.filter_row;
    match &view.ui.changes.focus {
        Some(focus) => rsx! {
            div { class: "fbar", onmounted: move |event| bar.set(Some(event.data())),
                {failure_token(view, focus)}
            }
        },
        None => rsx! {
            div { class: "fbar", onmounted: move |event| bar.set(Some(event.data())),
                {super::lists::namespace_token(view)}
                {range_control(view)}
            }
        },
    }
}

/// "Autour de **api en échec à 14:04**": its cross (or Escape) shows the whole page again.
fn failure_token(view: &View, asked: &ChangeFocus) -> Element {
    let catalog = view.catalog();
    let around = catalog.text(keys::AROUND);
    // The host corrects the time once it found the failure.
    let focus = list(view)
        .and_then(|list| list.query.focus.as_ref())
        .unwrap_or(asked);
    let value = crate::changes::around(catalog, focus, view.frame.now);
    let remove = catalog.text_with(
        list_keys::TOKEN_REMOVE,
        &[("filter", &format!("{around} {value}"))],
    );
    let click_view = view.clone();
    rsx! {
        span { class: "tok set",
            span { class: "k", "{around}" }
            span { class: "v", "{value}" }
            button {
                class: "x clear",
                r#type: "button",
                title: "{remove}",
                "aria-label": "{remove}",
                onclick: move |_| {
                    click_view
                        .update(|ui| {
                            crate::changes::leave_failure(ui);
                            Vec::new()
                        })
                },
                {icons::close(11)}
            }
        }
    }
}

/// "1 h | 24 h | 7 jours" (`p` goes to the next one).
fn range_control(view: &View) -> Element {
    let catalog = view.catalog();
    let label = catalog.text(keys::RANGE);
    let title = catalog.text_with(list_keys::VIEW_TITLE, &[("view", &label), ("key", "p")]);
    let buttons: Vec<Element> = ChangeRange::ALL
        .into_iter()
        .map(|range| {
            let on = view.ui.changes.range == range;
            let text = catalog.text(match range {
                ChangeRange::Hour => keys::RANGE_HOUR,
                ChangeRange::Day => keys::RANGE_DAY,
                ChangeRange::Week => keys::RANGE_WEEK,
            });
            let click_view = view.clone();
            rsx! {
                button {
                    key: "{range:?}",
                    class: if on { "on" } else { "" },
                    r#type: "button",
                    "aria-pressed": if on { "true" } else { "false" },
                    onclick: move |_| {
                        click_view
                            .update(move |ui| {
                                crate::changes::set_range(ui, range);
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

/// Grey bars where the rows will be, before the first data.
fn skeleton(view: &View) -> Element {
    let label = view.catalog().text(kd_catalog::issues::keys::LOADING);
    rsx! {
        div { class: "chg-wait skeleton", "aria-busy": "true", "aria-label": "{label}",
            for index in 0..SKELETON_ROWS {
                div { key: "{index}", class: "chg-row wait",
                    span {}
                    span { class: "sk-dot" }
                    span { class: "sk-bar w{index}" }
                    span { class: "sk-bar meta" }
                }
            }
        }
    }
}

/// The rows by day with the gaps between them, what an empty list says, the refused
/// sources, and the end of the list.
fn rows(view: &View, list: &ChangeList) -> Element {
    let catalog = view.catalog();
    let tab = view.ui.changes.tab;
    let items = crate::changes::items(catalog, list, tab);
    let current = crate::changes::current(list, &view.ui.changes);
    let on_line = |item: &Item<'_>| !matches!(item, Item::Day(..));
    let first = items.iter().position(on_line);
    let last = items.iter().rposition(on_line);
    let drawn: Vec<Element> = items
        .iter()
        .enumerate()
        .map(|(index, item)| match item {
            Item::Day(title, count) => {
                let count = (*count > 0).then(|| catalog.count(*count));
                rsx! {
                    h2 { key: "day-{title}", class: "chg-day",
                        "{title}"
                        if let Some(count) = count {
                            span { class: "c", "{count}" }
                        }
                    }
                }
            }
            Item::Change(change) => {
                let mut class = String::from("chg-row");
                for (is, name) in [
                    (current == Some(change.id), " on"),
                    (first == Some(index), " first"),
                    (last == Some(index), " last"),
                    (change.unseen, " unseen"),
                    (!change.opens(), " gone"),
                ] {
                    if is {
                        class.push_str(name);
                    }
                }
                row(view, change, class)
            }
            Item::Gap(gap) => gap_row(view, list, gap),
        })
        .collect();
    let nothing = crate::changes::nothing(catalog, list, tab);
    let quiet: Vec<String> = crate::changes::unreadable(view.data.issues.as_deref())
        .into_iter()
        .map(|source| crate::issues::unreadable(catalog, source))
        .collect();
    let ending = crate::changes::ending(catalog, list);
    let see_all = list
        .query
        .focus
        .is_some()
        .then(|| catalog.text(keys::SEE_ALL));
    let all_view = view.clone();
    rsx! {
        div { class: "chg-list", role: "list", {drawn.into_iter()} }
        if let Some(nothing) = nothing {
            p { class: "chg-none", role: "status", "{nothing}" }
        }
        if !quiet.is_empty() {
            div { class: "iquiet", role: "status",
                for (index , line) in quiet.into_iter().enumerate() {
                    p { key: "{index}", {icons::lock(12)} span { "{line}" } }
                }
            }
        }
        if !ending.is_empty() {
            div { class: "chg-start",
                for (index , line) in ending.into_iter().enumerate() {
                    p { key: "{index}", "{line}" }
                }
                if let Some(see_all) = see_all {
                    button {
                        class: "chg-link",
                        r#type: "button",
                        onclick: move |_| {
                            all_view
                                .update(|ui| {
                                    crate::changes::leave_failure(ui);
                                    Vec::new()
                                })
                        },
                        "{see_all}"
                    }
                }
            }
        }
    }
}

/// The parts of a text, each in its tone.
fn parts(parts: Vec<Part>) -> Element {
    let drawn = parts.into_iter().enumerate().map(|(index, part)| {
        let text = part.text;
        match part.tone {
            Tone::Plain => rsx! {
                span { key: "{index}", "{text}" }
            },
            Tone::Name => rsx! {
                b { key: "{index}", "{text}" }
            },
            Tone::Bad => rsx! {
                span { key: "{index}", class: "bad", "{text}" }
            },
            Tone::Mono => rsx! {
                span { key: "{index}", class: "mono", "{text}" }
            },
            Tone::Was => rsx! {
                span { key: "{index}", class: "was", "{text}" }
            },
        }
    });
    rsx! {
        {drawn}
    }
}

/// One thing that happened: its time, its mark on the line, what it is, its detail, its
/// kind, its namespace. A click opens the object.
fn row(view: &View, change: &Change, class: String) -> Element {
    let catalog = view.catalog();
    // What has no time of its own says it in its detail.
    let time = if change.exact {
        catalog.time(change.at)
    } else {
        String::new()
    };
    let what = crate::changes::what(catalog, change);
    let what_title = crate::changes::joined(&what);
    let more = crate::changes::more(catalog, change);
    let more_title = crate::changes::more_title(catalog, change);
    let more_title = (!more_title.is_empty()).then_some(more_title);
    let kind = display_safe(&change.kind).into_owned();
    let namespace = change
        .object
        .namespace
        .as_deref()
        .map(|namespace| display_safe(namespace).into_owned())
        .unwrap_or_default();
    let id = change.id;
    let key = crate::changes::row_key(id);
    let mount_key = key.clone();
    let mut mounted_rows = view.handles.issue_rows;
    let object = change.opens().then(|| change.object.clone());
    let kinds = std::sync::Arc::clone(&view.frame.kinds);
    let click_view = view.clone();
    let on = class.split(' ').any(|name| name == "on");
    rsx! {
        div {
            key: "{key}",
            class: "{class}",
            role: "listitem",
            "aria-current": if on { "true" } else { "false" },
            onmounted: move |event| {
                mounted_rows.write().insert(mount_key.clone(), event.data());
            },
            onclick: move |_| {
                let object = object.clone();
                let kinds = std::sync::Arc::clone(&kinds);
                click_view
                    .update(move |ui| {
                        let mut effects = Vec::new();
                        if ui.focus != Region::Table {
                            effects = focus_region(ui, Region::Table);
                        }
                        effects.extend(crate::changes::open(ui, id, object, &kinds));
                        effects
                    })
            },
            span { class: "chg-at", "{time}" }
            span { class: "chg-rail", {mark(change)} }
            span { class: "chg-what", title: "{what_title}", {parts(what)} }
            span { class: "chg-more", title: more_title, {parts(more)} }
            span { class: "chg-kind", title: "{kind}", "{kind}" }
            span { class: "chg-ns", title: "{namespace}", "{namespace}" }
        }
    }
}

/// What stands on the line of time: the icon of what somebody did, the dot of what
/// happened to the cluster.
fn mark(change: &Change) -> Element {
    let icon = match &change.what {
        ChangeWhat::Version { .. } => FrameIcon::Deployments.draw(15),
        ChangeWhat::Synced { .. } | ChangeWhat::SyncFailed { .. } => icons::sync(15),
        ChangeWhat::Written { .. } => icons::key(15),
        ChangeWhat::Deleted { .. } => icons::trash(15),
        ChangeWhat::Failing { .. } | ChangeWhat::NotReady { .. } => rsx! {
            i { class: "bad" }
        },
        ChangeWhat::Recovered { .. } | ChangeWhat::Ready { .. } => rsx! {
            i { class: "good" }
        },
    };
    let failed = matches!(change.what, ChangeWhat::SyncFailed { .. });
    rsx! {
        span { class: if failed { "chg-mark bad" } else { "chg-mark" }, "aria-hidden": "true", {icon} }
    }
}

/// A time nobody watched, hatched.
fn gap_row(view: &View, list: &ChangeList, gap: &ChangeGap) -> Element {
    let text = crate::changes::gap_text(view.catalog(), gap, list.at);
    let title = crate::changes::joined(&text);
    rsx! {
        div { key: "gap-{gap.from}", class: "chg-gap", role: "listitem",
            span {}
            span { class: "chg-rail" }
            span { class: "chg-text", title: "{title}", {parts(text)} }
        }
    }
}

// ---------------------------------------------------------------- from a failure

/// "Ce qui a changé juste avant": opens the page around `focus` ([`crate::changes`]). Nothing
/// is sent before the click.
pub fn before_link(view: &View, focus: ChangeFocus) -> Element {
    let label = view.catalog().text(keys::BEFORE);
    let click_view = view.clone();
    rsx! {
        button {
            class: "full-why chg-before",
            r#type: "button",
            onclick: move |_| {
                let focus = focus.clone();
                click_view.update(move |ui| crate::changes::before_click(ui, focus))
            },
            {FrameIcon::Changes.draw(14)}
            span { "{label}" }
        }
    }
}
