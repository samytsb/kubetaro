//! The tab "Scans" of a workload or of a Pod (X9 and X10 of `docs/behaviour.md`): for each
//! container the vulnerabilities of its image, those with a fix first, then the rules it
//! breaks. Its words are in [`crate::scans::tab`].

use dioxus::prelude::*;
use kd_api::catalog::container_role_key;
use kd_api::detail::ContainerRole;
use kd_catalog::lists::keys as list_keys;
use kd_catalog::scans::keys;

use super::View;
use super::scans::{again, flaw_id, fold_class, gaps, note, tag};
use crate::scans::tab::{Broken, Container, FlawFold, FlawRow, Rules, TabPage};

/// How many grey rows stand for the tab before its first answer.
const SKELETON_ROWS: usize = 5;

/// The tab of the object of the detail.
pub fn tab(view: &View) -> Element {
    let detail = view.ui.detail.as_ref();
    let scans = view
        .data
        .workload_scans
        .as_deref()
        // What came for another object is not about this one.
        .filter(|scans| detail.is_some_and(|detail| detail.key == scans.key));
    let page = scans.zip(detail).and_then(|(scans, detail)| {
        crate::scans::tab::page(view.catalog(), scans, &detail.scans, view.frame.now)
    });
    let content = match &page {
        Some(page) => draw(view, page),
        None => skeleton(view),
    };
    let reading = scans.is_none_or(|scans| scans.reading);
    let catalog = view.catalog();
    let text = match scans.and_then(|scans| scans.read_at) {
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
        div { class: "scn-tab",
            div { class: "scn-read",
                span { role: "status", "{text}" }
                {again(&label, &title, reading, move || {
                    click_view.update(|_| crate::scans::tab::refresh())
                })}
            }
            {content}
        }
    }
}

fn skeleton(view: &View) -> Element {
    let label = view.catalog().text(keys::READING);
    rsx! {
        div { class: "scn-wait skeleton", "aria-busy": "true", "aria-label": "{label}",
            for index in 0..SKELETON_ROWS {
                div { key: "{index}", class: "scn-bone",
                    span { class: "sk-bar w{index}" }
                    span { class: "sk-bar meta" }
                }
            }
        }
    }
}

fn draw(view: &View, page: &TabPage) -> Element {
    let containers = page
        .containers
        .iter()
        .map(|container| draw_container(view, container));
    let nothing = page.nothing.as_ref().map(|own| note(0, own));
    let rules = page.rules.as_ref().map(|rules| draw_rules(view, rules));
    rsx! {
        {gaps(view, &page.gaps, "scn-tab-command")}
        if let Some(nothing) = nothing {
            div { class: "scn-sub", {nothing} }
        }
        {containers}
        {rules}
    }
}

fn draw_container(view: &View, container: &Container) -> Element {
    let init = container
        .init
        .then(|| view.catalog().text(container_role_key(ContainerRole::Init)));
    let notes = container
        .notes
        .iter()
        .enumerate()
        .map(|(index, own)| note(index, own));
    let table = (!container.rows.is_empty()).then(|| flaws(view, &container.rows, true));
    let folds: Vec<Element> = container
        .folds
        .iter()
        .map(|fold| draw_fold(view, fold))
        .collect();
    rsx! {
        section { key: "{container.name}", class: "scn-ct",
            h3 {
                "{container.name}"
                if let Some(init) = init {
                    span { class: "scn-tag", "{init}" }
                }
                code { class: "selectable", title: "{container.image}", "{container.image}" }
            }
            div { class: "scn-sub", {notes} }
            {table}
            {folds.into_iter()}
        }
    }
}

/// The vulnerabilities; the columns have their titles once per container.
fn flaws(view: &View, rows: &[FlawRow], titles: bool) -> Element {
    let head = titles.then(|| {
        let head = [
            ("s", keys::COL_SEVERITY),
            ("i", keys::COL_ID),
            ("p", keys::COL_PACKAGE),
            ("v", keys::INSTALLED),
            ("v", keys::FIXED_IN),
            ("", keys::COL_TITLE),
        ];
        let head = head.into_iter().enumerate().map(|(index, (class, key))| {
            let text = view.catalog().text(key);
            rsx! {
                th { key: "{index}", class: class, scope: "col", "{text}" }
            }
        });
        rsx! {
            thead {
                tr { {head} }
            }
        }
    });
    let rows = rows.iter().enumerate().map(|(index, row)| {
        rsx! {
            tr { key: "{index}",
                th { class: "s", scope: "row", "{row.severity}" }
                td { class: "i", {flaw_id(&row.flaw)} }
                td { class: "p", title: "{row.package}", "{row.package}" }
                td { class: "v", title: "{row.installed}", "{row.installed}" }
                td { class: "v to", title: "{row.fixed}", "{row.fixed}" }
                td { class: "q", title: "{row.title}", "{row.title}" }
            }
        }
    });
    rsx! {
        table { class: "scn-t scn-flaws",
            {head}
            tbody { {rows} }
        }
    }
}

fn draw_fold(view: &View, fold: &FlawFold) -> Element {
    let id = fold.id.clone();
    let click_view = view.clone();
    let table = (fold.open && !fold.rows.is_empty()).then(|| flaws(view, &fold.rows, false));
    rsx! {
        button {
            key: "{fold.id}",
            class: fold_class(fold.open, false),
            r#type: "button",
            "aria-expanded": if fold.open { "true" } else { "false" },
            onclick: move |_| {
                let id = id.clone();
                click_view
                    .update(move |ui| {
                        crate::scans::tab::toggle(ui, &id);
                        Vec::new()
                    })
            },
            span { class: "scn-chev", {super::icons::chevron_right(13)} }
            span { class: "scn-title",
                b { "{fold.title}" }
                span { "{fold.text}" }
            }
        }
        {table}
        if let Some(more) = &fold.more {
            p { class: "scn-note", "{more}" }
        }
    }
}

fn draw_rules(view: &View, rules: &Rules) -> Element {
    let catalog = view.catalog();
    let title = catalog.text(keys::BROKEN_RULES);
    let head = [
        ("r", keys::COL_RULE),
        ("s", keys::COL_SEVERITY),
        ("s", keys::COL_TOOL),
        ("", keys::SAYS),
    ]
    .map(|(class, key)| (class, catalog.text(key)));
    let rows: Vec<Element> = rules
        .rows
        .iter()
        .enumerate()
        .map(|(index, rule)| draw_rule(index, rule))
        .collect();
    let notes = rules
        .notes
        .iter()
        .enumerate()
        .map(|(index, own)| note(index, own));
    rsx! {
        section { class: "scn-ct",
            h3 { "{title}" }
            div { class: "scn-sub", {notes} }
            if !rows.is_empty() {
                table { class: "scn-t scn-broken",
                    thead {
                        tr {
                            for (index , (class , title)) in head.into_iter().enumerate() {
                                th { key: "{index}", class: class, scope: "col", "{title}" }
                            }
                        }
                    }
                    tbody { {rows.into_iter()} }
                }
            }
        }
    }
}

fn draw_rule(index: usize, rule: &Broken) -> Element {
    rsx! {
        tr { key: "{index}",
            th { scope: "row", title: "{rule.policy} {rule.rule}",
                "{rule.policy}"
                {tag(rule.tag.as_ref())}
                if !rule.rule.is_empty() {
                    span { class: "t", "{rule.rule}" }
                }
            }
            td { "{rule.severity}" }
            td { class: "q", title: "{rule.tool}", "{rule.tool}" }
            td { class: "says", "{rule.says}" }
        }
    }
}
