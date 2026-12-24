//! A chart as a table (`T`, O6 of `docs/behaviour.md`): the same numbers, for who reads
//! better in rows and for a screen reader. It lies over its own chart, from its left edge, and
//! closes with `T` or Escape; the page under it does not move.

use dioxus::prelude::*;
use kd_catalog::room::keys;

use super::page::Page;
use super::{cabinets, capacity, lead, namespaces};
use crate::overview::Stop;

/// The space the table leaves at the sides of the slab.
const MARGIN: f32 = 10.0;
/// The space inside it, at both sides of its rows.
const INSIDE: f32 = 14.0;

/// The numbers of a chart.
pub(super) struct Table {
    /// The chart.
    pub stop: Stop,
    /// Its title.
    pub title: String,
    /// The name of each column.
    pub head: Vec<String>,
    /// The rows; the first cell names the row.
    pub rows: Vec<Vec<String>>,
    /// What the numbers leave out.
    pub note: Option<String>,
}

/// The table that is open; nothing when its chart is not drawn any more.
pub(super) fn render(page: &Page<'_>) -> Element {
    let table = match page.view.ui.marks.table {
        Some(Stop::Lead) => lead::table(page),
        Some(Stop::FreeRoom) => capacity::table(page),
        Some(Stop::Namespaces) => namespaces::table(page),
        Some(Stop::Cabinets) => cabinets::table(page),
        Some(Stop::Headline | Stop::Problems | Stop::LastLine) | None => None,
    };
    let Some(table) = table else {
        return rsx! {};
    };
    let close = page.catalog().text(keys::TABLE_CLOSE);
    let view = page.view.clone();
    // From the left edge of its chart, less its own margin; it moves left when it would pass
    // the right one. The periods have a column for each status and each lane.
    let deck = &page.deck;
    let (part, least, class) = match table.stop {
        Stop::Lead => (0, 880.0, "deck-table f-micro"),
        Stop::Cabinets => (0, 460.0, "deck-table f-micro low"),
        Stop::Namespaces => (1, 460.0, "deck-table f-micro low"),
        _ => (2, 460.0, "deck-table f-micro low"),
    };
    let (x, own) = deck.columns[part];
    let own = if table.stop == Stop::Lead {
        deck.lead.w
    } else {
        own
    };
    let most = deck.width - 2.0 * MARGIN;
    let width = (own + 2.0 * INSIDE).max(least).min(most);
    let left = (x - INSIDE).min(deck.width - MARGIN - width).max(MARGIN);
    let height = deck.height - 24.0;
    let head = table.head.iter().enumerate().map(|(index, name)| {
        // A long reason may be cut before "BackOff".
        let (start, end) = match name.strip_suffix("BackOff") {
            Some(start) => (start, "BackOff"),
            None => (name.as_str(), ""),
        };
        rsx! {
            th { key: "{index}", scope: "col",
                "{start}"
                wbr {}
                "{end}"
            }
        }
    });
    let rows = table.rows.iter().enumerate().map(|(index, row)| {
        let cells = row.iter().enumerate().map(|(column, cell)| {
            if column == 0 {
                rsx! {
                    th { key: "{column}", scope: "row", "{cell}" }
                }
            } else {
                rsx! {
                    td { key: "{column}", "{cell}" }
                }
            }
        });
        rsx! {
            tr { key: "{index}", {cells} }
        }
    });
    rsx! {
        div { class, left: "{left}px", width: "{width}px", max_height: "{height}px", role: "region", "aria-label": "{table.title}",
            div { class: "deck-table-head",
                b { "{table.title}" }
                button {
                    r#type: "button",
                    onclick: move |_| {
                        view.update(|ui| {
                            ui.marks.table = None;
                            Vec::new()
                        });
                    },
                    "{close}"
                    span { class: "kbd", "T" }
                }
            }
            if let Some(note) = table.note {
                p { "{note}" }
            }
            div { class: "deck-table-rows", tabindex: "0",
                table {
                    thead {
                        tr { {head} }
                    }
                    tbody { {rows} }
                }
            }
        }
    }
}
