//! "Hors Running par namespace": every namespace with a Pod that fails or waits, the worst
//! first, as one bar each, in the colours of the lead chart. When nothing fails, the
//! namespaces and their Pods (O1, O4 of `docs/behaviour.md`).

use dioxus::prelude::*;
use kd_api::fleet::PodTrouble;
use kd_api::view::SortColumn;
use kd_catalog::overview::keys as ov;
use kd_catalog::room::keys;

use super::super::View;
use super::page::{Page, counted, enter, leave, pins, pods_text, trouble_class, trouble_name};
use super::table::Table;
use super::{cell, keep};
use crate::keys::Effect;
use crate::overview::deck::{NAMES, Rect};
use crate::overview::lead::BANDS;
use crate::overview::marks::Mark;
use crate::overview::{Entry, Stop, Target};
use crate::text::{Weight, display_safe, middle_truncate, ui_text_width};

/// The width of the numbers.
const VALUES: f32 = 46.0;
/// Between the name, the bar and the number.
const GAP: f32 = 10.0;

/// A namespace with something to show.
struct Bar<'a> {
    name: &'a std::sync::Arc<str>,
    /// Its Pods by status, in the order of [`BANDS`]; in a calm cluster all of them, which
    /// run (`None`).
    parts: Vec<(Option<PodTrouble>, u32)>,
    total: u32,
}

/// Whether the bars count what runs: nothing fails or waits, and no moment is marked.
fn calm(page: &Page<'_>) -> bool {
    page.moment.is_none() && page.flows()
}

/// The bars, the longest first.
fn bars<'a>(page: &Page<'a>) -> Vec<Bar<'a>> {
    let Some(fleet) = page.fleet else {
        return Vec::new();
    };
    let calm = calm(page);
    let mut bars: Vec<Bar<'a>> = fleet
        .namespaces
        .iter()
        .zip(&page.tally.namespaces)
        .filter(|(namespace, _)| !namespace.name.is_empty())
        .map(|(namespace, counts)| {
            let parts = if calm {
                vec![(None, namespace.total)]
            } else {
                BANDS.map(Some).into_iter().zip(*counts).collect()
            };
            Bar {
                name: &namespace.name,
                total: parts.iter().map(|(_, count)| count).sum(),
                parts,
            }
        })
        .filter(|bar| bar.total > 0)
        .collect();
    bars.sort_by(|left, right| right.total.cmp(&left.total).then(left.name.cmp(right.name)));
    bars
}

/// The bars that have a row: all of them, or one less than the rows and a line for the
/// others, which are then two at least.
fn shown(count: usize) -> usize {
    if count <= NAMES { count } else { NAMES - 1 }
}

/// The chart, in the second column of the second row.
pub(super) fn render(page: &Page<'_>) -> Element {
    let catalog = page.catalog();
    let deck = page.deck;
    let Rect { x, y, w, h } = cell(page, 1);
    let bars = bars(page);
    let total: u32 = bars.iter().map(|bar| bar.total).sum();
    let (title, number) = if calm(page) {
        let count = bars.len() as u64;
        (
            catalog.text_count(keys::NAMESPACES, count, &[]),
            catalog.count(count),
        )
    } else {
        let count = u64::from(total);
        // At a moment the list holds those of that time which have not recovered since.
        let key = if page.moment.is_some() {
            keys::STILL_NOT_RUNNING
        } else {
            keys::NOT_RUNNING
        };
        (catalog.text_count(key, count, &[]), catalog.count(count))
    };
    let most = f64::from(bars.first().map_or(1, |bar| bar.total).max(1));
    // The names, the bars and the numbers have the same place in every cluster.
    let names = deck.size.pick(88.0_f32, 104.0);
    let track = (w - names - VALUES - 2.0 * GAP).max(10.0);
    let font = deck.size.pick(12.5, 13.0);
    let width = |text: &str| (ui_text_width(text, font, Weight::Regular) * 0.86) as f32;
    let cut = |name: &str| {
        let mut letters = name.chars().count();
        let mut text = name.to_string();
        while letters > 6 && width(&text) > names {
            letters -= 1;
            text = middle_truncate(name, letters).into_owned();
        }
        text
    };
    let kept = shown(bars.len());
    let at = page.marked(Stop::Namespaces);
    let row = deck.line();
    let rows = bars.iter().take(kept).enumerate().map(|(index, bar)| {
        let whole = display_safe(bar.name).into_owned();
        let name = cut(&whole);
        let mark = of_namespace(bar.name);
        let mut class = String::from("names-row f-secondary");
        if let Some(marked) = &page.mark.namespace {
            class.push_str(if marked == bar.name { " lit" } else { " dim" });
        }
        if at == Some(index) {
            class.push_str(" on");
        }
        let value = match page.mark.trouble {
            Some(trouble) => bar
                .parts
                .iter()
                .find(|(of, _)| *of == Some(trouble))
                .map_or(0, |(_, count)| *count),
            None => bar.total,
        };
        let value = catalog.count(u64::from(value));
        let label = format!("{whole}, {}", said(page, bar));
        rsx! {
            button {
                key: "{whole}",
                class: "{class}",
                r#type: "button",
                height: "{row}px",
                title: "{label}",
                "aria-label": "{label}",
                onmouseenter: enter(page.view, mark.clone()),
                onmouseleave: leave(page.view),
                onclick: pins(page.view, mark),
                span { class: "name", width: "{names}px", "{name}" }
                span { class: "bar", width: "{track}px", {parts(page, bar, most, f64::from(track))} }
                span { class: "value", width: "{VALUES}px", "{value}" }
            }
        }
    });
    let rest: u32 = bars.iter().skip(kept).map(|bar| bar.total).sum();
    let others = (bars.len() > kept).then(|| {
        let count = (bars.len() - kept) as u64;
        let view = page.view.clone();
        let text = catalog.text_count(keys::OTHER_NAMES, count, &[]);
        let rest = catalog.count(u64::from(rest));
        rsx! {
            button {
                class: "names-row f-secondary rest",
                r#type: "button",
                height: "{row}px",
                onclick: move |_| table_of(&view),
                span { class: "name", "{text}" }
                span { class: "value", "{rest}" }
            }
        }
    });
    let none = bars.is_empty().then(|| catalog.text(keys::NONE_WAITING));
    let label = catalog.text(keys::BY_NAMESPACE);
    let class = page.stop_class("deck-names", Stop::Namespaces);
    // Its number is larger than its words. In a narrow column they are set closer.
    let title_width = ui_text_width(&title, deck.size.pick(12.5, 13.5), Weight::Regular) * 0.9;
    let narrow = if title_width as f32 + 14.0 > w {
        "f-secondary tight"
    } else {
        "f-secondary"
    };
    rsx! {
        section { id: Stop::Namespaces.id(), class: "{class}", role: "group", tabindex: "-1", "aria-label": "{label}",
            left: "{x}px", top: "{y}px", width: "{w}px", height: "{h}px",
            onmounted: keep(page, Stop::Namespaces),
            h3 { class: narrow,
                span { {counted(&title, &number)} }
            }
            {rows}
            {others}
            if let Some(none) = none {
                p { class: "silent", "{none}" }
            }
        }
    }
}

/// The parts of a bar, one after the other with 2 px between two.
fn parts(page: &Page<'_>, bar: &Bar<'_>, most: f64, track: f64) -> Element {
    let used: Vec<_> = bar.parts.iter().filter(|(_, count)| *count > 0).collect();
    let room = (track - 2.0) * f64::from(bar.total) / most - 2.0 * (used.len() as f64 - 1.0);
    let parts = used.into_iter().map(|(trouble, count)| {
        let colour = trouble.map_or("k-calm", trouble_class);
        // A hollow part needs an inside.
        let (hollow, least) = if *trouble == Some(PodTrouble::Pending) {
            (" hollow", 6.0)
        } else {
            ("", 3.0)
        };
        let width = (room * f64::from(*count) / f64::from(bar.total)).max(least);
        let dim = match page.mark.trouble {
            Some(lit) if *trouble != Some(lit) => " dim",
            _ => "",
        };
        rsx! {
            i { key: "{colour}", class: "k {colour}{hollow}{dim}", width: "{width:.1}px" }
        }
    });
    rsx! {
        {parts}
    }
}

/// What a bar says: "61 Pods hors Running", part by part when there are several.
fn said(page: &Page<'_>, bar: &Bar<'_>) -> String {
    let catalog = page.catalog();
    let parts: Vec<String> = bar
        .parts
        .iter()
        .filter(|(_, count)| *count > 0)
        .map(|(trouble, count)| {
            let count = catalog.count(u64::from(*count));
            let name = trouble.map_or_else(
                || catalog.text(ov::STATUS_RUNNING),
                |trouble| trouble_name(catalog, trouble),
            );
            format!("{count} {name}")
        })
        .collect();
    parts.join(", ")
}

/// "13 autres" shows them: the table of this chart.
fn table_of(view: &View) {
    view.update(|ui| {
        ui.marks.table = Some(Stop::Namespaces);
        Vec::<Effect>::new()
    });
}

fn of_namespace(name: &std::sync::Arc<str>) -> Mark {
    Mark {
        namespace: Some(name.clone()),
        ..Mark::default()
    }
}

/// What the mark of the keyboard goes through: the bars that have a row.
pub(super) fn entries(page: &Page<'_>) -> Vec<Entry> {
    let catalog = page.catalog();
    let calm = calm(page);
    let bars = bars(page);
    let kept = shown(bars.len());
    bars.iter()
        .take(kept)
        .map(|bar| {
            let name = display_safe(bar.name);
            let say = if calm {
                format!("{name}, {}", pods_text(catalog, bar.total, None))
            } else {
                let count = catalog.count(u64::from(bar.total));
                let values = [("name", name.as_ref()), ("count", count.as_str())];
                catalog.text_with(keys::SAY_NAMESPACE, &values)
            };
            Entry {
                mark: of_namespace(bar.name),
                target: Some(Target::PodsIn(bar.name.to_string())),
                say,
            }
        })
        .collect()
}

/// Every namespace that has a bar, without a cut.
pub(super) fn table(page: &Page<'_>) -> Option<Table> {
    page.fleet?;
    let catalog = page.catalog();
    let calm = calm(page);
    let bars = bars(page);
    let namespaces = bars.len() as u64;
    let mut head = vec![catalog.column(SortColumn::Namespace)];
    if !calm {
        head.extend(BANDS.map(|trouble| trouble_name(catalog, trouble)));
    }
    head.push(catalog.text(keys::COL_TOTAL));
    let count = |value: u32| catalog.count(u64::from(value));
    let rows = bars
        .into_iter()
        .map(|bar| {
            let mut row = vec![display_safe(bar.name).into_owned()];
            if !calm {
                row.extend(bar.parts.iter().map(|(_, value)| count(*value)));
            }
            row.push(count(bar.total));
            row
        })
        .collect();
    let title = if calm {
        catalog.text_count(keys::NAMESPACES, namespaces, &[])
    } else {
        catalog.text(keys::BY_NAMESPACE)
    };
    Some(Table {
        stop: Stop::Namespaces,
        title,
        head,
        rows,
        note: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_namespace_is_never_hidden_alone() {
        assert_eq!([0, 4, 6].map(shown), [0, 4, 6]);
        // Seven: five, and "2 autres".
        assert_eq!([7, 40].map(shown), [5, 5]);
    }
}
