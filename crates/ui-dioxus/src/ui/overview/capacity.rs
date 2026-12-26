//! "Place libre": what no Pod has asked for, on every Node or on the one marked. The bars
//! are requests, as the scheduler counts them, and the legend says "demandé" (O1 of
//! `docs/behaviour.md`). With metrics-server a thin bar inside shows what is really used
//! ("utilisé"): it does not change what is free. What is left on a Node that takes no Pod
//! is hatched at the end of the bar, and is not counted as free.

use dioxus::prelude::*;
use kd_catalog::room::keys;
use kd_catalog::usage::keys as usage_keys;

use super::page::{Amounts, Free, Page, pods_word};
use super::table::Table;
use super::{cell, keep};
use crate::overview::deck::Rect;
use crate::overview::marks::Mark;
use crate::overview::{Entry, Stop};
use crate::text::display_safe;
use crate::ui::usage;

/// One meter.
struct Meter {
    name: String,
    /// The number, and the word after it.
    value: String,
    word: String,
    /// The share asked for, in percent.
    asked: f64,
    /// The share really used, in percent, when it is measured.
    used: Option<f64>,
    /// What is left on the Nodes that take no Pod, in percent.
    closed: f64,
    /// The numbers of the table: free, asked for, used, on unavailable Nodes, offered.
    cells: [String; 5],
    /// What the marks of the bar are: what is used, its hatched end.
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
    let used = free.cpu.used.is_some().then(|| catalog.text(keys::USED));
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
                        if let Some(used) = meter.used {
                            div { class: "used", width: "{used:.1}%" }
                        }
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
                    if let Some(used) = used {
                        span {
                            i { class: "k-used" }
                            "{used}"
                        }
                    }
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
    // The number, and what the words around it agree with.
    let cores = |milli: u64| {
        let exact = milli as f64 / 1_000.0;
        // Under ten cores the first decimal counts.
        let value = if milli < 10_000 && !milli.is_multiple_of(1_000) {
            catalog.percent_number(exact)
        } else {
            catalog.count(milli / 1_000)
        };
        (value, usage::written(exact))
    };
    let named_cores = |milli: u64| {
        let (value, shown) = cores(milli);
        catalog.text_amount(keys::CORES, shown, &[("value", &value)])
    };
    let memory = |mib: u64| usage::memory(catalog, mib);
    let places = |count: u64| catalog.count(count);
    let left = cores(free.cpu.left());
    let say_cpu = catalog.text_amount(keys::FREE_CPU, left.1, &[("value", &left.0)]);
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
            let shown = usage::written(usage::in_unit(left).0);
            let name = catalog.text(keys::MEMORY);
            meter(page, name, &free.memory, &memory, shown, say)
        },
        {
            let count = free.pods.left();
            let shown = count as f64;
            let say = catalog.text_amount(keys::FREE_PODS, shown, &[("value", &places(count))]);
            let name = pods_word(catalog);
            meter(page, name, &free.pods, &places, shown, say)
        },
    ]
}

/// The meter `name` of `amounts`, written by `text`; the word "free" agrees with `shown`, `say`
/// is the sentence about what is free.
fn meter(
    page: &Page<'_>,
    name: String,
    amounts: &Amounts,
    text: &dyn Fn(u64) -> String,
    shown: f64,
    say: String,
) -> Meter {
    let catalog = page.catalog();
    let share = |part: u64| match amounts.offered {
        0 => 0.0,
        offered => (part as f64 / offered as f64 * 100.0).min(100.0),
    };
    let used = amounts.used.map(|used| {
        let value = text(used);
        let name = catalog.text(usage_keys::USED);
        let said = catalog.text_with(usage_keys::PART, &[("name", &name), ("value", &value)]);
        (value, said)
    });
    let closed = (amounts.closed > 0).then(|| {
        let value = text(amounts.closed);
        catalog.text_with(keys::FREE_CLOSED, &[("value", &value)])
    });
    let value = text(amounts.left());
    let (used, said) = used.unzip();
    let notes: Vec<String> = [said, closed].into_iter().flatten().collect();
    let note = (!notes.is_empty()).then(|| notes.join(". "));
    Meter {
        name,
        word: catalog.text_amount(keys::FREE_WORD, shown, &[]),
        asked: share(amounts.asked),
        used: amounts.used.map(share),
        closed: share(amounts.closed),
        cells: [
            value.clone(),
            text(amounts.asked),
            used.unwrap_or_else(|| "–".to_string()),
            text(amounts.closed),
            text(amounts.offered),
        ],
        say: match &note {
            Some(note) => format!("{say}. {note}"),
            None => say,
        },
        value,
        note,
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
    let measured = free.cpu.used.is_some();
    let mut head = vec![
        String::new(),
        word,
        catalog.text(keys::REQUESTED),
        catalog.text(keys::COL_CLOSED),
        catalog.text(keys::COL_TOTAL),
    ];
    if measured {
        head.insert(3, catalog.text(keys::USED));
    }
    Some(Table {
        stop: Stop::FreeRoom,
        title: catalog.text(keys::FREE),
        head,
        rows: meters(page, &free)
            .into_iter()
            .map(|meter| {
                let [free, asked, used, closed, offered] = meter.cells;
                let mut row = vec![meter.name, free, asked, closed, offered];
                if measured {
                    row.insert(3, used);
                }
                row
            })
            .collect(),
        note: silent(page, &free),
    })
}
