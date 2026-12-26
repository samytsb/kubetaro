//! What stands under the "Pourquoi ?" of a scale-up ([`crate::why_chain::scaling_chain`]): the
//! road, one line per step whatever blocks, and beside it what the blocked step is made of (the
//! reasons of the scheduler and what adds a Node, the triggers of KEDA, several metrics, a
//! quota). Under the chain of a Pod that waits for room, the last two sections alone. Rules A2
//! to A6. Nothing here can be clicked, and nothing is asked for.
//!
//! The words are those of [`crate::why_chain::road`] and [`crate::why_chain::sides`]; this
//! module draws them. A mark says how a step stands by its shape, its color comes after.

use dioxus::prelude::*;
use kd_catalog::TextSegment;
use kd_catalog::scaling::keys;

use super::{View, icons};
use crate::chain::tone_class;
use crate::why_chain::{Mark, Meter, RoadLine, Side, SideRow, road, room_sides, sides};

/// The sections of the object of the detail. Nothing before its road is read.
pub(super) fn sections(view: &View) -> Element {
    let Some(detail) = &view.ui.detail else {
        return rsx! {};
    };
    let Some(scaling) = crate::scaling::read_of(&view.data.scaling, &detail.key) else {
        return rsx! {};
    };
    let catalog = view.catalog();
    let now = view.frame.now;
    let is_pod = detail.key.kind == kd_api::Kind::Pod;
    let (lines, sides) = if is_pod {
        let room = scaling.room.as_ref();
        let own_chain = super::detail::waits(view);
        let sides = room.map(|room| room_sides(catalog, room, own_chain, now));
        (Vec::new(), sides.unwrap_or_default())
    } else {
        (road(catalog, scaling), sides(catalog, scaling, now))
    };
    let title = catalog.text(keys::ROAD);
    let class = if super::detail::two_columns(view) {
        "scl-cols wide"
    } else {
        "scl-cols"
    };
    // Without a road, the two sections of a Pod stand side by side.
    let (first, rest) = if is_pod {
        let mut sides = sides.into_iter();
        (sides.next(), sides.collect())
    } else {
        (None, sides)
    };
    if lines.is_empty() && first.is_none() {
        return rsx! {};
    }
    let last = lines.len().saturating_sub(1);
    rsx! {
        div { class: class,
            div { class: "scl-col",
                if !lines.is_empty() {
                    div { class: "why-sec facts",
                        span { "{title}" }
                        i { class: "ln" }
                    }
                    ol { class: "scl-road",
                        for (index , line) in lines.iter().enumerate() {
                            {step(line, index == last)}
                        }
                    }
                }
                if let Some(first) = &first {
                    {section(first)}
                }
            }
            if !rest.is_empty() {
                div { class: "scl-col",
                    for side in rest.iter() {
                        {section(side)}
                    }
                }
            }
        }
    }
}

/// A sentence with its machine words in mono.
fn sentence(segments: &[TextSegment]) -> Element {
    let parts: Vec<Element> = (segments.iter())
        .enumerate()
        .map(|(index, segment)| {
            let text = segment.text.clone();
            if segment.mono {
                rsx! {
                    code { key: "{index}", "{text}" }
                }
            } else {
                rsx! {
                    span { key: "{index}", "{text}" }
                }
            }
        })
        .collect();
    rsx! {
        {parts.into_iter()}
    }
}

/// One step: its mark, its name, what it says.
fn step(line: &RoadLine, is_last: bool) -> Element {
    let class = match line.mark {
        Mark::Passed => "ok",
        Mark::Broken => "crit",
        Mark::Held => "warn",
        Mark::Waits => "wait",
        Mark::Unknown => "ask",
        Mark::NotReached => "off",
    };
    // The line to the next step is dashed once something stops the way.
    let cut = matches!(line.mark, Mark::Broken | Mark::Held | Mark::NotReached) && !is_last;
    let class = if cut {
        format!("scl-step {class} cut")
    } else {
        format!("scl-step {class}")
    };
    let mark = match line.mark {
        Mark::Passed => icons::check(11),
        Mark::Broken => icons::close(12),
        Mark::Held => icons::dash(12),
        Mark::Unknown => rsx! { "?" },
        Mark::Waits | Mark::NotReached => rsx! {},
    };
    let key = format!("{:?}", line.step);
    let (name, marked) = (line.name.clone(), line.marked.clone());
    rsx! {
        li { key: "{key}", class: "{class}",
            span { class: "scl-mark", role: "img", "aria-label": "{marked}", title: "{marked}", {mark} }
            span { class: "scl-name", "{name}" }
            div { class: "scl-said",
                b { {sentence(&line.said)} }
                if let Some(found) = line.meter {
                    {meter(found)}
                }
                for (index , detail) in line.details.iter().enumerate() {
                    small { key: "{index}", {sentence(detail)} }
                }
            }
        }
    }
}

/// A metric against its target: the bar is what was read, the tick is the target. The numbers
/// beside it say the same.
fn meter(meter: Meter) -> Element {
    /// The room past the longer of the two, so that neither touches the end.
    const ROOM: f64 = 1.12;
    let now = f64::from(meter.now_permille);
    let top = now.max(1_000.0) * ROOM;
    let bar = now / top * 100.0;
    let tick = 1_000.0 / top * 100.0;
    rsx! {
        span { class: "scl-meter", "aria-hidden": "true",
            i { width: "{bar:.1}%" }
            u { left: "calc({tick:.1}% - 1px)" }
        }
    }
}

/// One section: its title, its sentence, its rows, the words of the cluster, its note.
fn section(side: &Side) -> Element {
    let title = side.title.clone();
    rsx! {
        div { class: "why-sec facts",
            span { "{title}" }
            i { class: "ln" }
        }
        if let Some(lead) = &side.lead {
            p { class: "scl-lead", {sentence(lead)} }
        }
        if !side.rows.is_empty() {
            ul { class: "scl-list",
                for (index , found) in side.rows.iter().enumerate() {
                    {row(index, found)}
                }
            }
        }
        if let Some(raw) = &side.raw {
            p { class: "scl-raw",
                span { "{raw.head}" }
                code { class: "selectable", "{raw.message}" }
            }
        }
        if let Some(note) = &side.note {
            p { class: "why-note", "{note}" }
        }
    }
}

fn row(index: usize, row: &SideRow) -> Element {
    let label = row.label.clone();
    let state = (row.state.as_ref()).map(|state| (tone_class(state.tone), state.text.clone()));
    rsx! {
        li { key: "{index}", class: "scl-row",
            span { class: "n",
                if let Some(count) = &row.count {
                    b { "{count}" }
                    " "
                }
                "{label}"
            }
            span { class: "v",
                {sentence(&row.value)}
                if let Some(detail) = &row.detail {
                    small { {sentence(detail)} }
                }
            }
            if let Some((tone, text)) = state {
                span { class: "r {tone}", "{text}" }
            }
        }
    }
}
