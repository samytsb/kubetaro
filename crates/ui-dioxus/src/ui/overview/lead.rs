//! The lead chart of the Overview: how many Pods fail or wait, as threads over the period,
//! the start of each of the first issues, and the lanes of what moved with them, on one
//! time axis (O1 of `docs/behaviour.md`, "Charts" of `DESIGN.md`).
//!
//! The geometry is [`crate::overview::lead`]; this module turns it into an SVG picture,
//! hidden from a screen reader, and lays the words over it as elements of the page. One
//! sheet of glass takes the pointer: where it is gives the period, a click pins it, and
//! under the curves it opens the list of a lane.

use dioxus::prelude::*;
use kd_api::fleet::{PodTrouble, Unwell};
use kd_api::overview::{OverviewBucket, OverviewSeries};
use kd_api::{OverviewRange, UnixMillis};
use kd_catalog::overview::keys as ov;
use kd_catalog::room::keys;

use super::super::View;
use super::cabinets::small_width;
use super::keep;
use super::page::{
    Lane, Page, around, clock, counted, enter, go, in_days, leave, of_issue, of_trouble, opens,
    pins, point, say_period, trouble_class, trouble_name, unavailable,
};
use super::{history_note, period_title};
use crate::overview::deck::Rect;
use crate::overview::lead::{
    BANDS, Cause, Flow, PENDING, Plot, Point, Row, Sums, Threads, Words, bands_of, causes, end_of,
    hour_step, hours, legend_width, legend_words, level, round1, sums, ticks,
};
use crate::overview::marks::Mark;
use crate::overview::{Entry, Moment, Past, Shelf, Stop, Target, moment};
use crate::text::{Weight, display_safe, ui_text_width};

/// The chart with its lanes, its legend and the switch of the period.
pub(super) fn render(page: &Page<'_>) -> Element {
    let view = page.view;
    let class = page.stop_class("deck-lead", Stop::Lead);
    let title = view.catalog().text(keys::LEAD);
    let Rect {
        x: left,
        y: top,
        w: width,
        h: height,
    } = page.deck.lead;
    let table = view.clone();
    let as_table = view.catalog().text(keys::TABLE);
    rsx! {
        section {
            id: Stop::Lead.id(),
            class: "{class}",
            role: "group",
            tabindex: "-1",
            "aria-label": "{title}",
            left: "{left}px",
            top: "{top}px",
            width: "{width}px",
            height: "{height}px",
            onmounted: keep(page, Stop::Lead),
            {range_switch(view)}
            if page.series.is_some() {
                button {
                    class: "deck-as-table f-micro",
                    r#type: "button",
                    onclick: move |_| {
                        table.update(|ui| {
                            ui.marks.table = Some(Stop::Lead);
                            Vec::new()
                        });
                    },
                    "{as_table}"
                    span { class: "kbd", "T" }
                }
            }
            {chart(page)}
        }
    }
}

/// The switch of the period, "1 h", "24 h", "7 j": a group of radio buttons.
fn range_switch(view: &View) -> Element {
    let catalog = view.catalog();
    let shown = view.ui.overview.range;
    let label = catalog.text(ov::RANGE_LABEL);
    let hint = catalog.text(ov::RANGE_HINT);
    let buttons = OverviewRange::ALL.into_iter().map(|range| {
        let on = range == shown;
        let text = catalog.text(kd_api::catalog::overview_range_key(range));
        let click = view.clone();
        rsx! {
            button {
                key: "{text}",
                class: if on { "on" },
                r#type: "button",
                role: "radio",
                "aria-checked": if on { "true" } else { "false" },
                onclick: move |_| {
                    click.update(move |ui| {
                        crate::overview::set_range(ui, range);
                        Vec::new()
                    });
                },
                "{text}"
            }
        }
    });
    rsx! {
        div { class: "deck-range f-secondary", role: "radiogroup", "aria-label": "{label}", title: "{hint}", {buttons} }
    }
}

/// The curves the chart draws.
enum Curves {
    /// What fails or waits.
    Threads(Threads),
    /// What runs, when nothing does.
    Flow(Flow),
}

impl Curves {
    fn y(&self, pods: f64) -> f64 {
        match self {
            Curves::Threads(threads) => threads.y(pods),
            Curves::Flow(flow) => flow.y(pods),
        }
    }
}

fn chart(page: &Page<'_>) -> Element {
    let catalog = page.catalog();
    let (Some(series), Some(plot)) = (page.series, page.plot.as_ref()) else {
        // The history has not answered. The number is there as soon as the Pods are. When no
        // Pod may be read there is nothing to wait for: the chart says so.
        let text = catalog.text(if page.unread {
            keys::UNREAD_PODS
        } else {
            ov::READING_PENDING
        });
        let known = page.now.is_some();
        let mut class = String::from("deck-wait f-body");
        if !known {
            class.push_str(" first");
        }
        let still = if page.unread {
            class.push_str(" still");
            " still"
        } else {
            ""
        };
        // The axes have their place already: the chart fills in, it does not jump in.
        let rest = Plot::empty(&page.deck);
        let lines = rest.lines();
        return rsx! {
            svg { class: "lead-rest{still}", width: "{rest.width}", height: "{rest.height}", "aria-hidden": "true",
                path { d: "{lines}" }
            }
            if known {
                {head(page, &rest, None)}
            }
            p { class, left: "{rest.x0 + 2.0}px", top: if known { "{rest.legend}px" }, "{text}" }
        };
    };
    let flows = page.flows();
    let words = words(page, plot, flows);
    let curves = if flows {
        Curves::Flow(Flow::of(plot, &page.points, words))
    } else {
        Curves::Threads(Threads::of(plot, &page.points, words))
    };
    let starts: Vec<(usize, UnixMillis)> = page
        .numbered()
        .filter_map(|(index, issue)| Some((index, issue.since?)))
        .collect();
    let causes = causes(plot, &starts);
    let main = Main::of(page, plot, &causes, words);
    let (width, height) = (plot.width, plot.height);
    let past = page.moment.map(|at| plot.x(at.end));
    // What comes after the moment marked fades: it had not happened.
    let mask = past.map(|_| "url(#lead-past)");
    let class = match (&page.mark.namespace, page.mark.seat, page.mark.trouble) {
        (Some(_), _, _) | (_, Some(_), _) => "lead-svg scoped",
        (_, _, Some(_)) => "lead-svg lit",
        _ => "lead-svg",
    };
    rsx! {
        svg {
            class: "{class}",
            width: "{width}",
            height: "{height}",
            view_box: "0 0 {width} {height}",
            "aria-hidden": "true",
            defs {
                pattern { id: "lead-hatch", width: "6", height: "6", "patternUnits": "userSpaceOnUse", "patternTransform": "rotate(45)",
                    path { class: "hatch", d: "M0 0V6" }
                }
                linearGradient { id: "lead-flow", x1: "0", y1: "0", x2: "0", y2: "1",
                    stop { class: "flow-top", offset: "0" }
                    stop { class: "flow-foot", offset: "1" }
                }
                if let Some(x) = past {
                    mask { id: "lead-past", "maskUnits": "userSpaceOnUse", x: "0", y: "-40", width: "{width + 40.0}", height: "{height + 40.0}",
                        rect { fill: "#fff", x: "0", y: "-40", width: "{round1(x + 0.5)}", height: "{height + 40.0}" }
                        rect { fill: "#fff", opacity: ".26", x: "{round1(x + 0.5)}", y: "-40", width: "{round1(width + 40.0 - x)}", height: "{height + 40.0}" }
                    }
                }
            }
            {holes(page, plot, series, &curves, words)}
            {grid(page, plot, &curves, words, main.as_ref())}
            g { mask,
                {lanes(page, plot, series)}
                if !page.starting() {
                    {match &curves {
                        Curves::Threads(threads) => threads_of(page, threads),
                        Curves::Flow(flow) => flow_of(page, flow),
                    }}
                }
            }
            {scope(page, plot, &curves)}
            {stems(page, plot, &causes, main.as_ref())}
            {pointed(page, plot, &curves, words)}
            {axis(page, plot, series)}
        }
        {head(page, plot, Some(&curves))}
        {legend(page, plot, flows)}
        {hole_words(page, plot, flows)}
        {empty_words(page, plot, flows)}
        {glass(page, plot, series)}
        {lane_names(page, plot, series)}
        {discs(page, plot, &causes)}
        {main.as_ref().map(|main| main.draw(plot))}
        {time_pill(page, plot)}
    }
}

// ------------------------------------------------------------------ the picture

/// The words over the curves: they stay clear of them.
fn words(page: &Page<'_>, plot: &Plot, flows: bool) -> Words {
    let size = page.deck.size;
    if flows {
        // The number alone, without a legend: its row is for the words of what went wrong.
        return Words {
            right: plot.x1,
            foot: size.pick(88.0, 96.0),
        };
    }
    legend_words(plot, legend_width(plot, &page.gaps), legend_whole(page))
}

/// The width the three failures of the legend take on one line.
fn legend_whole(page: &Page<'_>) -> f64 {
    let counts = page.counts().map_or([0; 4], |pods| bands_of(&pods));
    let (font, gap) = page.deck.size.pick((11.5, 12.0), (12.5, 13.0));
    let items = BANDS[..PENDING].iter().zip(counts).map(|(trouble, count)| {
        let name = trouble_name(page.catalog(), *trouble);
        let number = page.catalog().count(u64::from(count));
        // The square and the two spaces of a line of the legend.
        21.0 + small_width(&name, font) + small_width(&number, font + 2.0) + gap
    });
    items.sum::<f64>() - gap
}

/// The times without a count, hatched over every row, with the Pods that must have
/// been failing already. One that starts under the words of the chart is hatched from their
/// foot: they stay on a clean ground.
fn holes(
    page: &Page<'_>,
    plot: &Plot,
    series: &OverviewSeries,
    curves: &Curves,
    words: Words,
) -> Element {
    let head = head_right(page, plot);
    // Over what runs, no curve has its peak there: the hatching has the whole height, and there
    // is no legend under the number and its sentence.
    let (top, covered) = match curves {
        Curves::Threads(_) => (
            plot.lead.y0,
            Words {
                right: words.right.max(head),
                ..words
            },
        ),
        Curves::Flow(_) => (
            8.0,
            Words {
                right: head,
                foot: plot.legend,
            },
        ),
    };
    let starts: Vec<UnixMillis> = match (page.fleet, curves) {
        (Some(fleet), Curves::Threads(_)) => fleet
            .unwell
            .iter()
            .map(|pod| pod.since.unwrap_or(series.buckets[0].start))
            .collect(),
        _ => Vec::new(),
    };
    let holes = page.gaps.iter().enumerate().map(|(index, gap)| {
        let (left, right) = (plot.x(gap.from), plot.x(gap.to));
        let top = if left < covered.right {
            covered.foot
        } else {
            top
        };
        let height = plot.base() - top;
        let floor = match curves {
            Curves::Threads(threads) if !starts.is_empty() => {
                Some(threads.at_least(plot, *gap, &starts))
            }
            _ => None,
        };
        rsx! {
            g { key: "{index}",
                rect { fill: "url(#lead-hatch)", x: "{round1(left)}", y: "{top}", width: "{round1(right - left)}", height: "{height}" }
                if let Some(floor) = floor {
                    path { class: "at-least", d: "{floor}" }
                }
            }
        }
    });
    rsx! {
        {holes}
    }
}

/// The lines of the scale and their numbers. A line starts at the foot of the first hole,
/// where nothing is written, else after the words. Its number stands as far from the legend as
/// the threads leave it, where it does not read as one of its values, and is left out when it
/// would lie on them or on the line of the `main` cause. The flow of a calm cluster has no
/// scale: its sentence says what one line stands for.
fn grid(
    page: &Page<'_>,
    plot: &Plot,
    curves: &Curves,
    words: Words,
    main: Option<&Main>,
) -> Element {
    let (x0, x1) = (plot.x0, plot.x1);
    let base = rsx! {
        path { class: "base", d: "M{x0} {plot.lead.y1}H{x1}" }
    };
    let Curves::Threads(threads) = curves else {
        return base;
    };
    if page.starting() {
        return rsx! {};
    }
    let catalog = page.catalog();
    let wanted = if plot.lead.height() > 240.0 { 4.0 } else { 2.0 };
    let hole = page
        .gaps
        .first()
        .map(|gap| (plot.x(gap.from), plot.x(gap.to)));
    // Where the sentence of the number ends: over the legend a line may start sooner.
    let head = (x0 + head_width(page) + 16.0).min(words.right);
    // The highest thread around `x`.
    let crest = |x: f64| {
        let near =
            |point: &&Point| plot.x(point.end) >= x - 40.0 && plot.x(point.start) <= x + 24.0;
        let pods = page.points.iter().filter(near).map(Point::total).max();
        threads.y(f64::from(pods.unwrap_or(0)))
    };
    // A line whose number is after the first hole starts there.
    let after_hole = |x: f64| hole.map(|(_, to)| to).filter(|to| *to < x);
    // A hole has its own words.
    let in_hole = |x: f64| {
        (page.gaps.iter()).any(|gap| plot.x(gap.from) < x + 4.0 && plot.x(gap.to) > x - 24.0)
    };
    let lines = ticks(threads.max, wanted).into_iter().map(|value| {
        let y = threads.y(value);
        let over = y < plot.legend - 4.0;
        // Right under the legend, a number would still read as one of its values.
        let beside = !over && y <= words.foot + 18.0;
        // Where the line may start, then its number.
        let first = if y > words.foot + 8.0 {
            x0
        } else if over {
            head
        } else {
            words.right.min(x1)
        };
        let free = if beside { words.right.min(x1) } else { first };
        let text = catalog.count(value as u64);
        let wide = 7.0 * text.len() as f64;
        // After the hole, else before it: beside the words it would read as one of them.
        let after = hole
            .filter(|(_, to)| x1 - to > 40.0 && *to >= free)
            .map(|(_, to)| (to, to + 4.0, "start", -3.0));
        let before = hole
            .filter(|(from, _)| from - free > 44.0)
            .map(|(from, _)| (from, from - 5.0, "end", 3.5));
        // Without a hole, at the end of the line, as far as can be from the words.
        let end = (hole.is_none() && x1 - free > 44.0)
            .then_some((first + 8.0, x1 - 2.0, "end", -3.0));
        let alone = (!beside).then_some((first + 8.0, free + 10.0, "start", -3.0));
        let clear = |&(_, x, anchor, dy): &(f64, f64, &str, f64)| {
            let left = if anchor == "end" { x - wide } else { x };
            let struck = |main: &Main| main.x > left - 3.0 && main.x < left + wide + 3.0;
            y + dy < crest(x) - 3.0 && left + wide <= x1 && !main.is_some_and(struck)
        };
        // Else before the last period that rises over the line, 40 px or more from the words.
        let ahead = (page.points.iter().rev())
            .map(|point| plot.x(point.start) - 26.0)
            .take_while(|x| x - free > 40.0 + wide)
            .map(|x| (after_hole(x).unwrap_or(first + 8.0), x, "end", -3.0))
            .find(|place| clear(place) && !in_hole(place.1));
        let places: Vec<_> = [after, before, end, ahead, alone]
            .into_iter()
            .flatten()
            .collect();
        let place = places.iter().copied().find(clear);
        let start = place.or(places.first().copied());
        let start = start.map_or(first + 8.0, |(start, ..)| start);
        rsx! {
            path { key: "{text}", class: "grid", d: "M{round1(start)} {round1(y)}H{x1}" }
            if let Some((_, x, anchor, dy)) = place {
                text { class: "tick halo", x: "{round1(x)}", y: "{round1(y + dy)}", "text-anchor": anchor, "{text}" }
            }
        }
    });
    rsx! {
        {lines}
        {base}
    }
}

fn threads_of(page: &Page<'_>, threads: &Threads) -> Element {
    let lit = page.mark.trouble;
    let bands = threads.bands.iter().map(|band| {
        let colour = trouble_class(band.trouble);
        let class = match lit {
            Some(trouble) if trouble != band.trouble => format!("band {colour} dim"),
            _ => format!("band {colour}"),
        };
        let waits = band.trouble == PodTrouble::Pending;
        let ends = band.ends.iter().enumerate().map(|(index, (x, y))| {
            let (x, y) = (round1(*x), round1(*y));
            if waits && !threads.lone {
                rsx! {
                    path { key: "{index}", class: "end", d: "M{round1(x - 2.4)} {y}h4.8" }
                }
            } else {
                rsx! {
                    circle { key: "{index}", class: "end", cx: "{x}", cy: "{y}", r: "{round1(threads.radius)}" }
                }
            }
        });
        rsx! {
            g { key: "{colour}", class: "{class}",
                if !band.ground.is_empty() {
                    path { class: "ground", d: "{band.ground}" }
                }
                path { class: "thread", d: "{band.threads}" }
                if !band.crest.is_empty() {
                    path { class: "crest", d: "{band.crest}" }
                }
                {ends}
            }
        }
    });
    rsx! {
        g { class: if threads.lone { "threads lone" } else { "threads" }, {bands} }
    }
}

fn flow_of(page: &Page<'_>, flow: &Flow) -> Element {
    let catalog = page.catalog();
    let threads = flow
        .threads
        .iter()
        .enumerate()
        .map(|(index, (d, opacity))| {
            rsx! {
                path { key: "{index}", class: "thread", d: "{d}", opacity: "{opacity:.2}" }
            }
        });
    let ends = flow.ends.iter().enumerate().map(|(index, (x, y, opacity))| {
        rsx! {
            circle { key: "{index}", class: "end", cx: "{round1(*x)}", cy: "{round1(*y)}", r: "1.5", opacity: "{opacity:.2}" }
        }
    });
    let trouble = flow.trouble.iter().enumerate().map(|(index, trouble)| {
        let class = if trouble.failing { "k-crash" } else { "k-pending" };
        let words = (trouble.pods > 0).then(|| {
            if trouble.failing {
                catalog.text_count(keys::FAILING_PODS, u64::from(trouble.pods), &[])
            } else {
                catalog.text_with(
                    keys::PENDING_COUNT,
                    &[("count", &catalog.count(u64::from(trouble.pods)))],
                )
            }
        });
        rsx! {
            g { key: "{index}", class: "trouble {class}",
                path { class: "casing", d: "{trouble.path}" }
                path { d: "{trouble.path}" }
                if let Some(words) = words {
                    text { class: "tick halo", x: "{round1(trouble.x)}", y: "{round1(trouble.y)}", "text-anchor": "middle", "{words}" }
                }
            }
        }
    });
    rsx! {
        g { class: "flow",
            path { class: "ground", fill: "url(#lead-flow)", d: "{flow.ground}" }
            {threads}
            path { class: "crest", d: "{flow.crest}" }
            {ends}
            {trouble}
        }
    }
}

/// The curve of what is marked alone, a namespace or a Node: the Pods that fail or wait
/// now, from the moment each one began.
fn scope(page: &Page<'_>, plot: &Plot, curves: &Curves) -> Element {
    let (Some(fleet), Curves::Threads(threads)) = (page.fleet, curves) else {
        return rsx! {};
    };
    let namespace = page.mark.namespace.as_ref().and_then(|name| {
        fleet
            .namespaces
            .iter()
            .position(|namespace| namespace.name == *name)
    });
    if namespace.is_none() && page.mark.seat.is_none() {
        return rsx! {};
    }
    let ours = |pod: &&Unwell| {
        namespace.is_none_or(|index| usize::from(pod.namespace) == index)
            && page.mark.seat.is_none_or(|seat| pod.seat == Some(seat))
            && page
                .mark
                .trouble
                .is_none_or(|trouble| pod.trouble == trouble)
    };
    let starts: Vec<UnixMillis> = fleet
        .unwell
        .iter()
        .filter(ours)
        .map(|pod| pod.since.unwrap_or(plot.from))
        .collect();
    if starts.is_empty() {
        return rsx! {};
    }
    let whole = crate::overview::lead::Gap {
        from: plot.from,
        to: plot.to,
    };
    let line = threads.at_least(plot, whole, &starts);
    let y1 = plot.lead.y1;
    let ground = format!("{line}V{y1}H{}Z", plot.x0);
    rsx! {
        g { class: "own",
            path { class: "ground", d: "{ground}" }
            path { class: "crest", d: "{line}" }
        }
    }
}

fn lanes(page: &Page<'_>, plot: &Plot, series: &OverviewSeries) -> Element {
    let drawn = page.lanes.iter().zip(&plot.lanes).map(|(lane, row)| {
        let key = lane.name();
        match lane {
            Lane::Nodes => {
                let level = level(plot, *row, series, unavailable);
                rsx! {
                    g { key: "{key}", class: "lane level",
                        path { class: "base", d: "M{plot.x0} {round1(row.y1)}H{plot.x1}" }
                        path { class: "calm", d: "{level.line}" }
                        path { class: "ground", d: "{level.ground}" }
                        path { class: "step", d: "{level.steps}" }
                    }
                }
            }
            Lane::Restarts => sum(
                plot,
                key,
                "lane",
                &sums(plot, *row, series, |b| b.restarts, None),
            ),
            Lane::Warnings => sum(
                plot,
                key,
                "lane",
                &sums(plot, *row, series, |b| b.warnings, None),
            ),
            Lane::Syncs => {
                let failed = |bucket: &OverviewBucket| bucket.syncs_failed;
                let both = sums(plot, *row, series, |b| b.syncs_succeeded, Some(&failed));
                sum(plot, key, "lane syncs", &both)
            }
        }
    });
    rsx! {
        {drawn}
    }
}

fn sum(plot: &Plot, key: &str, class: &str, sums: &Sums) -> Element {
    let zero = round1(sums.zero);
    let steps = |class: &'static str, steps: &crate::overview::lead::Steps| {
        rsx! {
            g { class,
                path { class: "ground", d: "{steps.ground}" }
                path { class: "ground part", d: "{steps.partial_ground}" }
                path { class: "step", d: "{steps.line}" }
                path { class: "step part", d: "{steps.partial}" }
            }
        }
    };
    rsx! {
        g { key: "{key}", class: "{class}",
            path { class: "base", d: "M{plot.x0} {zero}H{plot.x1}" }
            {steps("up", &sums.up)}
            if let Some(down) = &sums.down {
                {steps("down", down)}
            }
        }
    }
}

/// From the start of each issue to its number, and the line of the main one: it starts at the
/// top of the chart, or under the words when it would cross them, and crosses every row.
fn stems(page: &Page<'_>, plot: &Plot, causes: &[Cause], line: Option<&Main>) -> Element {
    let Some(rail) = plot.rail else {
        return rsx! {};
    };
    let y1 = plot.lead.y1;
    // The main one is on its line: it has no stem.
    let apart = |cause: &&Cause| cause.index != 0 || (cause.x - cause.place).abs() >= 1.0;
    let stems = causes.iter().filter(apart).map(|cause| {
        let (x, place) = (round1(cause.x), round1(cause.place));
        rsx! {
            path { key: "{cause.index}", class: "stem", d: "M{x} {y1 + 1.0}L{place} {round1(rail - 8.0)}" }
        }
    });
    let fibre = line.map(|main| {
        let d = format!("M{} {}V{}", round1(main.x), round1(main.top), plot.base());
        let class = match page.moment {
            // It had not begun.
            Some(at) if plot.x(at.end) < main.x => "fibre off",
            _ => "fibre",
        };
        rsx! {
            path { class, d: "{d}" }
        }
    });
    rsx! {
        {stems}
        {fibre}
    }
}

/// The crosshair of the moment marked, and a dot on each curve.
fn pointed(page: &Page<'_>, plot: &Plot, curves: &Curves, words: Words) -> Element {
    let Some(at) = page.moment else {
        return rsx! {};
    };
    let x = round1(plot.x(at.end));
    let top = if x < words.right {
        words.foot.max(plot.lead.y0 - 4.0)
    } else {
        plot.lead.y0 - 4.0
    };
    let base = plot.base();
    let left = round1(plot.x(at.start));
    let from = plot.lanes.first().map_or(base, |lane| lane.y0 - 2.0);
    let mut dots: Vec<(&'static str, f64)> = Vec::new();
    if let Some(counts) = page.counts() {
        match curves {
            Curves::Flow(_) => dots.push(("k-calm", curves.y(f64::from(counts.running)))),
            Curves::Threads(_) => {
                let mut pods = 0.0;
                for (trouble, count) in BANDS.into_iter().zip(bands_of(&counts)) {
                    pods += f64::from(count);
                    let y = curves.y(pods);
                    let apart = dots.last().is_none_or(|(_, last)| last - y >= 6.0);
                    if count > 0 && apart {
                        dots.push((trouble_class(trouble), y));
                    }
                }
            }
        }
    }
    let dots = dots.into_iter().map(|(class, y)| {
        rsx! {
            circle { key: "{class}", class: "dot {class}", cx: "{x}", cy: "{round1(y)}", r: "4" }
        }
    });
    rsx! {
        rect { class: "slice", x: "{left}", y: "{from}", width: "{round1(x - left)}", height: "{round1(base - from)}" }
        path { class: "cross", d: "M{x} {round1(top)}V{round1(base + 5.0)}" }
        {dots}
    }
}

fn axis(page: &Page<'_>, plot: &Plot, series: &OverviewSeries) -> Element {
    let catalog = page.catalog();
    let days = in_days(series);
    let base = plot.base();
    let step = hour_step(plot, days);
    let pill = page.moment.map(|at| plot.x(at.end));
    let clear = |x: f64| pill.is_none_or(|pill| (pill - x).abs() > 38.0);
    let labels = hours(plot, step, |at| catalog.minute_of_day(at))
        .into_iter()
        .map(|at| {
            let x = round1(plot.x(at));
            let text = if days {
                catalog.date(at, page.view.frame.now)
            } else {
                catalog.time(at)
            };
            rsx! {
                path { key: "{at}", class: "base", d: "M{x} {base}v4" }
                if clear(x) {
                    text { class: "tick", x: "{x}", y: "{base + 17.0}", "text-anchor": "middle", "{text}" }
                }
            }
        });
    let now = catalog.time(series.at);
    rsx! {
        {labels}
        if clear(plot.x1 - 12.0) {
            text { class: "tick now", x: "{plot.x1}", y: "{base + 17.0}", "text-anchor": "end", "{now}" }
        }
    }
}

// ------------------------------------------------------------------ the words

/// The size of the numeral, small and usual.
const NUMERAL: (f64, f64) = (44.0, 58.0);

/// The width of the number and of its sentence. The figures of the numeral are 0.393 of its
/// size wide, and the letters of the sentence narrower than those of the measure.
fn head_width(page: &Page<'_>) -> f64 {
    let catalog = page.catalog();
    let size = page.deck.size;
    let pods = page.counts().unwrap_or_default();
    let (shown, key) = if page.flows() {
        (pods.running, keys::RUNNING_PODS)
    } else {
        (pods.failing(), keys::FAILING_PODS)
    };
    let number = catalog.count(u64::from(shown));
    let title = catalog.text_count(key, u64::from(shown), &[]);
    let mut title = title.replacen(&number, "", 1);
    let mut square = 0.0;
    if pods.pending > 0 {
        title.push_str(&catalog.text_count(keys::AND_WAITING, u64::from(pods.pending), &[]));
        square = 14.0;
    }
    number.chars().count() as f64 * 0.393 * size.pick(NUMERAL.0, NUMERAL.1)
        + 11.0
        + square
        + ui_text_width(title.trim(), size.pick(13.5, 15.0), Weight::Medium) * 0.95
}

/// What the head may take: it stops before the first hole, or at the end.
fn head_room(page: &Page<'_>, plot: &Plot) -> f64 {
    legend_width(plot, &page.gaps).min(plot.x1 - plot.x0 - 4.0)
}

/// Where the number and its sentence end.
fn head_right(page: &Page<'_>, plot: &Plot) -> f64 {
    plot.x0 + 2.0 + head_width(page).min(head_room(page, plot))
}

/// The number, and its sentence.
fn head(page: &Page<'_>, plot: &Plot, curves: Option<&Curves>) -> Element {
    let catalog = page.catalog();
    let left = plot.x0 + 2.0;
    let flows = page.flows();
    let count = |value: u32| catalog.count(u64::from(value));
    let words = |key: &str, value: u32| {
        let text = catalog.text_count(key, u64::from(value), &[]);
        let value = count(value);
        let [before, _, after] = around(&text, &value);
        format!("{before}{after}").trim().to_string()
    };
    let (number, title, waiting) = match page.counts() {
        Some(pods) if flows => (
            count(pods.running),
            words(keys::RUNNING_PODS, pods.running),
            0,
        ),
        Some(pods) => (
            count(pods.failing()),
            words(keys::FAILING_PODS, pods.failing()),
            pods.pending,
        ),
        // Nothing was counted. What fails now and had started is the least it can be.
        None => {
            let least = page.fleet.zip(page.moment).map_or(0, |(fleet, at)| {
                let failing = |pod: &&Unwell| pod.trouble.is_failing();
                fleet.unwell_at(at.end).iter().filter(failing).count()
            });
            let number = if least > 0 && page.moment.is_some_and(|at| at.past == Past::Closed) {
                format!("≥{}", catalog.count(least as u64))
            } else {
                "–".to_string()
            };
            (number, words(keys::FAILING_PODS, 2), 0)
        }
    };
    // The figure a day before, or the one of now beside a figure of the past.
    let second = match (page.moment, page.now) {
        (Some(at), _) if at.past == Past::Closed => Some(catalog.text(keys::APP_CLOSED)),
        (Some(at), _) if at.past != Past::Counted => None,
        (Some(_), Some(now)) => {
            let value = if flows { now.running } else { now.failing() };
            let name = catalog.text(keys::NOW);
            let values = [("name", name.as_str()), ("count", &count(value))];
            Some(catalog.text_with(keys::RAIL_COUNT, &values))
        }
        _ if flows => curves.and_then(|curves| match curves {
            // Nothing runs: there is no line to explain.
            Curves::Flow(_) if page.now.is_none_or(|now| now.running == 0) => None,
            Curves::Flow(flow) => {
                let unit = u64::from(flow.per);
                Some(catalog.text_count(keys::THREAD_UNIT, unit, &[]))
            }
            Curves::Threads(_) => None,
        }),
        _ => page
            .summary
            .and_then(|summary| summary.pods.failing_day_ago)
            .map(|ago| catalog.text_with(ov::DAY_AGO, &[("count", &count(ago))])),
    };
    let waiting = (waiting > 0).then(|| {
        let text = catalog.text_count(keys::AND_WAITING, u64::from(waiting), &[]);
        let value = count(waiting);
        let [before, number, after] = around(&text, &value);
        (before.to_string(), format!("{number}{after}"))
    });
    // In a narrow chart the sentence is cut before it runs over a hole.
    let width = head_room(page, plot);
    let whole = waiting.as_ref().map_or_else(
        || title.clone(),
        |(before, after)| format!("{title}{before}{after}"),
    );
    rsx! {
        div { class: "lead-head", left: "{left}px", max_width: "{round1(width)}px",
            span { class: "lead-number f-numeral", "{number}" }
            div { class: "lead-words",
                p { class: "lead-title f-section", title: "{whole}",
                    "{title}"
                    if let Some((before, after)) = waiting {
                        "{before}"
                        i { class: "k-pending k hollow" }
                        "{after}"
                    }
                }
                if let Some(second) = second {
                    p { class: "lead-second f-caption", "{second}" }
                }
            }
        }
    }
}

/// The three failures with their counts: a button each, which marks its status. Pending is
/// in the sentence over them.
fn legend(page: &Page<'_>, plot: &Plot, flows: bool) -> Element {
    if flows {
        return rsx! {};
    }
    let Some(pods) = page.counts() else {
        return rsx! {};
    };
    let catalog = page.catalog();
    let counts = bands_of(&pods);
    let at = page.marked(Stop::Lead);
    let first = page.points.len();
    let items = BANDS[..PENDING].iter().enumerate().map(|(index, trouble)| {
        let (colour, name) = (trouble_class(*trouble), trouble_name(catalog, *trouble));
        let count = catalog.count(u64::from(counts[index]));
        let mut class = String::from("lead-key f-micro");
        if page.mark.trouble.is_some_and(|lit| lit != *trouble) {
            class.push_str(" dim");
        }
        if at == Some(first + index) {
            class.push_str(" on");
        }
        let pressed = page.view.ui.marks.pin.trouble == Some(*trouble);
        rsx! {
            button {
                key: "{colour}",
                class: "{class}",
                r#type: "button",
                "aria-pressed": if pressed { "true" } else { "false" },
                onmouseenter: enter(page.view, of_trouble(*trouble)),
                onmouseleave: leave(page.view),
                onclick: pins(page.view, of_trouble(*trouble)),
                i { class: "k {colour}" }
                b { "{count}" }
                "{name}"
            }
        }
    });
    let (left, width) = (plot.x0 + 2.0, legend_width(plot, &page.gaps));
    rsx! {
        div { class: "lead-legend", left: "{left}px", top: "{plot.legend}px", width: "{round1(width)}px", {items} }
    }
}

/// "rien de compté" and its hours, over each hole that is wide enough to say it.
fn hole_words(page: &Page<'_>, plot: &Plot, flows: bool) -> Element {
    let catalog = page.catalog();
    let nothing = catalog.text(keys::APP_CLOSED);
    // In the middle of the free height; over what runs, where its line would go on.
    let covered = words(page, plot, flows);
    let top = if flows {
        covered.foot - page.deck.size.pick(10.0, 14.0)
    } else {
        plot.lead.y0 + plot.lead.height() * 0.394
    };
    let holes = page.gaps.iter().enumerate().filter_map(|(index, gap)| {
        let (left, right) = (plot.x(gap.from), plot.x(gap.to));
        let width = right - left;
        if width < 56.0 {
            return None;
        }
        let hours = catalog.text_with(
            ov::PERIOD,
            &[
                ("start", &clock(page, gap.from)),
                ("end", &clock(page, gap.to)),
            ],
        );
        // Never on the legend, which a small window has at that height.
        let top = if !flows && left < covered.right {
            top.max(covered.foot)
        } else {
            top
        };
        let font = page.deck.size.pick(11.0, 12.0);
        let fits = ui_text_width(&hours, font, Weight::Regular) * 0.95 < width + 8.0;
        Some(rsx! {
            p { key: "{index}", class: "lead-hole f-micro", left: "{round1(left)}px", top: "{round1(top)}px", width: "{round1(width)}px",
                span { "{nothing}" }
                if fits {
                    span { class: "hours", "{hours}" }
                }
            }
        })
    });
    rsx! {
        {holes}
    }
}

/// What the curves cannot say yet: the history is short, or empty, or nothing ever failed
/// in it.
fn empty_words(page: &Page<'_>, plot: &Plot, flows: bool) -> Element {
    let quiet = !flows && page.points.iter().all(|point| point.total() == 0);
    let text = history_note(page.view, page.series)
        .or_else(|| quiet.then(|| page.catalog().text(keys::NONE_WAITING)));
    let Some(text) = text else {
        return rsx! {};
    };
    let (left, top) = (plot.x0 + 10.0, plot.lead.y1 - 26.0);
    rsx! {
        p { class: "lead-note f-body", role: "status", left: "{left}px", top: "{top}px", "{text}" }
    }
}

/// The period of the figures of the lanes, then the name of each lane with its figure: a
/// button that opens its list.
fn lane_names(page: &Page<'_>, plot: &Plot, series: &OverviewSeries) -> Element {
    let catalog = page.catalog();
    let Some(bucket) = page.period().filter(|_| !plot.lanes.is_empty()) else {
        return rsx! {};
    };
    let under_way = series
        .buckets
        .last()
        .is_some_and(|last| last.start == bucket.start);
    let period = if under_way {
        catalog.text_with(keys::SINCE_BUCKET, &[("time", &catalog.time(bucket.start))])
    } else {
        period_title(page.view, bucket, series.bucket_ms)
    };
    let at = page.marked(Stop::Lead);
    let offset = page.points.len() + PENDING;
    let width = plot.x0 - 10.0;
    let font = page.deck.size.pick(11.5, 12.5);
    // The height of two lines of words.
    let height = 32.0;
    let names = page
        .lanes
        .iter()
        .zip(&plot.lanes)
        .enumerate()
        .map(|(index, (lane, row))| {
            let said = page.lane_says(*lane, bucket);
            let top = row.middle() - height / 2.0;
            let mut class = String::from("lead-lane f-micro");
            if at == Some(offset + index) {
                class.push_str(" on");
            }
            let words = match said {
                Some((count, text)) => {
                    // The number is larger than the words. Too long for one line, they are set
                    // closer.
                    let number = catalog.count(u64::from(count));
                    let larger =
                        small_width(&number, 14.5) * 1.06 - small_width(&number, font) + 2.0;
                    if small_width(&text, font) + larger > width {
                        class.push_str(" tight");
                    }
                    counted(&text, &number)
                }
                None => rsx! {
                    {catalog.text(lane.name())}
                },
            };
            rsx! {
                button {
                    key: "{lane.name()}",
                    class,
                    r#type: "button",
                    top: "{round1(top)}px",
                    width: "{width}px",
                    height: "{height}px",
                    onclick: opens(page.view, lane.target()),
                    span { {words} }
                }
            }
        });
    rsx! {
        p { class: "lead-since f-tick", top: "{round1(plot.since)}px", "{period}" }
        {names}
    }
}

/// From one lane to the next.
fn row_step(plot: &Plot) -> f64 {
    match plot.lanes[..] {
        [Row { y0: first, .. }, Row { y0: second, .. }, ..] => second - first,
        _ => 30.0,
    }
}

/// The number of each issue at its start: a click opens the issue.
fn discs(page: &Page<'_>, plot: &Plot, causes: &[Cause]) -> Element {
    let Some(rail) = plot.rail else {
        return rsx! {};
    };
    let catalog = page.catalog();
    let now = page.view.frame.now;
    let ended = page.moment.map(|at| at.end);
    let discs = causes.iter().filter_map(|cause| {
        let issue = page.issues.get(cause.index)?;
        let mark = of_issue(issue);
        let mut class = String::from("lead-disc");
        if cause.index == 0 {
            class.push_str(" first");
        }
        if page.mark.issue == mark.issue {
            class.push_str(" on");
        }
        if ended.is_some_and(|end| issue.since.is_some_and(|since| since > end)) {
            class.push_str(" off");
        }
        let title = display_safe(&crate::issues::title(catalog, issue, now)).into_owned();
        let label = format!("{} {title}", clock(page, issue.since?));
        let rank = catalog.count(cause.index as u64 + 1);
        let (left, top) = (round1(cause.place - 12.0), round1(rail - 12.0));
        Some(rsx! {
            button {
                key: "{cause.index}",
                class: "{class}",
                r#type: "button",
                left: "{left}px",
                top: "{top}px",
                title: "{label}",
                "aria-label": "{label}",
                onmouseenter: enter(page.view, mark),
                onmouseleave: leave(page.view),
                onclick: opens(page.view, Target::issue(issue)),
                span { "{rank}" }
            }
        })
    });
    rsx! {
        {discs}
    }
}

/// The line of the main issue, and its time beside it: the title of the page and the list say
/// the rest.
struct Main {
    /// Where the line is.
    x: f64,
    /// Its top.
    top: f64,
    /// The time, and whether it stands at the left of the line; `None` when neither side has
    /// room.
    time: Option<(String, bool)>,
}

impl Main {
    fn of(page: &Page<'_>, plot: &Plot, causes: &[Cause], words: Words) -> Option<Main> {
        let x = causes.iter().find(|cause| cause.index == 0)?.x;
        let since = page.issues.first()?.since?;
        // The number, its sentence and the legend are never crossed.
        let head = head_right(page, plot);
        if x < head.max(words.right) + 6.0 {
            return Some(Main {
                x,
                top: words.foot,
                time: None,
            });
        }
        let text = clock(page, since);
        let width = ui_text_width(&text, page.deck.size.pick(12.0, 13.0), Weight::Medium);
        let left = x - 9.0 - width > head + 8.0;
        let time = (left || x + 9.0 + width < plot.width).then_some((text, left));
        Some(Main { x, top: 4.0, time })
    }

    fn draw(&self, plot: &Plot) -> Element {
        let Some((time, at_left)) = &self.time else {
            return rsx! {};
        };
        let right = at_left.then(|| format!("{}px", round1(plot.width - self.x + 9.0)));
        let left = (!at_left).then(|| format!("{}px", round1(self.x + 9.0)));
        rsx! {
            p { class: "lead-main f-caption", left, right, "{time}" }
        }
    }
}

/// The time of the moment marked, on the axis.
fn time_pill(page: &Page<'_>, plot: &Plot) -> Element {
    let Some(at) = page.moment else {
        return rsx! {};
    };
    let text = clock(page, at.end);
    let letter = page.deck.size.pick(6.0, 6.6);
    let half = (text.chars().count() as f64 * letter + 15.0) / 2.0;
    let middle = plot.x(at.end).clamp(half, plot.x1 + 8.0 - half);
    let (left, top) = (round1(middle - half), plot.base() + 5.0);
    rsx! {
        span { class: "lead-pill f-tick", left: "{left}px", top: "{top}px", width: "{2.0 * half}px", "{text}" }
    }
}

// ------------------------------------------------------------------ the pointer

/// The sheet over the picture that takes the pointer.
fn glass(page: &Page<'_>, plot: &Plot, series: &OverviewSeries) -> Element {
    let (left, width) = (plot.x0, plot.x1 - plot.x0);
    let height = plot.base();
    let starts: Vec<UnixMillis> = series.buckets.iter().map(|bucket| bucket.start).collect();
    let step = series.bucket_ms;
    let (moving, clicked) = (page.view.clone(), page.view.clone());
    let (plot_moving, plot_clicked) = (plot.clone(), plot.clone());
    let starts_clicked = starts.clone();
    let lanes = page.lanes.clone();
    rsx! {
        div {
            class: "lead-glass",
            left: "{left}px",
            width: "{width}px",
            height: "{height}px",
            onmousemove: move |event: MouseEvent| {
                let x = event.element_coordinates().x;
                point(&moving, mark_at(&plot_moving, &starts, step, x));
            },
            onmouseleave: leave(page.view),
            onclick: move |event: MouseEvent| {
                let at = event.element_coordinates();
                match lane_at(&plot_clicked, at.y).and_then(|index| lanes.get(index)) {
                    Some(lane) => go(&clicked, lane.target()),
                    None => {
                        let mark = mark_at(&plot_clicked, &starts_clicked, step, at.x);
                        if !mark.is_empty() {
                            clicked.update(move |ui| crate::overview::pin(ui, mark));
                        }
                    }
                }
            },
        }
    }
}

/// The mark of the period under `x`, from the left of the axis: the one whose end is the
/// nearest, since that is where its count is drawn. Nothing for the one under way: it is
/// now.
fn mark_at(plot: &Plot, starts: &[UnixMillis], step: i64, x: f64) -> Mark {
    let share = (x / (plot.x1 - plot.x0)).clamp(0.0, 1.0);
    let at = plot.from + (share * (plot.to - plot.from) as f64) as i64;
    let distance = |start: &&UnixMillis| ((**start + step).min(plot.to) - at).abs();
    let nearest = starts.iter().min_by_key(distance);
    Mark {
        moment: nearest
            .copied()
            .filter(|start| Some(start) != starts.last()),
        ..Mark::default()
    }
}

/// The lane at the height `y`, with half of the space around it.
fn lane_at(plot: &Plot, y: f64) -> Option<usize> {
    let first = plot.lanes.first()?;
    let step = row_step(plot);
    let from = first.middle() - step / 2.0;
    (y >= from).then(|| (((y - from) / step) as usize).min(plot.lanes.len() - 1))
}

/// What the mark of the keyboard goes through: the periods, the statuses, the lanes.
pub(super) fn shelf(page: &Page<'_>) -> Option<Shelf> {
    let series = page.series?;
    let catalog = page.catalog();
    let last = series.buckets.len() - 1;
    let mut entries: Vec<Entry> = series
        .buckets
        .iter()
        .enumerate()
        .map(|(index, bucket)| Entry {
            // The period under way is now: nothing of the past is shown for it.
            mark: Mark {
                moment: (index < last).then_some(bucket.start),
                ..Mark::default()
            },
            target: None,
            say: moment(series, bucket.start)
                .map(|at: Moment| say_period(page, &at))
                .unwrap_or_default(),
        })
        .collect();
    let counts = page.counts().filter(|_| !page.flows());
    entries.extend(
        counts
            .map(|pods| bands_of(&pods))
            .into_iter()
            .flat_map(|counts| {
                BANDS[..PENDING].iter().zip(counts).map(|(trouble, count)| {
                    let mark = of_trouble(*trouble);
                    let values = [
                        ("name", trouble_name(catalog, *trouble)),
                        ("count", catalog.count(u64::from(count))),
                    ];
                    Entry {
                        target: Some(Target::View(
                            crate::state::Screen::Pods,
                            kd_api::view::ListView::Failing,
                        )),
                        say: catalog.text_with(
                            keys::RAIL_COUNT,
                            &values
                                .each_ref()
                                .map(|(name, value)| (*name, value.as_str())),
                        ),
                        mark,
                    }
                })
            }),
    );
    let bucket = page.period()?;
    entries.extend(page.lanes.iter().map(|lane| {
        Entry {
            mark: Mark::default(),
            target: Some(lane.target()),
            say: page
                .lane_says(*lane, bucket)
                .map_or_else(|| catalog.text(lane.name()), |(_, text)| text),
        }
    }));
    Some(Shelf {
        stop: Stop::Lead,
        entries,
        start: last,
    })
}

/// The table of the chart: one row per period, the last one first, with what has no place
/// in the curves.
pub(super) fn table(page: &Page<'_>) -> Option<super::table::Table> {
    let series = page.series?;
    let catalog = page.catalog();
    let mut head = vec![catalog.text(keys::COL_TIME)];
    head.extend(BANDS.map(|trouble| trouble_name(catalog, trouble)));
    head.push(catalog.text(ov::STATUS_RUNNING));
    head.push(catalog.text(keys::COL_SUCCEEDED));
    head.push(catalog.text(keys::COL_UNKNOWN));
    for lane in &page.lanes {
        head.push(catalog.text(lane.name()));
        // The lane shows them under its line: the table needs a column of its own.
        if *lane == Lane::Syncs {
            head.push(catalog.text(keys::COL_SYNCS_FAILED));
        }
    }
    let count = |value: u32| catalog.count(u64::from(value));
    let last = series.buckets.len() - 1;
    let rows = series
        .buckets
        .iter()
        .enumerate()
        .rev()
        .map(|(index, bucket)| {
            let pods = if index == last { page.now } else { bucket.pods };
            let mut row = vec![clock(page, end_of(series, bucket.start))];
            match pods {
                Some(pods) => {
                    row.extend(bands_of(&pods).map(count));
                    row.extend([pods.running, pods.succeeded, pods.other].map(count));
                }
                None => row.extend(std::iter::repeat_n("–".to_string(), 7)),
            }
            for lane in &page.lanes {
                let counted = page.is_counted(*lane, bucket);
                let figure = |value: Option<u32>| {
                    value
                        .filter(|_| counted)
                        .map_or_else(|| "–".to_string(), count)
                };
                row.push(figure(match lane {
                    Lane::Restarts => Some(bucket.restarts),
                    Lane::Warnings => Some(bucket.warnings),
                    Lane::Syncs => Some(bucket.syncs_succeeded),
                    Lane::Nodes => page.unavailable_nodes(bucket),
                }));
                if *lane == Lane::Syncs {
                    row.push(figure(Some(bucket.syncs_failed)));
                }
            }
            row
        });
    Some(super::table::Table {
        stop: Stop::Lead,
        title: catalog.text(keys::LEAD),
        head,
        rows: rows.collect(),
        note: None,
    })
}

#[cfg(test)]
mod tests {
    use kd_api::overview::OverviewBucket;

    use super::*;
    use crate::overview::deck::Deck;
    use crate::state::WindowSize;

    #[test]
    fn the_pointer_finds_the_nearest_count_and_the_lane_under_it() {
        let window = WindowSize {
            width: 1440.0,
            height: 900.0,
        };
        let range = OverviewRange::Day;
        let at = 1_794_643_920_000;
        let starts = range.bucket_starts(at);
        let series = OverviewSeries {
            range,
            bucket_ms: range.bucket_ms(),
            at,
            buckets: starts
                .iter()
                .map(|start| OverviewBucket {
                    start: *start,
                    ..OverviewBucket::default()
                })
                .collect(),
            collecting_since: None,
        };
        let plot = Plot::of(&Deck::of(window, 216.0), &series, 4, true);
        let mark = |x: f64| mark_at(&plot, &starts, series.bucket_ms, x).moment;
        // The count of the first hour is at its end.
        assert_eq!(mark(0.0), Some(starts[0]));
        for index in [4, 11, 22] {
            let end = plot.x(starts[index] + series.bucket_ms) - plot.x0;
            assert_eq!(mark(end + 1.0), Some(starts[index]));
        }
        assert_eq!(mark(plot.x1 - plot.x0), None, "now is not a moment");
        assert_eq!(lane_at(&plot, plot.lead.y1), None);
        for (index, lane) in plot.lanes.iter().enumerate() {
            assert_eq!(lane_at(&plot, lane.middle()), Some(index));
        }
        assert_eq!(lane_at(&plot, plot.height), Some(3));
    }
}
