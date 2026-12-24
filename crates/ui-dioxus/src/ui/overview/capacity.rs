//! "Place libre": what no Pod has asked for, on every Node or on the one marked. The bars
//! are requests, as the scheduler counts them, never use: the app reads no metrics, and
//! the legend says "demandé" (O1 of `docs/behaviour.md`). What is left on a Node that takes
//! no Pod is hatched at the end of the bar, and is not counted as free.

use dioxus::prelude::*;
use kd_catalog::room::keys;

use super::page::{Amounts, Free, Page, pods_word};
use super::table::Table;
use super::{cell, keep};
use crate::overview::deck::Rect;
use crate::overview::marks::Mark;
use crate::overview::{Entry, Stop};
use crate::text::display_safe;

/// One meter.
struct Meter {
    name: String,
    /// The number, and the word after it.
    value: String,
    word: String,
    /// The share asked for, in percent.
    asked: f64,
    /// What is left on the Nodes that take no Pod, in percent.
    closed: f64,
    /// The numbers of the table: free, asked for, on unavailable Nodes, offered.
    cells: [String; 4],
    /// What the hatched end of the bar is, when it has one.
    note: Option<String>,
    /// The whole sentence, for who does not see the bar.
    say: String,
}

/// The meters of `free`, in the third column of the second row.
pub(super) fn render(page: &Page<'_>, free: &Free) -> Element {
    let catalog = page.catalog();
    let Rect { x, y, w, h } = cell(page, 2);
    let title = match page.marked_node() {
        Some((_, node)) => display_safe(&node.name).into_owned(),
        None => catalog.text(keys::FREE),
    };
    let asked = catalog.text(keys::REQUESTED);
    let class = page.stop_class("deck-free", Stop::FreeRoom);
    // The Pods that ask for nothing are in none of these figures: the tooltip and the table
    // say so.
    let silent = silent(page, free);
    let gap = page.deck.meter_gap();
    let at = page.marked(Stop::FreeRoom);
    let meters = meters(page, free)
        .into_iter()
        .enumerate()
        .map(|(index, meter)| {
            let class = if at == Some(index) {
                "meter f-secondary on"
            } else {
                "meter f-secondary"
            };
            // The gap goes over each meter but the first.
            let over = if index == 0 { 0.0 } else { gap };
            rsx! {
                div { key: "{index}", class, margin_top: "{over}px", title: meter.note,
                    span { class: "name", "{meter.name}" }
                    span { class: "value",
                        b { "{meter.value}" }
                        " {meter.word}"
                    }
                    div { class: "track",
                        div { class: "asked", width: "{meter.asked:.1}%" }
                        // Thinner than a pixel it would be a stain.
                        if meter.closed >= 0.5 {
                            div { class: "closed", width: "{meter.closed:.1}%" }
                        }
                    }
                }
            }
        });
    rsx! {
        section { id: Stop::FreeRoom.id(), class: "{class}", role: "group", tabindex: "-1", title: silent,
            left: "{x}px", top: "{y}px", width: "{w}px", height: "{h}px",
            onmounted: keep(page, Stop::FreeRoom),
            h3 { class: "f-secondary",
                span { class: "cut", "{title}" }
                span { class: "keys",
                    span {
                        i { class: "k-asked" }
                        "{asked}"
                    }
                }
            }
            {meters}
        }
    }
}

/// "227 Pods ne demandent rien".
fn silent(page: &Page<'_>, free: &Free) -> Option<String> {
    let count = u64::from(free.silent);
    (count > 0).then(|| page.catalog().text_count(keys::NO_REQUEST, count, &[]))
}

/// CPU, memory, Pod places.
fn meters(page: &Page<'_>, free: &Free) -> Vec<Meter> {
    let catalog = page.catalog();
    // The number, and the count that rules the words around it.
    let cores = |milli: u64| {
        // Under ten cores the first decimal counts.
        let whole = milli / 1_000;
        let value = if milli < 10_000 && !milli.is_multiple_of(1_000) {
            catalog.percent_number(milli as f64 / 1_000.0)
        } else {
            catalog.count(whole)
        };
        (value, whole.max(u64::from(milli > 0)))
    };
    let named_cores = |milli: u64| {
        let (value, count) = cores(milli);
        catalog.text_count(keys::CORES, count, &[("value", &value)])
    };
    let memory = |mib: u64| amount(page, mib);
    let places = |count: u64| catalog.count(count);
    let left = cores(free.cpu.left());
    let say_cpu = catalog.text_with(keys::FREE_CPU, &[("value", &left.0)]);
    vec![
        meter(
            page,
            catalog.text(keys::CPU),
            &free.cpu,
            &named_cores,
            left.1,
            say_cpu,
        ),
        {
            let left = free.memory.left();
            let value = memory(left);
            let say = catalog.text_with(keys::FREE_MEMORY, &[("value", &value)]);
            // The words follow the number as it is written: "11 Ti libres".
            let count = in_unit(left).0 as u64;
            let name = catalog.text(keys::MEMORY);
            meter(page, name, &free.memory, &memory, count, say)
        },
        {
            let count = free.pods.left();
            let say = catalog.text_with(keys::FREE_PODS, &[("value", &places(count))]);
            meter(page, pods_word(catalog), &free.pods, &places, count, say)
        },
    ]
}

/// The meter `name` of `amounts`, written by `text`; `count` rules the word "free", `say` is
/// the sentence about what is free.
fn meter(
    page: &Page<'_>,
    name: String,
    amounts: &Amounts,
    text: &dyn Fn(u64) -> String,
    count: u64,
    say: String,
) -> Meter {
    let catalog = page.catalog();
    let share = |part: u64| match amounts.offered {
        0 => 0.0,
        offered => (part as f64 / offered as f64 * 100.0).min(100.0),
    };
    let closed = (amounts.closed > 0).then(|| {
        let value = text(amounts.closed);
        catalog.text_with(keys::FREE_CLOSED, &[("value", &value)])
    });
    let value = text(amounts.left());
    Meter {
        name,
        word: catalog.text_count(keys::FREE_WORD, count, &[]),
        asked: share(amounts.asked),
        closed: share(amounts.closed),
        cells: [
            value.clone(),
            text(amounts.asked),
            text(amounts.closed),
            text(amounts.offered),
        ],
        say: match &closed {
            Some(closed) => format!("{say}. {closed}"),
            None => say,
        },
        value,
        note: closed,
    }
}

/// An amount of memory, in the unit that keeps two or three digits: "812 Mi", "11 Ti".
fn amount(page: &Page<'_>, mib: u64) -> String {
    let catalog = page.catalog();
    let (value, unit) = in_unit(mib);
    let text = if value < 10.0 {
        catalog.percent_number(value)
    } else {
        catalog.count(value.round() as u64)
    };
    format!("{text}\u{a0}{unit}")
}

/// `mib` in the unit it is written in.
fn in_unit(mib: u64) -> (f64, &'static str) {
    match mib {
        0..1_024 => (mib as f64, "Mi"),
        1_024..1_048_576 => (mib as f64 / 1_024.0, "Gi"),
        _ => (mib as f64 / 1_048_576.0, "Ti"),
    }
}

/// What the mark of the keyboard goes through.
pub(super) fn entries(page: &Page<'_>, free: &Free) -> Vec<Entry> {
    meters(page, free)
        .into_iter()
        .map(|meter| Entry {
            mark: Mark::default(),
            target: None,
            say: meter.say,
        })
        .collect()
}

/// The same numbers as a table, the Pods included.
pub(super) fn table(page: &Page<'_>) -> Option<Table> {
    let catalog = page.catalog();
    let free = page.free()?;
    let word = catalog.text_count(keys::FREE_WORD, 1, &[]);
    Some(Table {
        stop: Stop::FreeRoom,
        title: catalog.text(keys::FREE),
        head: vec![
            String::new(),
            word,
            catalog.text(keys::REQUESTED),
            catalog.text(keys::COL_CLOSED),
            catalog.text(keys::COL_TOTAL),
        ],
        rows: meters(page, &free)
            .into_iter()
            .map(|meter| {
                let [free, asked, closed, offered] = meter.cells;
                vec![meter.name, free, asked, closed, offered]
            })
            .collect(),
        note: silent(page, &free),
    })
}
